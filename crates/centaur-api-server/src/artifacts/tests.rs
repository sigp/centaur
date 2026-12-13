use super::*;
use crate::{ApiAuthConfig, build_router_with_app_state};
use object_store::{ObjectStore, aws::AmazonS3Builder, memory::InMemory};
use std::sync::Arc;

#[tokio::test]
async fn application_api_is_not_an_ingress_or_agent_capability() {
    let auth = ApiAuthConfig::testing_with_mattermost_ingress("test-ingress", "test-secret")
        .with_test_admin("test-admin");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!(
        "http://{}/api/workflows/artifacts/run",
        listener.local_addr().unwrap()
    );
    let router = build_router_with_app_state(AppState::unready(auth));
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    for key in ["test-ingress", "invalid"] {
        let status = reqwest::Client::new()
            .post(&url)
            .bearer_auth(key)
            .body("test")
            .send()
            .await
            .unwrap()
            .status();
        assert!(matches!(
            status,
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
        ));
    }
    server.abort();
}

/// Requires a disposable local Postgres. Optionally exercise a real S3
/// multipart backend via a loopback MinIO server with a throwaway bucket.
#[tokio::test]
async fn scoped_upload_download_replay_and_expiry() {
    let Ok(url) = std::env::var("TEST_ARTIFACT_DATABASE_URL") else {
        return;
    };
    assert_eq!(url::Url::parse(&url).unwrap().host_str(), Some("127.0.0.1"));
    let schema = format!("test_{}", Uuid::new_v4().simple());
    let admin = PgPool::connect(&url).await.unwrap();
    sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
        .execute(&admin)
        .await
        .unwrap();
    let db = sqlx::postgres::PgPoolOptions::new()
        .after_connect({
            let schema = schema.clone();
            move |conn, _| {
                let schema = schema.clone();
                Box::pin(async move {
                    sqlx::query("SELECT set_config('search_path',$1,false)")
                        .bind(schema)
                        .execute(conn)
                        .await?;
                    Ok(())
                })
            }
        })
        .connect(&url)
        .await
        .unwrap();
    sqlx::raw_sql(include_str!(
        "../../../centaur-session-sqlx/migrations/1002_run_artifacts.sql"
    ))
    .execute(&db)
    .await
    .unwrap();
    let objects: Arc<dyn ObjectStore> = if let Ok(port) = std::env::var("TEST_ARTIFACT_MINIO_PORT")
    {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        Arc::new(
            AmazonS3Builder::new()
                .with_allow_http(true)
                .with_endpoint(format!("http://127.0.0.1:{}", port.parse::<u16>().unwrap()))
                .with_region("us-east-1")
                .with_bucket_name("artifact-test")
                .with_access_key_id(std::env::var("TEST_ARTIFACT_ACCESS").unwrap())
                .with_secret_access_key(std::env::var("TEST_ARTIFACT_SECRET").unwrap())
                .build()
                .unwrap(),
        )
    } else {
        Arc::new(InMemory::new())
    };
    let storage = Storage {
        db,
        objects,
        max_file: storage::MAX_BYTES,
        max_run: storage::MAX_BYTES as i64 * 2,
        max_count: 2,
        retention_days: None,
        application: true,
        slots: tokio::sync::Semaphore::new(4),
    };
    let state =
        AppState::unready(ApiAuthConfig::testing("test-secret").with_test_admin("test-admin"));
    let service = Arc::new(Service {
        storage,
        hands: None,
        console: None,
    });
    assert!(state.artifacts.set(service.clone()).is_ok());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let url = format!("{base}/api/workflows/artifacts/run");
    let router = build_router_with_app_state(state);
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let http = reqwest::Client::new();
    let upload = || http.post(&url).bearer_auth("test-admin");
    let payload = vec![42; 9 * 1024 * 1024 + 3];
    let resp = upload().body(payload.clone()).send().await.unwrap();
    assert_eq!(
        resp.status(),
        StatusCode::OK,
        "{}",
        resp.text().await.unwrap()
    );
    let a = resp.json::<Value>().await.unwrap();
    let id = a["id"].as_str().unwrap();
    let get = |run: &str| {
        http.get(format!("{base}/api/workflows/artifacts/{run}/{id}"))
            .bearer_auth("test-admin")
    };
    assert_eq!(
        get("other").send().await.unwrap().status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get("run").send().await.unwrap().bytes().await.unwrap(),
        payload
    );
    assert_eq!(
        upload()
            .body(payload)
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap(),
        a
    );
    assert_eq!(
        upload()
            .header("x-artifact-sha256", "bad")
            .body("x")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        upload()
            .header("x-artifact-name", "../x")
            .body("x")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        upload().body("one").send().await.unwrap().status(),
        StatusCode::OK
    );
    assert_eq!(
        upload().body("two").send().await.unwrap().status(),
        StatusCode::PAYLOAD_TOO_LARGE
    );
    assert_eq!(
        http.delete(format!("{url}/{id}"))
            .bearer_auth("test-admin")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        get("run").send().await.unwrap().status(),
        StatusCode::NOT_FOUND
    );
    service.storage.reap().await.unwrap();
    assert_eq!(service.storage.list("app:run").await.unwrap().len(), 1);
    server.abort();
    sqlx::query("UPDATE run_artifacts SET expires_at=now()")
        .execute(&service.storage.db)
        .await
        .unwrap();
    service.storage.reap().await.unwrap();
    service.storage.db.close().await;
    sqlx::query(sqlx::AssertSqlSafe(format!("DROP SCHEMA {schema} CASCADE")))
        .execute(&admin)
        .await
        .unwrap();
}
