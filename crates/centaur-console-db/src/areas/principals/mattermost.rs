//! Fork addition: Mattermost channel permissions of principals and roles.
//!
//! Mirrors the Slack permission code in this area. Mattermost ids are
//! lowercase, so channel ids are trimmed but never case-folded.

use std::collections::BTreeMap;

use serde::Deserialize;
use sqlx::{PgConnection, PgPool};

use super::request::PermissionWrite;
use super::{
    PERMISSION_ATTRIBUTES, PERMISSION_COLUMNS, PermissionPayload, PermissionRow, PrincipalError,
    Result,
};
use crate::areas::secrets::Grantee;
use crate::validation::ValidateFields;
use crate::validation::rules::{BLANK_MESSAGE, matches};

pub(crate) const MATTERMOST_CHANNEL_ID_PATTERN: &str = r"^[a-z0-9]{26}$";

const TABLE: &str = "mattermost_channel_permissions";

/// Body of `PUT /principals|roles/:id/mattermost_channel_permissions`.
///
/// An absent or null list is an empty replacement.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct MattermostPermissionSetWrite {
    #[serde(default)]
    pub mattermost_channel_permissions: Option<Vec<PermissionWrite>>,
}

impl MattermostPermissionSetWrite {
    pub fn rows(&self) -> &[PermissionWrite] {
        self.mattermost_channel_permissions
            .as_deref()
            .unwrap_or_default()
    }
}

fn channel_id_rule(value: &str, _: &()) -> garde::Result {
    if value.is_empty() {
        return Err(garde::Error::new(BLANK_MESSAGE));
    }
    if !matches(MATTERMOST_CHANNEL_ID_PATTERN, value) {
        return Err(garde::Error::new("is invalid"));
    }
    Ok(())
}

fn at_least_one_permission(row: &PermissionDraft, _: &()) -> garde::Result {
    if row.upload_enabled || row.download_enabled || row.history_enabled {
        return Ok(());
    }
    Err(garde::Error::new(
        "Select at least one Mattermost permission",
    ))
}

#[derive(Clone, Debug, garde::Validate)]
#[garde(allow_unvalidated)]
#[garde(custom(at_least_one_permission))]
struct PermissionDraft {
    #[garde(custom(channel_id_rule))]
    channel_id: String,
    upload_enabled: bool,
    download_enabled: bool,
    history_enabled: bool,
}

impl PermissionDraft {
    fn payload(&self) -> PermissionPayload {
        PermissionPayload {
            channel_id: self.channel_id.clone(),
            upload_enabled: self.upload_enabled,
            download_enabled: self.download_enabled,
            history_enabled: self.history_enabled,
        }
    }
}

fn normalized_channel_id(value: &str) -> String {
    value.trim().to_owned()
}

/// One row per channel, flags OR-ed across repeated rows.
fn normalized_rows(rows: &[PermissionWrite]) -> Vec<PermissionDraft> {
    let mut by_channel: BTreeMap<String, PermissionDraft> = BTreeMap::new();
    for row in rows {
        let channel_id = normalized_channel_id(row.channel_id.as_deref().unwrap_or_default());
        let draft = by_channel
            .entry(channel_id.clone())
            .or_insert_with(|| PermissionDraft {
                channel_id,
                upload_enabled: false,
                download_enabled: false,
                history_enabled: false,
            });
        for attribute in PERMISSION_ATTRIBUTES {
            if row.flag(attribute) == Some(true) {
                match attribute {
                    "upload_enabled" => draft.upload_enabled = true,
                    "download_enabled" => draft.download_enabled = true,
                    _ => draft.history_enabled = true,
                }
            }
        }
    }
    by_channel.into_values().collect()
}

/// Merge permission rows by channel, OR-ing flags, without changing case.
pub(crate) fn merge_permissions(rows: &[PermissionRow]) -> Vec<PermissionPayload> {
    let mut by_channel: BTreeMap<&str, [bool; 3]> = BTreeMap::new();
    for row in rows {
        let entry = by_channel
            .entry(row.channel_id.trim())
            .or_insert([false; 3]);
        entry[0] |= row.upload_enabled;
        entry[1] |= row.download_enabled;
        entry[2] |= row.history_enabled;
    }
    by_channel
        .into_iter()
        .map(|(channel, flags)| PermissionPayload {
            channel_id: channel.to_owned(),
            upload_enabled: flags[0],
            download_enabled: flags[1],
            history_enabled: flags[2],
        })
        .collect()
}

pub(crate) async fn direct_permissions(
    pool: &PgPool,
    owner: Grantee,
) -> Result<Vec<PermissionRow>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {PERMISSION_COLUMNS} FROM {} ORDER BY channel_id, id",
        owner.owner_sql(TABLE)
    )))
    .bind(owner.id())
    .fetch_all(pool)
    .await?)
}

pub(crate) async fn role_permissions(
    pool: &PgPool,
    role_ids: &[i64],
) -> Result<Vec<PermissionRow>> {
    if role_ids.is_empty() {
        return Ok(Vec::new());
    }
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {PERMISSION_COLUMNS} FROM {TABLE} WHERE role_id = ANY($1) ORDER BY id"
    )))
    .bind(role_ids)
    .fetch_all(pool)
    .await?)
}

/// The channel ids a principal's or role's own Mattermost rows cover.
pub async fn mattermost_permission_channel_ids(
    pool: &PgPool,
    principal_id: Option<i64>,
    role_id: Option<i64>,
) -> Result<Vec<String>> {
    let owner = match (principal_id, role_id) {
        (Some(id), _) => Grantee::Principal(id),
        (_, Some(id)) => Grantee::Role(id),
        _ => return Ok(Vec::new()),
    };
    Ok(sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT channel_id FROM {} ORDER BY id",
        owner.owner_sql(TABLE)
    )))
    .bind(owner.id())
    .fetch_all(pool)
    .await?)
}

async fn replace_in_tx(
    conn: &mut PgConnection,
    owner: Grantee,
    rows: &[PermissionWrite],
) -> Result<Vec<PermissionPayload>> {
    let rows = normalized_rows(rows);
    for row in &rows {
        row.validate_fields()?;
    }
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "DELETE FROM {}",
        owner.owner_sql(TABLE)
    )))
    .bind(owner.id())
    .execute(&mut *conn)
    .await?;
    for row in &rows {
        sqlx::query(
            "INSERT INTO mattermost_channel_permissions \
               (principal_id, role_id, channel_id, upload_enabled, download_enabled, \
                history_enabled, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, (now() AT TIME ZONE 'UTC'), (now() AT TIME ZONE 'UTC'))",
        )
        .bind(owner.principal_id())
        .bind(owner.role_id())
        .bind(&row.channel_id)
        .bind(row.upload_enabled)
        .bind(row.download_enabled)
        .bind(row.history_enabled)
        .execute(&mut *conn)
        .await?;
    }
    Ok(rows.iter().map(PermissionDraft::payload).collect())
}

/// Replace every Mattermost permission row of `owner` with `rows`.
pub async fn replace_mattermost_channel_permissions(
    pool: &PgPool,
    owner: Grantee,
    rows: &[PermissionWrite],
) -> Result<Vec<PermissionPayload>> {
    let mut tx = pool.begin().await?;
    let payload = replace_in_tx(&mut tx, owner, rows).await?;
    tx.commit().await?;
    Ok(payload)
}

/// Delete one channel's row from `owner`; not found when it has none.
pub async fn destroy_mattermost_channel_permission(
    pool: &PgPool,
    owner: Grantee,
    channel_id: &str,
) -> Result<()> {
    let channel_id = normalized_channel_id(channel_id);
    let deleted = sqlx::query(sqlx::AssertSqlSafe(format!(
        "DELETE FROM {} AND channel_id = $2",
        owner.owner_sql(TABLE)
    )))
    .bind(owner.id())
    .bind(&channel_id)
    .execute(pool)
    .await?
    .rows_affected();
    if deleted == 0 {
        return Err(PrincipalError::NotFound(
            "MattermostChannelPermission not found".to_owned(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(channel: Option<&str>, up: bool, down: bool, hist: bool) -> PermissionWrite {
        PermissionWrite {
            channel_id: channel.map(str::to_owned),
            upload_enabled: Some(up),
            download_enabled: Some(down),
            history_enabled: Some(hist),
        }
    }

    const CHANNEL: &str = "abcdefghij0123456789abcdef";

    #[test]
    fn rows_keep_case_trim_and_merge_flags() {
        let rows = normalized_rows(&[
            write(Some(&format!(" {CHANNEL} ")), true, false, false),
            write(Some(CHANNEL), false, true, false),
        ]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].channel_id, CHANNEL);
        assert!(rows[0].upload_enabled && rows[0].download_enabled && !rows[0].history_enabled);
    }

    #[test]
    fn validation_rejects_other_ids_and_empty_flags() {
        let check = |channel: &str, up| {
            normalized_rows(&[write(Some(channel), up, false, false)])
                .iter()
                .all(|row| row.validate_fields().is_ok())
        };
        assert!(check(CHANNEL, true));
        assert!(!check(CHANNEL, false));
        assert!(!check("C0DIFFNEW1", true));
        assert!(!check(&CHANNEL.to_uppercase(), true));
        assert!(!check("", true));
        assert!(!check(&format!("{CHANNEL}0"), true));
    }

    #[test]
    fn merge_keeps_case_and_ors_flags() {
        let row = |id, up, down| PermissionRow {
            id,
            principal_id: Some(1),
            role_id: None,
            channel_id: CHANNEL.to_owned(),
            upload_enabled: up,
            download_enabled: down,
            history_enabled: false,
        };
        let merged = merge_permissions(&[row(1, true, false), row(2, false, true)]);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].channel_id, CHANNEL);
        assert!(merged[0].upload_enabled && merged[0].download_enabled);
    }

    async fn database() -> Option<PgPool> {
        let Ok(url) = std::env::var("CONSOLE_DB_TEST_DATABASE_URL") else {
            assert!(
                std::env::var_os("CI").is_none(),
                "CONSOLE_DB_TEST_DATABASE_URL must be set in CI"
            );
            eprintln!("skipping: set CONSOLE_DB_TEST_DATABASE_URL");
            return None;
        };
        Some(
            sqlx::postgres::PgPoolOptions::new()
                .max_connections(2)
                .connect(&url)
                .await
                .expect("connect to the test database"),
        )
    }

    #[tokio::test]
    async fn replace_and_destroy_work_for_a_principal_and_a_role() {
        let Some(pool) = database().await else {
            return;
        };
        let suffix: u64 = rand::random();
        let user: i64 = sqlx::query_scalar(
            "INSERT INTO users (email, name, status, admin, created_at, updated_at) \
             VALUES ($1, 'Mm Perms', 'active', true, now(), now()) RETURNING id",
        )
        .bind(format!("mm-perms-{suffix}@example.test"))
        .fetch_one(&pool)
        .await
        .unwrap();
        let principal: i64 = sqlx::query_scalar(
            "INSERT INTO principals (foreign_id, name, kind, labels, created_by_id, created_at, updated_at) \
             VALUES ($1, 'mm', 'mattermost_channel', '{}'::jsonb, $2, now(), now()) RETURNING id",
        )
        .bind(format!("mm-perms-p-{suffix}"))
        .bind(user)
        .fetch_one(&pool)
        .await
        .unwrap();
        let role: i64 = sqlx::query_scalar(
            "INSERT INTO roles (foreign_id, name, labels, assign_by_default, created_by_id, created_at, updated_at) \
             VALUES ($1, 'mm', '{}'::jsonb, false, $2, now(), now()) RETURNING id",
        )
        .bind(format!("mm-perms-r-{suffix}"))
        .bind(user)
        .fetch_one(&pool)
        .await
        .unwrap();

        let other = "zyxwvutsrq9876543210zyxwvu";
        for owner in [Grantee::Principal(principal), Grantee::Role(role)] {
            // A Slack-shaped id is rejected and leaves existing rows untouched.
            let bad = replace_mattermost_channel_permissions(
                &pool,
                owner,
                &[write(Some("C0DIFFNEW1"), true, false, false)],
            )
            .await;
            assert!(matches!(bad, Err(PrincipalError::Validation(_))));

            let saved = replace_mattermost_channel_permissions(
                &pool,
                owner,
                &[
                    write(Some(CHANNEL), true, false, true),
                    write(Some(other), false, true, false),
                ],
            )
            .await
            .unwrap();
            assert_eq!(saved.len(), 2);
            let ids = match owner {
                Grantee::Principal(id) => mattermost_permission_channel_ids(&pool, Some(id), None),
                Grantee::Role(id) => mattermost_permission_channel_ids(&pool, None, Some(id)),
            }
            .await
            .unwrap();
            assert_eq!(ids.len(), 2);

            destroy_mattermost_channel_permission(&pool, owner, CHANNEL)
                .await
                .unwrap();
            let again = destroy_mattermost_channel_permission(&pool, owner, CHANNEL).await;
            assert!(matches!(again, Err(PrincipalError::NotFound(_))));
            let rows = direct_permissions(&pool, owner).await.unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].channel_id, other);

            replace_mattermost_channel_permissions(&pool, owner, &[])
                .await
                .unwrap();
            assert!(direct_permissions(&pool, owner).await.unwrap().is_empty());
        }

        sqlx::query("DELETE FROM principals WHERE id = $1")
            .bind(principal)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM roles WHERE id = $1")
            .bind(role)
            .execute(&pool)
            .await
            .unwrap();
    }
}
