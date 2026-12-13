//! The database is the authority for visibility. An uncommitted upload has a
//! short-lived index entry so a crash between S3 and Postgres is recoverable.
use crate::ApiError;
use axum::{
    body::Body,
    response::{IntoResponse, Response},
};
use futures_util::{StreamExt, TryStreamExt};
use object_store::{ObjectStore, ObjectStoreExt, aws::AmazonS3Builder, path::Path};
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::{sync::Arc, time::Duration};
use uuid::Uuid;

pub(super) const MAX_BYTES: u64 = 50 * 1024 * 1024 * 1024;
const PART: usize = 8 * 1024 * 1024;

#[derive(Debug, Serialize, sqlx::FromRow)]
pub(super) struct Artifact {
    pub id: String,
    pub name: String,
    pub size: i64,
    pub sha256: String,
    pub created: i64,
    pub expires: Option<i64>,
}

pub(super) struct Storage {
    pub db: PgPool,
    pub objects: Arc<dyn ObjectStore>,
    pub max_file: u64,
    pub max_run: i64,
    pub max_count: i64,
    pub retention_days: Option<i32>,
    pub application: bool,
    pub slots: tokio::sync::Semaphore,
}

fn unavailable(_: object_store::Error) -> ApiError {
    ApiError::ServiceUnavailable("artifact storage unavailable".into())
}
fn missing() -> ApiError {
    ApiError::NotFound("artifact unavailable".into())
}
fn quota() -> ApiError {
    ApiError::PayloadTooLarge("artifact quota exceeded".into())
}
fn key(id: &str) -> Path {
    Path::from(format!("v1/{id}"))
}

impl Storage {
    pub fn from_env(db: PgPool) -> Result<Option<Self>, String> {
        let env = |name: &str| {
            std::env::var(format!("CENTAUR_ARTIFACT_{name}"))
                .ok()
                .filter(|v| !v.is_empty())
                .ok_or_else(|| format!("missing artifact {name}"))
        };
        let Ok(bucket) = env("BUCKET") else {
            return Ok(None);
        };
        let number = |name: &str| {
            env(name)?
                .parse::<i64>()
                .ok()
                .filter(|n| *n > 0)
                .ok_or_else(|| format!("invalid artifact {name}"))
        };
        let max_file = number("MAX_BYTES")? as u64;
        let max_run = number("RUN_BYTES")?;
        let max_count = number("RUN_FILES")?;
        let application = match env("MODE")?.as_str() {
            "application" => true,
            "workflow" => false,
            _ => return Err("invalid artifact mode".into()),
        };
        let retention_days = if application {
            None
        } else {
            Some(i32::try_from(number("DAYS")?).map_err(|_| "invalid artifact retention")?)
        };
        if max_file > MAX_BYTES
            || max_file > max_run as u64
            || max_count > 10000
            || retention_days.is_some_and(|n| n > 3650)
        {
            return Err("invalid artifact limits".into());
        }
        let objects = AmazonS3Builder::new()
            .with_endpoint(env("ENDPOINT")?)
            .with_region(env("REGION")?)
            .with_bucket_name(bucket)
            .with_access_key_id(env("ACCESS_KEY")?)
            .with_secret_access_key(env("SECRET_KEY")?)
            .build()
            .map_err(|_| "invalid artifact storage configuration")?;
        Ok(Some(Self {
            db,
            objects: Arc::new(objects),
            max_file,
            max_run,
            max_count,
            retention_days,
            application,
            slots: tokio::sync::Semaphore::new(4),
        }))
    }

    // Garbage collection is safe to repeat across replicas. Never remove a
    // tombstone until the object store confirms deletion.
    pub async fn reap(&self) -> Result<(), ApiError> {
        let ids = sqlx::query_scalar::<_, String>(
            "SELECT id FROM run_artifacts WHERE expires_at<=now() ORDER BY expires_at LIMIT 128",
        )
        .fetch_all(&self.db)
        .await?;
        for id in ids {
            match self.objects.delete(&key(&id)).await {
                Ok(()) | Err(object_store::Error::NotFound { .. }) => (),
                Err(_) => {
                    tracing::warn!("artifact object removal deferred");
                    continue;
                }
            }
            sqlx::query("DELETE FROM run_artifacts WHERE id=$1 AND expires_at<=now()")
                .bind(id)
                .execute(&self.db)
                .await?;
        }
        Ok(())
    }

    pub async fn list(&self, scope: &str) -> Result<Vec<Artifact>, ApiError> {
        Ok(sqlx::query_as(
            "SELECT * FROM visible_run_artifacts WHERE scope = $1 ORDER BY created, id",
        )
        .bind(scope)
        .fetch_all(&self.db)
        .await?)
    }

    pub async fn find(&self, scope: &str, id: &str) -> Result<Artifact, ApiError> {
        sqlx::query_as("SELECT * FROM visible_run_artifacts WHERE scope = $1 AND id = $2")
            .bind(scope)
            .bind(id)
            .fetch_optional(&self.db)
            .await?
            .ok_or_else(missing)
    }

    pub async fn remove(&self, scope: &str, id: &str) -> Result<(), ApiError> {
        let update = sqlx::query(
            "UPDATE run_artifacts SET expires_at = now() WHERE scope = $1 AND id = $2
             AND sha256 IS NOT NULL AND (expires_at IS NULL OR expires_at > now())",
        )
        .bind(scope)
        .bind(id)
        .execute(&self.db)
        .await?;
        if update.rows_affected() == 0 {
            return Err(missing());
        }
        Ok(())
    }

    pub async fn download(&self, a: &Artifact) -> Result<Response, ApiError> {
        let result = self.objects.get(&key(&a.id)).await.map_err(unavailable)?;
        if result.meta.size != a.size as u64 {
            return Err(missing());
        }
        // Withhold the last chunk until the digest agrees. A truncated or
        // modified object cannot produce a successful complete response.
        let mut stream = result.into_stream();
        let size = a.size as u64;
        let expected = a.sha256.clone();
        let mut digest = Sha256::new();
        let mut count = 0;
        let checked = futures_util::stream::poll_fn(move |cx| {
            let chunk = match stream.poll_next_unpin(cx) {
                std::task::Poll::Ready(Some(Ok(bytes))) => bytes,
                std::task::Poll::Ready(None) if count == size => {
                    return std::task::Poll::Ready(None);
                }
                std::task::Poll::Pending => return std::task::Poll::Pending,
                _ => {
                    return std::task::Poll::Ready(Some(Err(std::io::Error::other(
                        "artifact read failed",
                    ))));
                }
            };
            digest.update(&chunk);
            count += chunk.len() as u64;
            if count > size || (count == size && hex::encode(digest.clone().finalize()) != expected)
            {
                return std::task::Poll::Ready(Some(Err(std::io::Error::other(
                    "artifact integrity error",
                ))));
            }
            std::task::Poll::Ready(Some(Ok(chunk)))
        });
        Ok((
            [
                ("content-type", "application/octet-stream".to_string()),
                ("content-length", a.size.to_string()),
                ("x-artifact-sha256", a.sha256.clone()),
                (
                    "content-disposition",
                    format!("attachment; filename=\"{}\"", a.name),
                ),
                ("x-content-type-options", "nosniff".into()),
                ("cache-control", "private, no-store".into()),
            ],
            Body::from_stream(checked),
        )
            .into_response())
    }

    pub async fn save(
        &self,
        scope: &str,
        name: &str,
        body: Body,
        length: Option<u64>,
        expected: Option<&str>,
    ) -> Result<Artifact, ApiError> {
        if name.is_empty()
            || name.len() > 128
            || name.starts_with('.')
            || !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
        {
            return Err(ApiError::BadRequest("invalid artifact name".into()));
        }
        if length.is_some_and(|n| n > self.max_file) {
            return Err(quota());
        }
        let _slot = self
            .slots
            .try_acquire()
            .map_err(|_| ApiError::ServiceUnavailable("artifact transfers busy".into()))?;
        let id = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO run_artifacts(id,scope,name,expires_at)
             VALUES($1,$2,$3,now()+interval '24 hours')",
        )
        .bind(&id)
        .bind(scope)
        .bind(name)
        .execute(&self.db)
        .await?;
        let result = self.upload(&id, body, length, expected).await;
        let saved = match result {
            Ok((size, digest)) => self.publish(scope, name, &id, size, &digest).await,
            Err(err) => Err(err),
        };
        if !matches!(&saved, Ok(a) if a.id == id) {
            // A lost DB acknowledgement must never delete a committed object.
            sqlx::query("UPDATE run_artifacts SET expires_at=now() WHERE id=$1 AND sha256 IS NULL")
                .bind(&id)
                .execute(&self.db)
                .await?;
        }
        saved
    }

    async fn publish(
        &self,
        scope: &str,
        name: &str,
        id: &str,
        size: i64,
        digest: &str,
    ) -> Result<Artifact, ApiError> {
        // Serialize only the final quota decision, never a network transfer.
        let mut tx = self.db.begin().await?;
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
            .bind(scope)
            .execute(&mut *tx)
            .await?;
        if let Some(existing) = sqlx::query_as::<_, Artifact>(
            "SELECT * FROM visible_run_artifacts
             WHERE scope = $1 AND name = $2 AND sha256 = $3 LIMIT 1",
        )
        .bind(scope)
        .bind(name)
        .bind(digest)
        .fetch_optional(&mut *tx)
        .await?
        {
            tx.commit().await?;
            return Ok(existing);
        }
        let (count, total): (i64, i64) = sqlx::query_as(
            "SELECT count(*), coalesce(sum(size),0)::bigint
             FROM visible_run_artifacts WHERE scope = $1",
        )
        .bind(scope)
        .fetch_one(&mut *tx)
        .await?;
        if count >= self.max_count || total > self.max_run - size {
            return Err(quota());
        }
        let artifact = sqlx::query_as(
            "UPDATE run_artifacts SET size = $2, sha256 = $3, expires_at = now() + $4::integer * interval '1 day'
             WHERE id = $1 AND sha256 IS NULL AND expires_at > now()
             RETURNING id, name, size, sha256, extract(epoch FROM created_at)::bigint AS created,
                       extract(epoch FROM expires_at)::bigint AS expires",
        )
        .bind(id)
        .bind(size)
        .bind(digest)
        .bind(self.retention_days)
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(artifact)
    }

    async fn upload(
        &self,
        id: &str,
        body: Body,
        length: Option<u64>,
        expected: Option<&str>,
    ) -> Result<(i64, String), ApiError> {
        let path = key(id);
        let mut stream = body.into_data_stream();
        let mut part = Vec::with_capacity(PART);
        let mut size = 0_u64;
        let mut hash = Sha256::new();
        let mut multi: Option<Box<dyn object_store::MultipartUpload>> = None;
        let result = async {
            while let Some(chunk) =
                tokio::time::timeout(Duration::from_secs(120), stream.try_next())
                    .await
                    .map_err(|_| ApiError::BadRequest("upload idle".into()))?
                    .map_err(|_| ApiError::BadRequest("upload interrupted".into()))?
            {
                size += chunk.len() as u64;
                if size > self.max_file {
                    return Err(quota());
                }
                hash.update(&chunk);
                let mut bytes = chunk.as_ref();
                while !bytes.is_empty() {
                    let n = (PART - part.len()).min(bytes.len());
                    part.extend_from_slice(&bytes[..n]);
                    bytes = &bytes[n..];
                    if part.len() == PART {
                        if multi.is_none() {
                            multi = Some(
                                self.objects
                                    .put_multipart(&path)
                                    .await
                                    .map_err(unavailable)?,
                            )
                        }
                        if let Some(m) = &mut multi {
                            m.put_part(std::mem::take(&mut part).into())
                                .await
                                .map_err(unavailable)?;
                        }
                    }
                }
            }
            let digest = hex::encode(hash.finalize());
            if size == 0
                || length.is_some_and(|n| n != size)
                || expected.is_some_and(|d| d != digest)
            {
                return Err(ApiError::BadRequest(
                    "empty, truncated or corrupt artifact".into(),
                ));
            }
            if let Some(m) = &mut multi {
                if !part.is_empty() {
                    m.put_part(part.into()).await.map_err(unavailable)?;
                }
                m.complete().await.map_err(unavailable)?;
            } else {
                self.objects
                    .put(&path, part.into())
                    .await
                    .map_err(unavailable)?;
            }
            Ok((size as i64, digest))
        }
        .await;
        if result.is_err()
            && let Some(m) = &mut multi
        {
            let _ = m.abort().await;
        }
        result
    }
}
