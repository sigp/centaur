//! Tests for the shared Console abstractions against a Postgres database with
//! Console's schema.
//!
//! Set `CONSOLE_DB_TEST_DATABASE_URL` to a database migrated with
//! `cargo run -p centaur-console-db --example migrate -- <url>`. Each test inserts uniquely named rows, so tests can
//! share one database and run in parallel.

use centaur_console_db::model::{self, ApiKey, ConsoleModel, StaticSecret};
use centaur_console_db::write;
use sqlx::PgPool;
use time::PrimitiveDateTime;

mod common;

use common::database;

struct Fixture {
    pool: PgPool,
    admin: i64,
    unique: String,
}

#[derive(sqlx::FromRow)]
struct ApiKeyTestRow {
    id: i64,
    #[allow(dead_code)]
    name: String,
    #[allow(dead_code)]
    created_at: PrimitiveDateTime,
    updated_at: PrimitiveDateTime,
}

#[derive(sqlx::FromRow)]
struct SecretRow {
    id: i64,
    name: Option<String>,
    foreign_id: Option<String>,
    created_at: PrimitiveDateTime,
    updated_at: PrimitiveDateTime,
}

impl Fixture {
    async fn new() -> Option<Self> {
        let pool = database().await?;
        let unique = format!("{:032x}", rand::random::<u128>());
        let admin = sqlx::query_scalar(
            "INSERT INTO users (email, admin, status, created_at, updated_at) \
             VALUES ($1, true, 'active', now(), now()) RETURNING id",
        )
        .bind(format!("admin-{unique}@example.com"))
        .fetch_one(&pool)
        .await
        .unwrap();
        Some(Self {
            pool,
            admin,
            unique,
        })
    }

    fn name(&self, label: &str) -> String {
        format!("{label}-{}", self.unique)
    }

    async fn principal(&self, label: &str) -> i64 {
        sqlx::query_scalar(
            "INSERT INTO principals (foreign_id, name, kind, labels, created_by_id, created_at, updated_at) \
             VALUES ($1, 'Example', 'unknown', '{}', $2, now(), now()) RETURNING id",
        )
        .bind(self.name(label))
        .bind(self.admin)
        .fetch_one(&self.pool)
        .await
        .unwrap()
    }

    async fn role(&self, label: &str) -> i64 {
        sqlx::query_scalar(
            "INSERT INTO roles (foreign_id, name, labels, created_by_id, created_at, updated_at) \
             VALUES ($1, 'Example', '{}', $2, now(), now()) RETURNING id",
        )
        .bind(self.name(label))
        .bind(self.admin)
        .fetch_one(&self.pool)
        .await
        .unwrap()
    }

    async fn assign(&self, principal_id: i64, role_id: i64) {
        sqlx::query(
            "INSERT INTO principal_roles (principal_id, role_id, created_at, updated_at) \
             VALUES ($1, $2, now(), now())",
        )
        .bind(principal_id)
        .bind(role_id)
        .execute(&self.pool)
        .await
        .unwrap();
    }

    async fn static_secret(&self, label: &str) -> i64 {
        sqlx::query_scalar(
            "INSERT INTO static_secrets (name, foreign_id, labels, created_by_id, created_at, updated_at) \
             VALUES ($1, $2, '{}', $3, now(), now()) RETURNING id",
        )
        .bind(self.name(label))
        .bind(self.name(&format!("{label}-foreign")))
        .bind(self.admin)
        .fetch_one(&self.pool)
        .await
        .unwrap()
    }

    async fn grant(&self, principal_id: Option<i64>, role_id: Option<i64>, secret_id: i64) {
        sqlx::query(
            "INSERT INTO grants (principal_id, role_id, static_secret_id, priority, created_by_id, created_at, updated_at) \
             VALUES ($1, $2, $3, 0, $4, now(), now())",
        )
        .bind(principal_id)
        .bind(role_id)
        .bind(secret_id)
        .bind(self.admin)
        .execute(&self.pool)
        .await
        .unwrap();
    }

    async fn broker_credential(&self, label: &str) -> i64 {
        sqlx::query_scalar(
            "INSERT INTO broker_credentials (foreign_id, name, labels, token_endpoint, created_by_id, created_at, updated_at) \
             VALUES ($1, 'Example', '{}', 'https://example.test/token', $2, now(), now()) RETURNING id",
        )
        .bind(self.name(label))
        .bind(self.admin)
        .fetch_one(&self.pool)
        .await
        .unwrap()
    }

    async fn token_broker_source(&self, secret_id: i64, credential_id: i64) {
        sqlx::query(
            "INSERT INTO secret_sources \
                (static_secret_id, source_type, broker_credential_id, config, created_at, updated_at) \
             VALUES ($1, 'token_broker', $2, '{}', now(), now())",
        )
        .bind(secret_id)
        .bind(credential_id)
        .execute(&self.pool)
        .await
        .unwrap();
    }

    async fn version(&self, principal_id: i64) -> i64 {
        sqlx::query_scalar("SELECT sync_config_cache_version FROM principals WHERE id = $1")
            .bind(principal_id)
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn personal_oauth_is_only_available_in_the_verified_mattermost_dm() {
    use centaur_console_db::{
        SecretValues, Subject,
        areas::{
            oauth::{WrappingRule, WrappingSecretSpec, upsert_wrapping_secret},
            reconciliation,
        },
        build_config, effective_config,
    };
    use serde_json::json;
    let Some(f) = Fixture::new().await else {
        return;
    };
    let other = Fixture::new().await.unwrap();
    let email = format!("admin-{}@example.com", f.unique);
    let other_email = format!("admin-{}@example.com", other.unique);
    let dm = f.principal("dm").await;
    let other_dm = other.principal("dm").await;
    let channel = f.principal("channel").await;
    let mut conn = f.pool.acquire().await.unwrap();
    for (user, address) in [(&f, &email), (&other, &other_email)] {
        sqlx::query(
            "INSERT INTO user_identities (provider, subject, user_id, email, email_verified, created_at, updated_at) \
             VALUES ('google',$1,$2,$3,true,now(),now())",
        )
        .bind(&user.unique)
        .bind(user.admin)
        .bind(address)
        .execute(&mut *conn)
        .await
        .unwrap();
    }
    for (id, prefix, address) in [
        (dm, 'd', &email),
        (other_dm, 'e', &other_email),
        (channel, 'c', &email),
    ] {
        let mut labels = json!({"email": address});
        if id != channel {
            labels["centaur.mattermost_dm_email"] = json!(address);
        }
        sqlx::query("UPDATE principals SET foreign_id=$2, labels=$3 WHERE id=$1")
            .bind(id)
            .bind(format!("mattermost-channel-{prefix}{}", &f.unique[..25]))
            .bind(labels)
            .execute(&mut *conn)
            .await
            .unwrap();
    }
    let github = f.broker_credential("github").await;
    let attio = f.broker_credential("attio").await;
    for (provider, host, cred) in [
        ("github", "api.github.com", github),
        ("attio", "api.attio.com", attio),
    ] {
        let app: i64 = sqlx::query_scalar(
            "INSERT INTO oauth_apps (slug,provider,client_id,created_by_id,owner_only,always_available,enabled,created_at,updated_at) \
             VALUES ($1,$2,'example',$3,true,$4,true,now(),now()) RETURNING id",
        )
        .bind(f.name(provider))
        .bind(provider)
        .bind(f.admin)
        .bind(provider == "attio")
        .fetch_one(&mut *conn)
        .await
        .unwrap();
        sqlx::query("UPDATE broker_credentials SET oauth_app_id=$1,access_token='fixture',dead=false WHERE id=$2")
            .bind(app).bind(cred).execute(&mut *conn).await.unwrap();
        upsert_wrapping_secret(
            &mut conn,
            cred,
            &WrappingSecretSpec {
                name: f.name(provider),
                labels: Default::default(),
                kind: if provider == "github" { "github_token" } else { "custom" },
                rebuild: true,
                inject_config: (provider == "attio").then(||json!({"header":"Authorization","formatter":"Bearer {{ .Value }}"})),
                replace_config: (provider == "github").then(||json!({"proxy_value":"GITHUB_TOKEN","match_headers":["Authorization"],"require":false})),
                rules: vec![WrappingRule {
                    host: host.into(),
                    http_methods: vec![],
                    paths: vec![],
                }],
            },
        )
        .await
        .unwrap();
        reconciliation::apply_for_credential(&mut conn, cred)
            .await
            .unwrap();
        assert!(
            reconciliation::connection_owner(&mut conn, dm, cred)
                .await
                .unwrap()
        );
        assert!(
            !reconciliation::connection_owner(&mut conn, channel, cred)
                .await
                .unwrap()
        );
        let secret: i64 =
            sqlx::query_scalar("SELECT id FROM static_secrets WHERE broker_credential_id=$1")
                .bind(cred)
                .fetch_one(&mut *conn)
                .await
                .unwrap();
        let recipients: Vec<i64> =
            sqlx::query_scalar("SELECT principal_id FROM grants WHERE static_secret_id=$1")
                .bind(secret)
                .fetch_all(&mut *conn)
                .await
                .unwrap();
        assert_eq!(
            recipients,
            [dm],
            "connecting must grant only the owner's DM"
        );
        // Stale grants must not survive the proxy authorization check.
        f.grant(Some(other_dm), None, secret).await;
        f.grant(Some(channel), None, secret).await;
    }
    let secrets = effective_config(&f.pool, dm)
        .await
        .unwrap()
        .unwrap()
        .secrets;
    assert_eq!(secrets.len(), 2);
    assert!(
        secrets
            .iter()
            .any(|s| s["replace"]["proxy_value"] == "GITHUB_TOKEN")
    );
    assert!(
        secrets
            .iter()
            .any(|s| s["inject"]["header"] == "Authorization")
    );
    let denied = async |principal| {
        assert!(
            effective_config(&f.pool, principal)
                .await
                .unwrap()
                .unwrap()
                .secrets
                .is_empty()
        );
    };
    denied(other_dm).await;
    // The always-available connection is a candidate when its owner asks in a channel.
    let shared = Subject {
        principal_id: channel,
        principal: None,
        console_user_id: None,
        console_user_email: None,
        slack_history_channel_ids: &json!([]),
        proxy_labels: &json!({}),
    };
    let config = build_config(&f.pool, SecretValues::Redacted, &shared, None, Some(dm))
        .await
        .unwrap();
    assert!(
        config.secrets.is_empty(),
        "DM tokens stay out of shared turns"
    );
    // Even a copied stamp must not authorize a known public/private channel.
    sqlx::query("INSERT INTO mattermost_bot_channels (channel_id,team_id,team_name,bot_user_id,name,display_name,created_at,updated_at)
                 VALUES ($1,'team','team','bot','test','test',now(),now())")
        .bind(format!("c{}", &f.unique[..25])).execute(&mut *conn).await.unwrap();
    sqlx::query(
        "UPDATE principals SET labels=(SELECT labels FROM principals WHERE id=$1) WHERE id=$2",
    )
    .bind(dm)
    .bind(channel)
    .execute(&mut *conn)
    .await
    .unwrap();
    denied(channel).await;
    sqlx::query("UPDATE users SET status='disabled' WHERE id=$1")
        .bind(f.admin)
        .execute(&mut *conn)
        .await
        .unwrap();
    denied(dm).await;
    // The broker also filters disabled users. Check ownership before that last filter.
    assert!(
        !reconciliation::connection_owner(&mut conn, dm, github)
            .await
            .unwrap()
    );
    sqlx::query("UPDATE users SET status='active' WHERE id=$1")
        .bind(f.admin)
        .execute(&mut *conn)
        .await
        .unwrap();
    sqlx::query("UPDATE user_identities SET email_verified=false WHERE user_id=$1")
        .bind(f.admin)
        .execute(&mut *conn)
        .await
        .unwrap();
    denied(dm).await;
    sqlx::query("UPDATE user_identities SET email_verified=true WHERE user_id=$1")
        .bind(f.admin)
        .execute(&mut *conn)
        .await
        .unwrap();
    // Both accounts match after normalization. Neither may claim the DM.
    sqlx::query("UPDATE users SET email=upper($1) WHERE id=$2")
        .bind(&email)
        .bind(other.admin)
        .execute(&mut *conn)
        .await
        .unwrap();
    sqlx::query("UPDATE user_identities SET email=$1 WHERE user_id=$2")
        .bind(&email)
        .bind(other.admin)
        .execute(&mut *conn)
        .await
        .unwrap();
    denied(dm).await;
    sqlx::query("UPDATE user_identities SET email=$1 WHERE user_id=$2")
        .bind(&other_email)
        .bind(other.admin)
        .execute(&mut *conn)
        .await
        .unwrap();
    assert_eq!(
        effective_config(&f.pool, dm)
            .await
            .unwrap()
            .unwrap()
            .secrets
            .len(),
        2
    );
    sqlx::query("UPDATE principals SET labels=labels-'centaur.mattermost_dm_email' WHERE id=$1")
        .bind(dm)
        .execute(&mut *conn)
        .await
        .unwrap();
    denied(dm).await;
}

#[tokio::test]
async fn triggers_bump_sync_config_cache_version_automatically() {
    let Some(fixture) = Fixture::new().await else {
        return;
    };
    let direct = fixture.principal("direct").await;
    let in_role = fixture.principal("in-role").await;
    let role = fixture.role("example").await;
    assert_eq!(fixture.version(direct).await, 0);
    assert_eq!(fixture.version(in_role).await, 0);

    // Assigning a role bumps the principal.
    fixture.assign(in_role, role).await;
    assert_eq!(fixture.version(in_role).await, 1);

    // Granting a secret bumps direct and role-held principals.
    let secret = fixture.static_secret("secret").await;
    fixture.grant(Some(direct), None, secret).await;
    assert_eq!(fixture.version(direct).await, 1);
    fixture.grant(None, Some(role), secret).await;
    assert_eq!(fixture.version(in_role).await, 2);

    // Adding a secret_source bumps both grantees.
    let credential = fixture.broker_credential("credential").await;
    fixture.token_broker_source(secret, credential).await;
    assert_eq!(fixture.version(direct).await, 2);
    assert_eq!(fixture.version(in_role).await, 3);

    // Updating a sync-relevant principal column bumps in-place; a non-sync
    // column (sandbox_observability_enabled) does not.
    sqlx::query("UPDATE principals SET sandbox_observability_enabled = false WHERE id = $1")
        .bind(direct)
        .execute(&fixture.pool)
        .await
        .unwrap();
    assert_eq!(fixture.version(direct).await, 2);
    sqlx::query("UPDATE principals SET name = 'Renamed' WHERE id = $1")
        .bind(direct)
        .execute(&fixture.pool)
        .await
        .unwrap();
    assert_eq!(fixture.version(direct).await, 3);

    // Updating the secret bumps both grantees once.
    sqlx::query("UPDATE static_secrets SET name = 'Renamed secret' WHERE id = $1")
        .bind(secret)
        .execute(&fixture.pool)
        .await
        .unwrap();
    assert_eq!(fixture.version(direct).await, 4);
    assert_eq!(fixture.version(in_role).await, 4);

    // Retry-only update on broker_credentials does NOT bump; refreshing
    // access_token DOES bump both grantees.
    sqlx::query("UPDATE broker_credentials SET failure_count = 1 WHERE id = $1")
        .bind(credential)
        .execute(&fixture.pool)
        .await
        .unwrap();
    assert_eq!(fixture.version(direct).await, 4);
    assert_eq!(fixture.version(in_role).await, 4);
    sqlx::query("UPDATE broker_credentials SET dead = true WHERE id = $1")
        .bind(credential)
        .execute(&fixture.pool)
        .await
        .unwrap();
    assert_eq!(fixture.version(direct).await, 5);
    assert_eq!(fixture.version(in_role).await, 5);

    // Flipping oauth_apps.owner_only bumps both direct and role-held principals;
    // changing a cosmetic field like description does not.
    let app: i64 = sqlx::query_scalar(
        "INSERT INTO oauth_apps (slug, description, provider, client_id, client_secret, created_by_id, created_at, updated_at) \
         VALUES ($1, 'App', 'custom', 'cid', 'csec', $2, now(), now()) RETURNING id",
    )
    .bind(fixture.name("app"))
    .bind(fixture.admin)
    .fetch_one(&fixture.pool)
    .await
    .unwrap();
    sqlx::query("UPDATE broker_credentials SET oauth_app_id = $1 WHERE id = $2")
        .bind(app)
        .bind(credential)
        .execute(&fixture.pool)
        .await
        .unwrap();
    assert_eq!(fixture.version(direct).await, 6);
    assert_eq!(fixture.version(in_role).await, 6);
    sqlx::query("UPDATE oauth_apps SET description = 'Renamed App' WHERE id = $1")
        .bind(app)
        .execute(&fixture.pool)
        .await
        .unwrap();
    assert_eq!(fixture.version(direct).await, 6);
    assert_eq!(fixture.version(in_role).await, 6);
    sqlx::query("UPDATE oauth_apps SET owner_only = true WHERE id = $1")
        .bind(app)
        .execute(&fixture.pool)
        .await
        .unwrap();
    assert_eq!(fixture.version(direct).await, 7);
    assert_eq!(fixture.version(in_role).await, 7);

    // Statement-level fan-out: inserting/deleting multiple permissions for a role
    // in one statement bumps its members only once per statement.
    sqlx::query(
        "INSERT INTO slack_channel_permissions \
             (role_id, channel_id, upload_enabled, download_enabled, history_enabled, created_at, updated_at) \
         VALUES ($1, 'C00000001', true, true, true, now(), now()), \
                ($1, 'C00000002', true, true, true, now(), now()), \
                ($1, 'C00000003', true, true, true, now(), now())",
    )
    .bind(role)
    .execute(&fixture.pool)
    .await
    .unwrap();
    assert_eq!(fixture.version(in_role).await, 8);
    sqlx::query("DELETE FROM slack_channel_permissions WHERE role_id = $1")
        .bind(role)
        .execute(&fixture.pool)
        .await
        .unwrap();
    assert_eq!(fixture.version(in_role).await, 9);
}

#[tokio::test]
async fn model_lookups_and_delete_follow_the_descriptor() {
    let Some(fixture) = Fixture::new().await else {
        return;
    };
    let secret = fixture.static_secret("lookup").await;
    let foreign_id: String =
        sqlx::query_scalar("SELECT foreign_id FROM static_secrets WHERE id = $1")
            .bind(secret)
            .fetch_one(&fixture.pool)
            .await
            .unwrap();

    let by_oid =
        model::find_by_oid::<StaticSecret, SecretRow, _>(&fixture.pool, &StaticSecret::oid(secret))
            .await
            .unwrap()
            .expect("the row exists");
    assert_eq!(by_oid.name, Some(fixture.name("lookup")));
    assert_eq!(by_oid.foreign_id.as_deref(), Some(foreign_id.as_str()));
    assert!(
        model::find_by_oid::<StaticSecret, SecretRow, _>(&fixture.pool, "ssr_not-an-oid")
            .await
            .unwrap()
            .is_none()
    );
    let by_foreign =
        model::find_by_foreign_id::<StaticSecret, SecretRow, _>(&fixture.pool, &foreign_id)
            .await
            .unwrap()
            .expect("foreign_id lookup");
    assert_eq!(by_foreign.id, secret);
    let by_ident = model::find_by_ident::<StaticSecret, SecretRow, _>(&fixture.pool, &foreign_id)
        .await
        .unwrap()
        .expect("ident lookup falls back to foreign_id");
    assert_eq!(by_ident.id, secret);
    let by_ident_oid = model::find_by_ident::<StaticSecret, SecretRow, _>(
        &fixture.pool,
        &StaticSecret::oid(secret),
    )
    .await
    .unwrap()
    .expect("ident lookup accepts an oid");
    assert_eq!(by_ident_oid.id, secret);

    assert_eq!(
        StaticSecret::not_found().to_string(),
        "StaticSecret not found"
    );

    assert_eq!(
        model::delete::<StaticSecret, _>(&fixture.pool, secret)
            .await
            .unwrap(),
        1
    );
    assert!(
        model::find_by_oid::<StaticSecret, SecretRow, _>(&fixture.pool, &StaticSecret::oid(secret))
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn api_keys_are_soft_deleted_without_touching_updated_at() {
    let Some(fixture) = Fixture::new().await else {
        return;
    };
    let token_hash = format!("{:064x}", rand::random::<u128>());
    let sql = write::insert_returning_sql(
        ApiKey::TABLE,
        &["user_id", "name", "token_hash"],
        "id, name, created_at, updated_at",
    );
    let row: ApiKeyTestRow = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(fixture.admin)
        .bind(fixture.name("key"))
        .bind(&token_hash)
        .fetch_one(&fixture.pool)
        .await
        .unwrap();
    assert_eq!(row.created_at, row.updated_at);
    // A soft delete writes only `deleted_at`, so mark updated_at first and
    // require it to survive.
    sqlx::query("UPDATE api_keys SET updated_at = created_at - interval '1 day' WHERE id = $1")
        .bind(row.id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    let before: PrimitiveDateTime =
        sqlx::query_scalar("SELECT updated_at FROM api_keys WHERE id = $1")
            .bind(row.id)
            .fetch_one(&fixture.pool)
            .await
            .unwrap();

    assert_eq!(
        model::delete::<ApiKey, _>(&fixture.pool, row.id)
            .await
            .unwrap(),
        1
    );
    assert!(
        model::find_by_oid::<ApiKey, ApiKeyTestRow, _>(&fixture.pool, &ApiKey::oid(row.id))
            .await
            .unwrap()
            .is_none(),
        "the soft-deleted row is out of the model scope"
    );
    let (deleted_at, updated_at): (Option<PrimitiveDateTime>, PrimitiveDateTime) =
        sqlx::query_as("SELECT deleted_at, updated_at FROM api_keys WHERE id = $1")
            .bind(row.id)
            .fetch_one(&fixture.pool)
            .await
            .unwrap();
    assert!(deleted_at.is_some());
    assert_eq!(updated_at, before);
}

#[tokio::test]
async fn write_helpers_bump_updated_at_only_on_a_change() {
    let Some(fixture) = Fixture::new().await else {
        return;
    };
    let sql = write::insert_returning_sql(
        StaticSecret::TABLE,
        &["name", "foreign_id", "created_by_id"],
        "id, name, foreign_id, created_at, updated_at",
    );
    let row: SecretRow = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(fixture.name("written"))
        .bind(fixture.name("written-foreign"))
        .bind(fixture.admin)
        .fetch_one(&fixture.pool)
        .await
        .unwrap();
    assert_eq!(row.created_at, row.updated_at);
    sqlx::query(
        "UPDATE static_secrets SET updated_at = created_at - interval '1 day' WHERE id = $1",
    )
    .bind(row.id)
    .execute(&fixture.pool)
    .await
    .unwrap();
    let old_updated_at: PrimitiveDateTime =
        sqlx::query_scalar("SELECT updated_at FROM static_secrets WHERE id = $1")
            .bind(row.id)
            .fetch_one(&fixture.pool)
            .await
            .unwrap();

    // Writing the same name affects no row and leaves updated_at alone.
    let sql = write::update_changed_sql(StaticSecret::TABLE, &["name"]);
    let affected = sqlx::query(sqlx::AssertSqlSafe(sql.as_str()))
        .bind(&row.name)
        .bind(row.id)
        .execute(&fixture.pool)
        .await
        .unwrap()
        .rows_affected();
    assert_eq!(affected, 0);
    let unchanged: PrimitiveDateTime =
        sqlx::query_scalar("SELECT updated_at FROM static_secrets WHERE id = $1")
            .bind(row.id)
            .fetch_one(&fixture.pool)
            .await
            .unwrap();
    assert_eq!(unchanged, old_updated_at);

    // A real change bumps updated_at.
    let affected = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(fixture.name("renamed"))
        .bind(row.id)
        .execute(&fixture.pool)
        .await
        .unwrap()
        .rows_affected();
    assert_eq!(affected, 1);
    let (name, changed): (Option<String>, PrimitiveDateTime) =
        sqlx::query_as("SELECT name, updated_at FROM static_secrets WHERE id = $1")
            .bind(row.id)
            .fetch_one(&fixture.pool)
            .await
            .unwrap();
    assert_eq!(name, Some(fixture.name("renamed")));
    assert!(changed > old_updated_at);
}
