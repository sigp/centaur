//! Keeps the Console's Mattermost channel catalog current.
//!
//! Every [`PASS_INTERVAL`] a pass lists the teams the bot belongs to and, per
//! team, the channels it belongs to, then replaces the catalog. A Postgres
//! advisory lock keeps each pass to one api-rs replica at a time, and a pass
//! skips the refresh when another replica refreshed the catalog moments ago.

use std::{collections::BTreeMap, time::Duration};

use centaur_console_db::mattermost_channels::{self, RemoteChannel};
use serde_json::Value;
use sqlx::PgPool;
use tokio::time::{MissedTickBehavior, interval};
use tracing::{info, warn};

use super::{MattermostProxyConfig, is_valid_id, str_field};
use crate::ApiError;

const PASS_INTERVAL: Duration = Duration::from_secs(10 * 60);
/// Shorter than a pass, so each pass refreshes while replicas that wake
/// together do not repeat it.
const CATALOG_MAX_AGE_SECS: i64 = 5 * 60;
const CATALOG_LOCK: i64 = 0x6d6d_6361_7463_6174; // "mmcatcat"

/// Refresh the catalog until the process exits, when the Mattermost settings
/// are present. `console_db` must allow writes.
pub fn spawn_mattermost_channel_catalog_refresh(console_db: PgPool) {
    let Some(config) = MattermostProxyConfig::from_env() else {
        info!(
            "MATTERMOST_BASE_URL and MATTERMOST_BOT_TOKEN are not configured; the Mattermost channel catalog will not refresh"
        );
        return;
    };
    let policy = std::env::var("CENTAUR_MATTERMOST_CHANNEL_POLICY").ok();
    tokio::spawn(async move {
        let mut ticker = interval(PASS_INTERVAL);
        ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            ticker.tick().await;
            refresh(&console_db, &config, policy.as_deref()).await;
        }
    });
    info!(
        interval_secs = PASS_INTERVAL.as_secs(),
        "started Mattermost channel catalog refresh"
    );
}

async fn refresh(pool: &PgPool, config: &MattermostProxyConfig, policy: Option<&str>) {
    let result = with_lock(pool, CATALOG_LOCK, async {
        if mattermost_channels::catalog_is_stale(pool, CATALOG_MAX_AGE_SECS).await? {
            let count = sync_channels(pool, config).await?;
            info!(channels = count, "refreshed the Mattermost channel catalog");
        }
        if let Some(policy) = policy {
            match centaur_console_db::mattermost_policy::reconcile(pool, policy).await {
                Ok(changed) => info!(changed, "reconciled Mattermost channel policy"),
                Err(error) => warn!(%error, "Mattermost channel policy rolled back"),
            }
        }
        Ok(())
    })
    .await;
    if let Err(error) = result {
        warn!(%error, "Mattermost channel catalog refresh failed");
    }
}

/// Run `work` holding session advisory lock `key`; skip it when another
/// process holds the lock.
async fn with_lock(
    pool: &PgPool,
    key: i64,
    work: impl Future<Output = Result<(), ApiError>>,
) -> Result<(), ApiError> {
    let mut conn = pool.acquire().await.map_err(internal)?;
    let locked: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock($1)")
        .bind(key)
        .fetch_one(&mut *conn)
        .await
        .map_err(internal)?;
    if !locked {
        return Ok(());
    }
    let result = work.await;
    let _ = sqlx::query("SELECT pg_advisory_unlock($1)")
        .bind(key)
        .execute(&mut *conn)
        .await;
    result
}

/// Replace the catalog with every public and private channel the bot belongs
/// to, archived ones included.
async fn sync_channels(pool: &PgPool, config: &MattermostProxyConfig) -> Result<usize, ApiError> {
    let me = config.get("/users/me", &[]).await?;
    let bot_user_id = str_field(&me, "id")
        .filter(|id| is_valid_id(id))
        .ok_or_else(|| ApiError::Internal("Mattermost /users/me returned no user ID".to_owned()))?
        .to_owned();
    let teams = config.get("/users/me/teams", &[]).await?;
    let teams = teams
        .as_array()
        .ok_or_else(|| ApiError::Internal("Mattermost returned no team list".to_owned()))?;

    let mut channels: BTreeMap<String, RemoteChannel> = BTreeMap::new();
    for team in teams {
        let Some(team_id) = str_field(team, "id").filter(|id| is_valid_id(id)) else {
            continue;
        };
        let team_name = str_field(team, "name").unwrap_or_default();
        let listed = config
            .get(
                &format!("/users/me/teams/{team_id}/channels"),
                &[("include_deleted", "true".to_owned())],
            )
            .await?;
        let listed = listed.as_array().ok_or_else(|| {
            ApiError::Internal("Mattermost returned no channel list for a team".to_owned())
        })?;
        for channel in listed {
            if let Some(channel) = parse_channel(channel, team_id, team_name) {
                channels.insert(channel.id.clone(), channel);
            }
        }
    }
    let mut channels: Vec<RemoteChannel> = channels.into_values().collect();
    channels.sort_by(|a, b| {
        (a.display_name.to_lowercase(), &a.id).cmp(&(b.display_name.to_lowercase(), &b.id))
    });
    mattermost_channels::replace_catalog(pool, &bot_user_id, &channels).await?;
    Ok(channels.len())
}

/// A public or private channel with a valid ID. Direct and group messages are
/// not catalogued.
fn parse_channel(channel: &Value, team_id: &str, team_name: &str) -> Option<RemoteChannel> {
    let id = str_field(channel, "id").filter(|id| is_valid_id(id))?;
    let private = match str_field(channel, "type")? {
        "O" => false,
        "P" => true,
        _ => return None,
    };
    let name = str_field(channel, "name").filter(|name| !name.is_empty())?;
    let display_name = str_field(channel, "display_name")
        .filter(|name| !name.is_empty())
        .unwrap_or(name);
    Some(RemoteChannel {
        id: id.to_owned(),
        team_id: team_id.to_owned(),
        team_name: team_name.to_owned(),
        name: name.to_owned(),
        display_name: display_name.to_owned(),
        private,
        archived: channel
            .get("delete_at")
            .and_then(Value::as_i64)
            .is_some_and(|delete_at| delete_at > 0),
    })
}

fn internal(error: impl std::fmt::Display) -> ApiError {
    ApiError::Internal(error.to_string())
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use axum::{Json, Router, extract::Path, routing::get};
    use serde_json::json;
    use sqlx::{Connection, PgConnection, postgres::PgPoolOptions};

    use super::*;

    fn mid(prefix: &str) -> String {
        format!("{prefix:z<26}")
    }

    #[test]
    fn parses_only_open_and_private_channels() {
        let channel = parse_channel(
            &json!({"id": mid("a"), "type": "P", "name": "ops", "display_name": "Ops", "delete_at": 5}),
            &mid("t"),
            "team",
        )
        .unwrap();
        assert_eq!(
            channel,
            RemoteChannel {
                id: mid("a"),
                team_id: mid("t"),
                team_name: "team".to_owned(),
                name: "ops".to_owned(),
                display_name: "Ops".to_owned(),
                private: true,
                archived: true,
            }
        );
        let open = json!({"id": mid("b"), "type": "O", "name": "town-square", "delete_at": 0});
        let open = parse_channel(&open, &mid("t"), "team").unwrap();
        assert!(!open.private && !open.archived);
        assert_eq!(open.display_name, "town-square");
        for rejected in [
            json!({"id": mid("c"), "type": "D", "name": "x__y"}),
            json!({"id": mid("d"), "type": "G", "name": "group"}),
            json!({"id": "SHORT", "type": "O", "name": "bad"}),
            json!({"id": mid("e"), "type": "O"}),
        ] {
            assert!(parse_channel(&rejected, &mid("t"), "team").is_none());
        }
    }

    #[tokio::test]
    async fn refreshes_the_catalog_from_mattermost() {
        let Ok(url) = std::env::var("CONSOLE_DB_TEST_DATABASE_URL") else {
            assert!(
                std::env::var_os("CI").is_none(),
                "CONSOLE_DB_TEST_DATABASE_URL must be set in CI"
            );
            return;
        };
        let mut admin = PgConnection::connect(&url).await.unwrap();
        let mut suffix = [0_u8; 8];
        getrandom::fill(&mut suffix).unwrap();
        let name = format!("mattermost_catalog_{}", hex::encode(suffix));
        sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
            "CREATE DATABASE {name} TEMPLATE template0"
        )))
        .execute(&mut admin)
        .await
        .unwrap();
        let options = url
            .parse::<sqlx::postgres::PgConnectOptions>()
            .unwrap()
            .database(&name);
        let pool = PgPoolOptions::new().connect_with(options).await.unwrap();
        centaur_console_db::migrate(&pool).await.unwrap();
        // A channel the bot no longer belongs to is deactivated by the refresh.
        sqlx::query(
            "INSERT INTO mattermost_bot_channels (channel_id, team_id, team_name, bot_user_id, \
               name, display_name, active, created_at, updated_at) \
             VALUES ($1, $2, 'team', $3, 'gone', 'Gone', true, now(), now())",
        )
        .bind(mid("gone"))
        .bind(mid("team"))
        .bind(mid("bot"))
        .execute(&pool)
        .await
        .unwrap();

        let calls = Arc::new(Mutex::new(0_usize));
        let counted = calls.clone();
        let (team, bot) = (mid("team"), mid("bot"));
        let app = Router::new()
            .route(
                "/api/v4/users/me",
                get({
                    let counted = counted.clone();
                    let bot = bot.clone();
                    move || async move {
                        *counted.lock().unwrap() += 1;
                        Json(json!({"id": bot}))
                    }
                }),
            )
            .route(
                "/api/v4/users/me/teams",
                get({
                    let team = team.clone();
                    move || async move { Json(json!([{"id": team, "name": "team"}])) }
                }),
            )
            .route(
                "/api/v4/users/me/teams/{team_id}/channels",
                get(move |Path(team_id): Path<String>| {
                    let team = team.clone();
                    async move {
                        assert_eq!(team_id, team);
                        Json(json!([
                            {"id": mid("open"), "type": "O", "name": "open", "display_name": "Open", "delete_at": 0},
                            {"id": mid("secret"), "type": "P", "name": "secret", "display_name": "Secret", "delete_at": 0},
                            {"id": mid("old"), "type": "O", "name": "old", "display_name": "Old", "delete_at": 9},
                            {"id": mid("direct"), "type": "D", "name": "a__b", "display_name": ""}
                        ]))
                    }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let config = MattermostProxyConfig::new(
            Some(format!("http://{address}")),
            Some("test-token".to_owned()),
            1,
        )
        .unwrap();

        refresh(&pool, &config, None).await;

        let rows: Vec<(String, String, bool, bool, bool)> = sqlx::query_as(
            "SELECT name, team_name, private, archived, active \
             FROM mattermost_bot_channels ORDER BY name",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        let row = |name: &str, flags: [bool; 3]| {
            (
                name.to_owned(),
                "team".to_owned(),
                flags[0],
                flags[1],
                flags[2],
            )
        };
        assert_eq!(
            rows,
            vec![
                row("gone", [false, false, false]),
                row("old", [false, true, false]),
                row("open", [false, false, true]),
                row("secret", [true, false, true]),
            ]
        );

        // The catalog is fresh, so a second pass calls Mattermost for nothing.
        let answered = *calls.lock().unwrap();
        refresh(&pool, &config, None).await;
        assert_eq!(*calls.lock().unwrap(), answered);

        check_channel_policy(&pool, &config).await;
        pool.close().await;
        sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
            "DROP DATABASE {name} WITH (FORCE)"
        )))
        .execute(&mut admin)
        .await
        .unwrap();
    }

    // Use the isolated database and real catalog populated above.
    async fn check_channel_policy(pool: &PgPool, config: &MattermostProxyConfig) {
        let admin: i64 = sqlx::query_scalar(
            "INSERT INTO users(email, admin, status, created_at, updated_at) \
             VALUES ('ops@example.com', true, 'active', now(), now()) RETURNING id",
        )
        .fetch_one(pool)
        .await
        .unwrap();
        for channel in ["open", "secret", "direct", "old", "gone"] {
            sqlx::query(
                "INSERT INTO principals(foreign_id, created_by_id, created_at, updated_at) \
                 VALUES ($1, $2, now(), now())",
            )
            .bind(format!("mattermost-channel-{}", mid(channel)))
            .bind(admin)
            .execute(pool)
            .await
            .unwrap();
        }
        sqlx::query(
            "INSERT INTO roles(foreign_id, name, created_by_id, created_at, updated_at) \
             VALUES ('staff', 'Staff', $1, now(), now()), ('ops', 'Ops', $1, now(), now())",
        )
        .bind(admin)
        .execute(pool)
        .await
        .unwrap();
        sqlx::raw_sql(
            "INSERT INTO bots(slug, name, access_mode) VALUES ('ops', 'Ops', 'everyone');
             INSERT INTO principal_roles(principal_id, role_id, created_at, updated_at)
             SELECT p.id, r.id, now(), now() FROM principals p CROSS JOIN roles r
             WHERE r.foreign_id = 'ops' AND p.foreign_id LIKE 'mattermost-channel-%';",
        )
        .execute(pool)
        .await
        .unwrap();

        let open = json!({"channel_id": mid("open"), "team":"team", "name":"open",
                          "private":false, "roles":["staff"], "bot":null});
        let secret = json!({"channel_id": mid("secret"), "team":"team", "name":"secret",
                            "private":true, "roles":["staff","ops"], "bot":"ops"});
        let policy = json!([open, secret]).to_string();
        refresh(pool, config, Some(&policy)).await;
        let snapshot = async || {
            sqlx::query_as::<_, (String, String, Option<String>, i64)>(
                "SELECT p.foreign_id, string_agg(r.foreign_id, ',' ORDER BY r.foreign_id), \
                        b.slug, p.sync_config_cache_version FROM principals p \
                 JOIN principal_roles pr ON pr.principal_id = p.id JOIN roles r ON pr.role_id = r.id \
                 LEFT JOIN bots b ON b.id = p.default_bot_id \
                 WHERE p.foreign_id LIKE 'mattermost-channel-%' GROUP BY p.id,b.slug ORDER BY 1",
            ).fetch_all(pool).await.unwrap()
        };
        let initial = snapshot().await;
        assert_eq!(initial.len(), 5);
        for (id, roles, bot, _) in &initial {
            let expected = if id.ends_with(&mid("open")) {
                ("staff", None)
            } else if id.ends_with(&mid("secret")) {
                ("ops,staff", Some("ops"))
            } else {
                ("ops", None)
            };
            assert_eq!((roles.as_str(), bot.as_deref()), expected);
        }

        use centaur_console_db::mattermost_policy::reconcile;
        assert_eq!(reconcile(pool, &policy).await.unwrap(), 0);
        assert_eq!(snapshot().await, initial); // No proxy cache invalidation.
        let mut changed = open.clone();
        changed["roles"] = json!(["ops"]);
        for (field, value) in [
            ("name", json!("renamed")),
            ("team", json!("other")),
            ("private", json!(false)),
            ("roles", json!(["missing"])),
            ("bot", json!("missing")),
            ("channel_id", json!(mid("direct"))),
            ("channel_id", json!(mid("old"))),
            ("channel_id", json!(mid("gone"))),
        ] {
            let mut invalid = secret.clone();
            invalid[field] = value;
            assert!(
                reconcile(pool, &json!([changed, invalid]).to_string())
                    .await
                    .is_err()
            );
            assert_eq!(snapshot().await, initial); // The first change rolled back.
        }
        let mut cleared = secret.clone();
        cleared["bot"] = Value::Null;
        assert_eq!(
            reconcile(pool, &json!([changed, cleared]).to_string())
                .await
                .unwrap(),
            2
        );
        assert_eq!(reconcile(pool, &policy).await.unwrap(), 2);
        assert_eq!(reconcile(pool, &policy).await.unwrap(), 0);
    }
}
