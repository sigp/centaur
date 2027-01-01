//! Fork addition: which Mattermost channels an agent may use.
//!
//! The catalog lists the channels the Mattermost bot belongs to; api-rs
//! refreshes it from Mattermost and the Console's channel picker reads it.
//! [`mattermost_channels`] resolves a principal's channel grants for its
//! sandbox token, which api-rs's Mattermost proxy enforces.

use sqlx::{PgPool, Row};

use crate::{Result, areas::principals::like_pattern};

/// Active owners of verified DMs. Proxy identity and grants must agree.
pub const DM_OWNERS_SQL: &str = include_str!("../sql/mattermost_dm_owners.sql");

/// The env vars api-rs reads to reach Mattermost as the bot.
pub const BASE_URL_ENV: &str = "MATTERMOST_BASE_URL";
pub const BOT_TOKEN_ENV: &str = "MATTERMOST_BOT_TOKEN";

/// A principal's own conversation, keyed `mattermost-channel-<channel id>`.
const OWN_CHANNEL_FOREIGN_ID: &str = "^mattermost-channel-[a-z0-9]{26}$";
const OWN_CHANNEL_PREFIX_LEN: i32 = "mattermost-channel-".len() as i32;

/// A channel the bot belongs to, as Mattermost lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteChannel {
    pub id: String,
    pub team_id: String,
    pub team_name: String,
    pub name: String,
    pub display_name: String,
    pub private: bool,
    pub archived: bool,
}

/// Replace the catalog with `channels`, all seen by the bot `bot_user_id`:
/// every existing row is deactivated, then each listed channel is upserted and
/// reactivated unless archived.
pub async fn replace_catalog(
    pool: &PgPool,
    bot_user_id: &str,
    channels: &[RemoteChannel],
) -> Result<()> {
    let mut tx = pool.begin().await?;
    sqlx::query(
        "UPDATE mattermost_bot_channels SET active = false, updated_at = (now() AT TIME ZONE 'UTC')",
    )
    .execute(&mut *tx)
    .await?;
    for channel in channels {
        sqlx::query(
            "INSERT INTO mattermost_bot_channels \
               (channel_id, team_id, team_name, bot_user_id, name, display_name, private, archived, \
                active, last_seen_at, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, NOT $8, (now() AT TIME ZONE 'UTC'), \
                     (now() AT TIME ZONE 'UTC'), (now() AT TIME ZONE 'UTC')) \
             ON CONFLICT (channel_id) DO UPDATE SET \
               team_id = EXCLUDED.team_id, team_name = EXCLUDED.team_name, \
               bot_user_id = EXCLUDED.bot_user_id, name = EXCLUDED.name, \
               display_name = EXCLUDED.display_name, private = EXCLUDED.private, \
               archived = EXCLUDED.archived, active = EXCLUDED.active, \
               last_seen_at = EXCLUDED.last_seen_at, updated_at = EXCLUDED.updated_at",
        )
        .bind(&channel.id)
        .bind(&channel.team_id)
        .bind(&channel.team_name)
        .bind(bot_user_id)
        .bind(&channel.name)
        .bind(&channel.display_name)
        .bind(channel.private)
        .bind(channel.archived)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Whether the catalog has not been refreshed within `max_age_secs`, or never.
pub async fn catalog_is_stale(pool: &PgPool, max_age_secs: i64) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT COALESCE(max(last_seen_at) < (now() AT TIME ZONE 'UTC') - make_interval(secs => $1), true) \
         FROM mattermost_bot_channels",
    )
    .bind(max_age_secs as f64)
    .fetch_one(pool)
    .await?)
}

/// A channel whose membership is due for a refresh.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StaleMembership {
    pub id: i64,
    pub channel_id: String,
}

/// Active private channels whose members were last refreshed more than
/// `refreshed_before_secs` ago (or never), skipping those attempted within
/// `attempted_before_secs`; never-refreshed first, at most `limit`.
pub async fn stale_memberships(
    pool: &PgPool,
    refreshed_before_secs: i64,
    attempted_before_secs: i64,
    limit: i64,
) -> Result<Vec<StaleMembership>> {
    let rows = sqlx::query(
        "SELECT id, channel_id FROM mattermost_bot_channels \
         WHERE active AND NOT archived AND private \
           AND (membership_refreshed_at IS NULL \
                OR membership_refreshed_at < (now() AT TIME ZONE 'UTC') - make_interval(secs => $1)) \
           AND (membership_last_attempted_at IS NULL \
                OR membership_last_attempted_at < (now() AT TIME ZONE 'UTC') - make_interval(secs => $2)) \
         ORDER BY membership_refreshed_at ASC NULLS FIRST, id \
         LIMIT $3",
    )
    .bind(refreshed_before_secs as f64)
    .bind(attempted_before_secs as f64)
    .bind(limit)
    .fetch_all(pool)
    .await?;
    rows.iter()
        .map(|row| {
            Ok(StaleMembership {
                id: row.try_get("id")?,
                channel_id: row.try_get("channel_id")?,
            })
        })
        .collect()
}

/// Record that a membership refresh of channel `id` started.
pub async fn start_membership_attempt(pool: &PgPool, id: i64) -> Result<()> {
    sqlx::query(
        "UPDATE mattermost_bot_channels SET membership_last_attempted_at = (now() AT TIME ZONE 'UTC'), \
           membership_error = NULL, updated_at = (now() AT TIME ZONE 'UTC') WHERE id = $1",
    )
    .bind(id)
    .execute(pool)
    .await?;
    Ok(())
}

/// Store channel `id`'s active member emails (lowercased, sorted, unique) as
/// freshly refreshed.
pub async fn record_members(pool: &PgPool, id: i64, member_emails: &[String]) -> Result<()> {
    sqlx::query(
        "UPDATE mattermost_bot_channels SET member_emails = $2, \
           membership_refreshed_at = (now() AT TIME ZONE 'UTC'), membership_error = NULL, \
           updated_at = (now() AT TIME ZONE 'UTC') WHERE id = $1",
    )
    .bind(id)
    .bind(member_emails)
    .execute(pool)
    .await?;
    Ok(())
}

/// Record a failed membership refresh; the channel waits out the retry
/// interval before the next attempt.
pub async fn record_membership_error(pool: &PgPool, id: i64, message: &str) -> Result<()> {
    sqlx::query(
        "UPDATE mattermost_bot_channels SET membership_last_attempted_at = (now() AT TIME ZONE 'UTC'), \
           membership_error = $2, updated_at = (now() AT TIME ZONE 'UTC') WHERE id = $1",
    )
    .bind(id)
    .bind(message)
    .execute(pool)
    .await?;
    Ok(())
}

/// Forget an attempt after a transient failure, so the next pass retries
/// channel `id`.
pub async fn forget_membership_attempt(pool: &PgPool, id: i64) -> Result<()> {
    sqlx::query(
        "UPDATE mattermost_bot_channels SET membership_last_attempted_at = NULL, \
           updated_at = (now() AT TIME ZONE 'UTC') WHERE id = $1",
    )
    .bind(id)
    .execute(pool)
    .await?;
    Ok(())
}

/// Whether any active private Mattermost channel has never had its membership
/// refreshed.
pub async fn private_memberships_loading(pool: &PgPool) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM mattermost_bot_channels \
         WHERE active AND NOT archived AND private AND membership_refreshed_at IS NULL)",
    )
    .fetch_one(pool)
    .await?)
}

/// Whether this process has the settings the catalog refresh needs.
pub fn catalog_configured() -> bool {
    [BASE_URL_ENV, BOT_TOKEN_ENV].iter().all(|name| {
        std::env::var(name)
            .map(|value| !value.trim().is_empty())
            .unwrap_or(false)
    })
}

/// Why the Console's picker has no catalog to offer, if it has none.
pub async fn catalog_error(pool: &PgPool) -> Result<Option<&'static str>> {
    if !catalog_configured() {
        return Ok(Some(
            "MATTERMOST_BASE_URL and MATTERMOST_BOT_TOKEN are not configured.",
        ));
    }
    let any: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM mattermost_bot_channels)")
        .fetch_one(pool)
        .await?;
    Ok((!any)
        .then_some("Mattermost channel catalog is loading. Enter a channel ID or reload shortly."))
}

/// One row in the Console's Mattermost channel picker.
#[derive(Clone, Debug, PartialEq, Eq, sqlx::FromRow)]
pub struct MattermostChannelOption {
    pub channel_id: String,
    pub team_name: String,
    pub name: String,
    pub display_name: String,
    pub private: bool,
}

/// The catalog rows for `ids` (at most 200) when any are given; otherwise up
/// to 20 active channels whose name, display name or id contains `q`,
/// skipping `exclude_channel_ids`.
pub async fn channel_options(
    pool: &PgPool,
    ids: &[String],
    q: Option<&str>,
    exclude_channel_ids: &[String],
) -> Result<Vec<MattermostChannelOption>> {
    let ids: Vec<String> = ids
        .iter()
        .map(|id| id.trim().to_owned())
        .filter(|id| !id.is_empty())
        .take(200)
        .collect();
    if !ids.is_empty() {
        return Ok(sqlx::query_as(
            "SELECT channel_id, team_name, name, display_name, private \
             FROM mattermost_bot_channels WHERE channel_id = ANY($1) \
             ORDER BY lower(display_name), channel_id",
        )
        .bind(&ids)
        .fetch_all(pool)
        .await?);
    }
    let search = q.map(str::trim).filter(|q| !q.is_empty()).map(like_pattern);
    Ok(sqlx::query_as(
        "SELECT channel_id, team_name, name, display_name, private \
         FROM mattermost_bot_channels \
         WHERE active AND NOT archived AND NOT (channel_id = ANY($1)) \
           AND ($2::text IS NULL OR name ILIKE $2 OR display_name ILIKE $2 OR channel_id ILIKE $2) \
         ORDER BY lower(display_name), channel_id LIMIT 20",
    )
    .bind(exclude_channel_ids)
    .bind(search)
    .fetch_all(pool)
    .await?)
}

/// The Mattermost channels a principal may upload to, download from, and read
/// the history of: its own conversation's channel, plus every channel granted
/// to it, to its roles, or to its fallback principal and that principal's roles.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct MattermostChannels {
    pub upload: Vec<String>,
    pub download: Vec<String>,
    pub history: Vec<String>,
}

pub async fn mattermost_channels(
    pool: &PgPool,
    principal_id: i64,
    fallback_principal_id: Option<i64>,
) -> Result<MattermostChannels> {
    let fallback_principal_id = fallback_principal_id.filter(|&id| id != principal_id);
    let rows = sqlx::query(
        "SELECT channel_id, bool_or(upload) AS upload, bool_or(download) AS download, bool_or(history) AS history \
         FROM ( \
             SELECT channel_id, upload_enabled AS upload, download_enabled AS download, history_enabled AS history \
             FROM mattermost_channel_permissions \
             WHERE principal_id = $1 \
                OR role_id IN (SELECT role_id FROM principal_roles WHERE principal_id = $1) \
                OR ($2::bigint IS NOT NULL AND ( \
                    principal_id = $2 \
                    OR role_id IN (SELECT role_id FROM principal_roles WHERE principal_id = $2) \
                )) \
             UNION ALL \
             SELECT substring(foreign_id FROM $4 + 1), true, true, true \
             FROM principals WHERE id = $1 AND foreign_id ~ $3 \
         ) grants \
         GROUP BY channel_id ORDER BY channel_id",
    )
    .bind(principal_id)
    .bind(fallback_principal_id)
    .bind(OWN_CHANNEL_FOREIGN_ID)
    .bind(OWN_CHANNEL_PREFIX_LEN)
    .fetch_all(pool)
    .await?;
    let mut channels = MattermostChannels::default();
    for row in rows {
        let channel: String = row.try_get("channel_id")?;
        if row.try_get("upload")? {
            channels.upload.push(channel.clone());
        }
        if row.try_get("download")? {
            channels.download.push(channel.clone());
        }
        if row.try_get("history")? {
            channels.history.push(channel);
        }
    }
    Ok(channels)
}
