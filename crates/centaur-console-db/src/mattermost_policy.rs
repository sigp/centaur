//! Optional, authoritative role memberships and default bot for existing
//! Mattermost channel principals. Never provision a principal from a name.

use std::collections::HashSet;

use serde::Deserialize;
use sqlx::PgPool;

use crate::{Error, Result};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Channel {
    channel_id: String,
    team: String,
    name: String,
    private: bool,
    roles: Vec<String>,
    // Require an explicit null to clear the default.
    #[serde(deserialize_with = "Option::deserialize")]
    bot: Option<String>,
}

fn parse(json: &str) -> Result<Vec<Channel>> {
    let channels: Vec<Channel> = serde_json::from_str(json).map_err(|error| {
        Error::InvalidData(format!("invalid Mattermost channel policy: {error}"))
    })?;
    if channels.is_empty() {
        return Err(Error::InvalidData("empty Mattermost channel policy".into()));
    }
    let mut ids = HashSet::new();
    for channel in &channels {
        if channel.channel_id.len() != 26
            || !channel
                .channel_id
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
            || !ids.insert(&channel.channel_id)
            || channel.team.trim().is_empty()
            || channel.name.trim().is_empty()
            || channel.roles.is_empty()
            || channel.roles.iter().any(|role| role.trim().is_empty())
            || channel.roles.iter().collect::<HashSet<_>>().len() != channel.roles.len()
            || channel
                .bot
                .as_ref()
                .is_some_and(|bot| bot.trim().is_empty())
        {
            return Err(Error::InvalidData(format!(
                "invalid or duplicate Mattermost policy entry for {}",
                channel.name
            )));
        }
    }
    Ok(channels)
}

/// Apply one policy after a successful catalog refresh. A missing reference
/// rolls back the entire pass. Return the number of changed channels.
pub async fn reconcile(pool: &PgPool, json: &str) -> Result<usize> {
    let channels = parse(json)?;
    let mut tx = pool.begin().await?;
    let mut changed = 0;
    for channel in channels {
        // DMs also use the mattermost-channel- prefix, but are never catalogued.
        let (principal, current_bot): (i64, Option<i64>) = sqlx::query_as(
            "SELECT p.id, p.default_bot_id FROM mattermost_bot_channels m \
             JOIN principals p ON p.foreign_id = 'mattermost-channel-' || m.channel_id \
             WHERE m.channel_id = $1 AND m.team_name = $2 AND m.name = $3 AND m.private = $4 \
               AND m.active AND NOT m.archived AND p.console_user_id IS NULL \
               AND p.kind IN ('unknown', 'mattermost_channel') FOR UPDATE OF p FOR SHARE OF m",
        )
        .bind(&channel.channel_id)
        .bind(&channel.team)
        .bind(&channel.name)
        .bind(channel.private)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| {
            Error::InvalidData(format!(
                "missing or mismatched Mattermost channel or principal for {}",
                channel.name
            ))
        })?;
        let roles: Vec<i64> =
            sqlx::query_scalar("SELECT id FROM roles WHERE foreign_id = ANY($1) FOR SHARE")
                .bind(&channel.roles)
                .fetch_all(&mut *tx)
                .await?;
        if roles.len() != channel.roles.len() {
            return Err(Error::InvalidData(format!(
                "unknown role for {}",
                channel.name
            )));
        }
        let bot = match channel.bot {
            None => None,
            Some(slug) => Some(
                sqlx::query_scalar::<_, i64>(
                    "SELECT id FROM bots WHERE slug = $1 AND enabled FOR SHARE",
                )
                .bind(&slug)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or_else(|| Error::InvalidData(format!("missing or disabled bot {slug}")))?,
            ),
        };

        // Only write actual changes. Console's triggers invalidate the
        // affected proxy config on each membership change.
        let removed = sqlx::query(
            "DELETE FROM principal_roles WHERE principal_id = $1 AND NOT (role_id = ANY($2))",
        )
        .bind(principal)
        .bind(&roles)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        let added = sqlx::query(
            "INSERT INTO principal_roles (principal_id, role_id, created_at, updated_at) \
             SELECT $1, r, now(), now() FROM unnest($2::bigint[]) AS r \
             WHERE NOT EXISTS (SELECT 1 FROM principal_roles WHERE principal_id = $1 AND role_id = r) \
             ON CONFLICT (principal_id, role_id) DO NOTHING",
        ).bind(principal).bind(&roles).execute(&mut *tx).await?.rows_affected();
        if current_bot != bot {
            sqlx::query(
                "UPDATE principals SET default_bot_id = $2, updated_at = now() WHERE id = $1",
            )
            .bind(principal)
            .bind(bot)
            .execute(&mut *tx)
            .await?;
        }
        if removed + added > 0 || current_bot != bot {
            changed += 1;
        }
    }
    tx.commit().await?;
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn requires_explicit_unambiguous_bindings() {
        let entry = json!({"channel_id":"abcdefghijklmnopqrstuvwxyz","team":"team","name":"ops",
                           "private":true,"roles":["staff"],"bot":null});
        assert!(parse(&json!([entry]).to_string()).is_ok());
        assert!(parse(&json!([entry, entry]).to_string()).is_err());
        for field in ["channel_id", "team", "name", "private", "roles", "bot"] {
            let mut incomplete = entry.clone();
            incomplete.as_object_mut().unwrap().remove(field);
            assert!(parse(&json!([incomplete]).to_string()).is_err());
        }
        for (field, value) in [
            ("channel_id", json!("short")),
            ("bot", json!("")),
            ("roles", json!([])),
            ("roles", json!(["staff", "staff"])),
            ("typo", json!(true)),
        ] {
            let mut invalid = entry.clone();
            invalid[field] = value;
            assert!(parse(&json!([invalid]).to_string()).is_err());
        }
    }
}
