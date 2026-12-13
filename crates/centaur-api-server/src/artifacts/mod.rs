//! Artifact transport. Never accept a URL, object key or workflow owner from a cell.
mod storage;
#[cfg(test)]
mod tests;
use crate::{
    ApiError, AppState, HandsRuntime,
    auth::{AuthenticatedCaller, CallerClass},
};
use axum::{
    Extension, Json,
    body::Body,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use centaur_hands::LeaseRequest;
use centaur_session_runtime::WorkflowArtifacts;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{sync::Arc, time::Duration};
use storage::Storage;
use uuid::Uuid;

pub(crate) struct Service {
    storage: Storage,
    hands: Option<HandsRuntime>,
    console: Option<PgPool>,
}

fn denied() -> ApiError {
    ApiError::Forbidden("artifact access denied".into())
}
fn disabled() -> ApiError {
    ApiError::ServiceUnavailable("artifacts unavailable".into())
}
fn bad() -> ApiError {
    ApiError::BadRequest("invalid artifact request".into())
}

impl AppState {
    pub fn configure_artifacts(
        &self,
        db: PgPool,
        hands: Option<HandsRuntime>,
    ) -> Result<Option<Arc<dyn WorkflowArtifacts>>, String> {
        let Some(storage) = Storage::from_env(db)? else {
            return Ok(None);
        };
        let service = Arc::new(Service {
            storage,
            hands,
            console: self.console_db_optional(),
        });
        self.artifacts
            .set(service.clone())
            .map_err(|_| "artifacts configured twice")?;
        let weak = Arc::downgrade(&service);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(60));
            loop {
                interval.tick().await;
                let Some(service) = weak.upgrade() else { break };
                if service.storage.reap().await.is_err() {
                    tracing::warn!("artifact cleanup failed");
                }
            }
        });
        Ok(Some(service))
    }
    fn application_artifacts(
        &self,
        caller: &AuthenticatedCaller,
        run: &str,
    ) -> Result<(&Storage, String), ApiError> {
        // Only a trusted backend can manage application evidence. The ingress,
        // agents, Console and bearer clients never receive this authority.
        if caller.class() != CallerClass::Admin {
            return Err(denied());
        }
        let store = &self.artifacts.get().ok_or_else(disabled)?.storage;
        if !store.application {
            return Err(denied());
        }
        if run.is_empty()
            || run.len() > 160
            || !run
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-.:".contains(&b))
        {
            return Err(bad());
        }
        Ok((store, format!("app:{run}")))
    }
    pub(crate) async fn workflow_files(
        &self,
        task: &str,
        id: Option<&str>,
        remove: bool,
    ) -> Result<Response, ApiError> {
        let Some(service) = self.artifacts.get() else {
            // A disabled deployment has no saved files to show in the run picker.
            return if id.is_none() && !remove {
                Ok(Json(json!([])).into_response())
            } else {
                Err(disabled())
            };
        };
        let store = &service.storage;
        if store.application {
            return Err(denied());
        }
        let scope = format!("workflow:{task}");
        if remove {
            store.remove(&scope, id.ok_or_else(bad)?).await?;
            return Ok(StatusCode::NO_CONTENT.into_response());
        }
        if let Some(id) = id {
            return store.download(&store.find(&scope, id).await?).await;
        }
        Ok(Json(store.list(&scope).await?).into_response())
    }
}

pub(crate) async fn upload(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthenticatedCaller>,
    Path(run): Path<String>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<Value>, ApiError> {
    let (store, scope) = state.application_artifacts(&caller, &run)?;
    let length = headers
        .get("content-length")
        .and_then(|v| v.to_str().ok()?.parse().ok());
    let digest = headers
        .get("x-artifact-sha256")
        .map(|v| v.to_str().map_err(|_| bad()))
        .transpose()?;
    let name = headers
        .get("x-artifact-name")
        .map(|v| v.to_str().map_err(|_| bad()))
        .transpose()?
        .unwrap_or("artifact");
    Ok(Json(json!(
        store.save(&scope, name, body, length, digest).await?
    )))
}
pub(crate) async fn list(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthenticatedCaller>,
    Path(run): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let (store, scope) = state.application_artifacts(&caller, &run)?;
    Ok(Json(json!(store.list(&scope).await?)))
}
pub(crate) async fn content(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthenticatedCaller>,
    Path((run, id)): Path<(String, String)>,
) -> Result<Response, ApiError> {
    let (store, scope) = state.application_artifacts(&caller, &run)?;
    store.download(&store.find(&scope, &id).await?).await
}
pub(crate) async fn remove(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthenticatedCaller>,
    Path((run, id)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let (store, scope) = state.application_artifacts(&caller, &run)?;
    store.remove(&scope, &id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Operation {
    Save { path: String, name: String },
    Restore { path: String, id: String },
    List,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Call {
    lease: String,
    request: Operation,
}

pub(crate) async fn hand(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(call): Json<Call>,
) -> Result<Json<Value>, ApiError> {
    let service = state.artifacts.get().ok_or_else(disabled)?;
    let claims = service
        .hands
        .as_ref()
        .ok_or_else(disabled)?
        .claims(&headers)?;
    service
        .run(
            &claims.thread_key,
            Some((claims.principal(), &call.lease)),
            call.request,
        )
        .await
        .map(Json)
}

#[async_trait::async_trait]
impl WorkflowArtifacts for Service {
    async fn execute(&self, task: &str, workflow: &str, request: Value) -> Result<Value, String> {
        let thread = format!("wf:{}:agent:{workflow}", task.replace('-', ""));
        let op = serde_json::from_value(request).map_err(|_| "invalid artifact arguments")?;
        self.run(&thread, None, op).await.map_err(|e| match e {
            ApiError::BadRequest(s) | ApiError::PayloadTooLarge(s) => s,
            _ => "artifact operation unavailable".to_owned(),
        })
    }
}

impl Service {
    async fn run(
        &self,
        thread: &str,
        identity: Option<(&str, &str)>,
        op: Operation,
    ) -> Result<Value, ApiError> {
        if self.storage.application {
            return Err(denied());
        }
        let task = thread
            .strip_prefix("wf:")
            .and_then(|s| s.split_once(":agent:"))
            .and_then(|(s, _)| Uuid::parse_str(s).ok())
            .ok_or_else(denied)?
            .to_string();
        let scope = format!("workflow:{task}");
        let active: bool = sqlx::query_scalar(
            "SELECT EXISTS(
              SELECT FROM absurd.t_centaur_workflows
              WHERE task_id = $1::text::uuid AND state = 'running' AND task_name = 'centaur.workflow'
                AND $2 = 'wf:' || replace(task_id::text, '-', '') || ':agent:' || (params->>'workflow_name')
            )",
        )
        .bind(&task)
        .bind(thread)
        .fetch_one(&self.storage.db)
        .await?;
        if !active {
            return Err(denied());
        }
        if identity.is_none() && matches!(op, Operation::List) {
            return Ok(json!(self.storage.list(&scope).await?));
        }
        let hands = self.hands.as_ref().ok_or_else(disabled)?;
        let (id, principal, profile, lease_id): (String, String, String, String) = sqlx::query_as(
            "SELECT id, principal, profile, lease_id
             FROM hand_boxes WHERE thread_key = $1 AND state = 'leased' AND profile IS NOT NULL",
        )
        .bind(thread)
        .fetch_optional(&self.storage.db)
        .await?
        .ok_or_else(denied)?;
        if identity.is_some_and(|(p, l)| p != principal || l != lease_id) {
            return Err(denied());
        }
        hands
            .check_profile(
                self.console.clone().ok_or_else(disabled)?,
                &profile,
                &principal,
            )
            .await?;
        let lease = hands
            .pool
            .existing(
                LeaseRequest {
                    thread_key: thread,
                    principal: &principal,
                },
                &id,
                Some(&profile),
            )
            .await?;
        if lease.lease_id != lease_id {
            return Err(denied());
        }
        let remote = || ApiError::ServiceUnavailable("Hand file unavailable".into());
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(4 * 3600))
            .build()
            .map_err(|_| remote())?;
        // Existing Hand images retain the smaller, descriptor-safe /files contract.
        let endpoint = if self.storage.max_file <= 100 * 1024 * 1024 {
            "files"
        } else {
            "artifact-file"
        };
        let url = format!("{}/{endpoint}", lease.url.trim_end_matches('/'));
        match op {
            Operation::List => Ok(json!(self.storage.list(&scope).await?)),
            Operation::Save { path, name } => {
                let response = client
                    .get(url)
                    .bearer_auth(&lease.token)
                    .query(&[("path", path)])
                    .send()
                    .await
                    .map_err(|_| remote())?
                    .error_for_status()
                    .map_err(|_| remote())?;
                let len = response.content_length().ok_or_else(remote)?;
                Ok(json!(
                    self.storage
                        .save(
                            &scope,
                            &name,
                            Body::from_stream(response.bytes_stream()),
                            Some(len),
                            None
                        )
                        .await?
                ))
            }
            Operation::Restore { path, id } => {
                let a = self.storage.find(&scope, &id).await?;
                let body = self.storage.download(&a).await?.into_body();
                client
                    .put(url)
                    .bearer_auth(&lease.token)
                    .query(&[("path", path)])
                    .header("content-length", a.size)
                    .body(reqwest::Body::wrap_stream(body.into_data_stream()))
                    .send()
                    .await
                    .map_err(|_| remote())?
                    .error_for_status()
                    .map_err(|_| remote())?;
                Ok(json!(a))
            }
        }
    }
}
