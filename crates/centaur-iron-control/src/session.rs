//! Per-session principal registration.
//!
//! Roles are registered once at startup (see [`crate::register_role`]); a
//! When a session starts, [`SessionRegistrar`] upserts the session's principal.
//! Iron-control owns default role assignment for brand-new principals, while
//! existing principals keep their current assignments so operator revocations
//! in console or ``centaur-perms`` remain sticky. The principal is derived from
//! the thread key (see [`crate::derive_principal`]).

use std::collections::BTreeMap;

use centaur_session_core::{ChatDestination, ThreadKey};
use serde_json::Value;

use crate::IronControlClient;
use crate::error::{IronControlError, Result};
use crate::models::{Principal, PrincipalInput, SlackChannelPermissionInput};
use crate::principal::{
    PrincipalRef, derive_github_requester_principal, derive_principal_with_slack_team,
    derive_slack_requester_principal, is_direct_message, slack_conversation_id,
};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct SessionPrincipalMetadata<'a> {
    actor_user_id: Option<&'a str>,
    slack_team_id: Option<&'a str>,
    slack_user_email: Option<&'a str>,
    mattermost_channel_type: Option<&'a str>,
    mattermost_user_email: Option<&'a str>,
    conversation_name: Option<&'a str>,
}

impl<'a> SessionPrincipalMetadata<'a> {
    fn from_session_metadata(metadata: Option<&'a Value>) -> Self {
        let Some(metadata) = metadata else {
            return Self::default();
        };
        Self {
            actor_user_id: metadata
                .get("slack_user_id")
                .or_else(|| metadata.get("aad_object_id"))
                .or_else(|| metadata.get("user_id"))
                .and_then(Value::as_str),
            slack_team_id: metadata.get("slack_team_id").and_then(Value::as_str),
            slack_user_email: metadata.get("slack_user_email").and_then(Value::as_str),
            mattermost_channel_type: metadata
                .get("mattermost_channel_type")
                .and_then(Value::as_str),
            mattermost_user_email: metadata
                .get("mattermost_user_email")
                .and_then(Value::as_str),
            conversation_name: metadata
                .get("slack_conversation_name")
                .or_else(|| metadata.get("discord_conversation_name"))
                .or_else(|| metadata.get("mattermost_conversation_name"))
                .or_else(|| metadata.get("linear_conversation_name"))
                .or_else(|| metadata.get("teams_conversation_name"))
                .and_then(Value::as_str),
        }
    }
}

/// Registers a session's principal against iron-control at session start.
///
/// Cheap to clone (the inner [`IronControlClient`] shares a connection pool),
/// so it can live on a shared runtime handle.
#[derive(Clone, Debug)]
pub struct SessionRegistrar {
    client: IronControlClient,
}

impl SessionRegistrar {
    pub fn new(client: IronControlClient) -> Self {
        Self { client }
    }

    /// Upsert the principal for ``thread_key`` using the session metadata the
    /// ingress supplied. Returns the upserted principal record (its ``id`` is
    /// the OID) so callers can bind the session's egress proxy to the same
    /// identity.
    ///
    /// Re-registering an existing channel/user refreshes identity metadata but
    /// leaves its role assignments to iron-control.
    pub async fn register_session(
        &self,
        thread_key: &str,
        metadata: Option<&Value>,
    ) -> Result<Principal> {
        self.resolve_session(thread_key, metadata, true).await
    }

    /// Resolve a session principal, optionally creating it when absent.
    ///
    /// With `create_if_missing` disabled, an existing principal is returned
    /// without a create-capable foreign-ID upsert. This keeps preapproved-only
    /// admission fail-closed even if an operator concurrently deletes it.
    pub async fn resolve_session(
        &self,
        thread_key: &str,
        metadata: Option<&Value>,
        create_if_missing: bool,
    ) -> Result<Principal> {
        let metadata = SessionPrincipalMetadata::from_session_metadata(metadata);
        let principal = derive_principal_with_slack_team(
            thread_key,
            metadata.actor_user_id,
            metadata.slack_team_id,
            metadata.conversation_name,
        )?;
        let mut input = principal.to_principal_input();
        apply_slack_dm_email(thread_key, metadata.slack_user_email, &mut input);
        let mattermost_email = apply_mattermost_dm_email(
            thread_key,
            metadata.mattermost_channel_type,
            metadata.mattermost_user_email,
            &mut input,
        );
        let existing = self
            .merge_existing_labels(&mut input, create_if_missing)
            .await?;
        // A previous turn or an operator may have set a generic email. Only
        // carry owner-only authorization forward with fresh DM metadata.
        if input.foreign_id.starts_with("mattermost-channel-") {
            set_dm_owner(&mut input.labels, mattermost_email.as_deref());
        }
        let slack_permission = session_slack_permission(thread_key, &input, existing.is_some());
        let record = match principal_write(existing, create_if_missing) {
            PrincipalWrite::UseExisting(record) => {
                self.refresh_mattermost_dm_email(record, &input).await?
            }
            PrincipalWrite::Upsert => self.client.upsert_principal(&input).await?,
            PrincipalWrite::Reject => {
                return Err(IronControlError::SessionPrincipalNotPreapproved {
                    foreign_id: input.foreign_id,
                });
            }
        };
        if let Some(permission) = slack_permission {
            self.client
                .upsert_slack_channel_permission(&record.id, &permission)
                .await?;
        }
        Ok(record)
    }

    /// Bind the principal of the human requesting this turn, resolved from the
    /// execute metadata (see `requester_plan`): fetched for authenticated
    /// Console executions and upserted for Slack channel and GitHub turns.
    /// Returns ``Ok(None)`` when the metadata carries no eligible requester.
    /// For Slack that includes DM threads (the conversation principal already
    /// is the user's) and requesters not proven to belong to the Slack app's
    /// home team, which prevents Slack Connect users from supplying requester
    /// credentials to a shared channel turn.
    ///
    /// Unlike [`Self::register_session`], this never writes Slack channel
    /// permissions: the requester principal only scopes proxy credentials, and
    /// the conversation principal already owns the thread's Slack permission.
    /// Roles are left to iron-control's default assignment, as for sessions.
    pub async fn register_requester(
        &self,
        thread_key: &str,
        metadata: Option<&Value>,
    ) -> Result<Option<Principal>> {
        self.resolve_requester(thread_key, metadata, true).await
    }

    /// Resolve the human requesting a turn. When creation is disabled, a
    /// missing derived requester is omitted so an approved conversation can
    /// proceed without implicitly approving that user for a future DM.
    pub async fn resolve_requester(
        &self,
        thread_key: &str,
        metadata: Option<&Value>,
        create_if_missing: bool,
    ) -> Result<Option<Principal>> {
        let Some(metadata) = metadata else {
            return Ok(None);
        };
        match requester_plan(thread_key, metadata) {
            None => Ok(None),
            // The console owns console-user principals: fetch, never upsert.
            Some(RequesterPlan::FetchExisting(foreign_id)) => {
                self.client.get_principal(&foreign_id).await.map(Some)
            }
            Some(RequesterPlan::UpsertDerived(principal)) => {
                let mut input = principal.to_principal_input();
                set_slack_email(
                    &mut input,
                    metadata.get("slack_user_email").and_then(Value::as_str),
                );
                let existing = self
                    .merge_existing_labels(&mut input, create_if_missing)
                    .await?;
                match principal_write(existing, create_if_missing) {
                    PrincipalWrite::UseExisting(principal) => Ok(Some(principal)),
                    PrincipalWrite::Upsert => Ok(Some(self.client.upsert_principal(&input).await?)),
                    PrincipalWrite::Reject => Ok(None),
                }
            }
        }
    }

    pub async fn get_principal(&self, principal: &str) -> Result<Principal> {
        self.client.get_principal(principal).await
    }

    pub async fn get_tool_principal(&self, principal: &str) -> Result<(Principal, Vec<String>)> {
        self.client.get_tool_principal(principal).await
    }

    /// Preapproved admission reuses an existing principal without a
    /// create-capable upsert, which would leave a Mattermost DM principal an
    /// admin created without its owner's verified email. Write just the DM
    /// labels through an update by principal ID, which cannot create a
    /// principal, and skip the write when the label already matches. Roles
    /// and every other field are untouched.
    async fn refresh_mattermost_dm_email(
        &self,
        record: Principal,
        input: &PrincipalInput,
    ) -> Result<Principal> {
        if !input.foreign_id.starts_with("mattermost-channel-") {
            return Ok(record);
        }
        let mut labels = record.labels.clone();
        let email = input.labels.get(MATTERMOST_DM_OWNER).map(String::as_str);
        set_dm_owner(&mut labels, email);
        if let Some(email) = email {
            labels.insert(PRINCIPAL_EMAIL_LABEL.to_owned(), email.to_owned());
        }
        if labels == record.labels {
            return Ok(record);
        }
        match self
            .client
            .update_principal_labels(&record.id, &labels)
            .await
        {
            Err(error) if error.is_not_found() => {
                Err(IronControlError::SessionPrincipalNotPreapproved {
                    foreign_id: record.foreign_id.unwrap_or(record.id),
                })
            }
            result => result,
        }
    }

    /// Fold an existing principal's labels under the freshly derived ones so
    /// labels an operator or the console added survive re-registration.
    /// Returns the existing record when one was found.
    async fn merge_existing_labels(
        &self,
        input: &mut PrincipalInput,
        allow_email_match: bool,
    ) -> Result<Option<Principal>> {
        let Some(existing) = self
            .client
            .find_principal_for_input(input, allow_email_match)
            .await?
        else {
            return Ok(None);
        };
        merge_labels(&existing.labels, input);
        Ok(Some(existing))
    }
}

/// Fold ``existing`` labels under ``input``'s, so freshly derived labels win
/// while labels added by an operator or the console survive re-registration.
fn merge_labels(existing: &BTreeMap<String, String>, input: &mut PrincipalInput) {
    let mut labels = existing.clone();
    labels.extend(std::mem::take(&mut input.labels));
    input.labels = labels;
}

/// How a derived principal is resolved against iron-control.
#[derive(Debug, Eq, PartialEq)]
enum PrincipalWrite {
    /// Return the existing record without a create-capable upsert.
    UseExisting(Principal),
    /// Upsert the derived identity (creating it, or refreshing its metadata).
    Upsert,
    /// The principal is absent and may not be created.
    Reject,
}

fn principal_write(existing: Option<Principal>, create_if_missing: bool) -> PrincipalWrite {
    match (existing, create_if_missing) {
        (_, true) => PrincipalWrite::Upsert,
        (Some(existing), false) => PrincipalWrite::UseExisting(existing),
        (None, false) => PrincipalWrite::Reject,
    }
}

/// The Slack permission a session registration writes. New principals get
/// their channel's permission; existing channel principals keep operator edits,
/// while DM user principals are refreshed so each DM stays reachable.
fn session_slack_permission(
    thread_key: &str,
    input: &PrincipalInput,
    exists: bool,
) -> Option<SlackChannelPermissionInput> {
    let permission = slack_permission_for_thread(
        thread_key,
        input.slack_channel_id.as_deref(),
        input.slack_user_id.as_deref(),
    )?;
    (!exists || is_direct_message(Some(&permission.channel_id))).then_some(permission)
}

/// How a turn's requester principal is resolved from the execute metadata.
/// Adding a source is one arm here, not another branch in the registrar.
#[derive(Debug)]
enum RequesterPlan {
    /// Fetch a principal the console service provisioned for its
    /// authenticated user. The API server strips this metadata field from
    /// every caller except the authenticated Console service, so checking the
    /// field also covers Console replies to non-Console threads.
    FetchExisting(String),
    /// Upsert the api-rs-owned per-user principal derived from the ingress's
    /// verified actor identity (Slack channel turns, GitHub turns).
    UpsertDerived(PrincipalRef),
}

fn requester_plan(thread_key: &str, metadata: &Value) -> Option<RequesterPlan> {
    if metadata.get("requester_principal_foreign_id").is_some() {
        let foreign_id = metadata
            .get("requester_principal_foreign_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|foreign_id| !foreign_id.is_empty())?;
        return Some(RequesterPlan::FetchExisting(foreign_id.to_owned()));
    }
    // githubbot forwards the comment author (`user_id`, `user_name`) from the
    // signature-verified webhook payload. Let the derivation helper recognize
    // every GitHub-owned session family, including work sessions.
    if let Some(principal) = metadata
        .get("user_id")
        .and_then(Value::as_str)
        .and_then(|user_id| {
            derive_github_requester_principal(
                thread_key,
                user_id,
                metadata.get("user_name").and_then(Value::as_str),
            )
        })
    {
        return Some(RequesterPlan::UpsertDerived(principal));
    }
    let slack_team_id = eligible_slack_requester_team(metadata)?;
    let slack_user_id = metadata.get("slack_user_id").and_then(Value::as_str)?;
    derive_slack_requester_principal(
        thread_key,
        slack_user_id,
        slack_team_id,
        metadata.get("slack_display_name").and_then(Value::as_str),
    )
    .map(RequesterPlan::UpsertDerived)
}

fn eligible_slack_requester_team(metadata: &Value) -> Option<&str> {
    let requester_team = metadata
        .get("slack_team_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|team| !team.is_empty())?;
    let home_team = metadata
        .get("slack_home_team_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|team| !team.is_empty())?;
    (requester_team == home_team).then_some(requester_team)
}

fn slack_permission_for_thread(
    thread_key: &str,
    slack_channel_id: Option<&str>,
    slack_user_id: Option<&str>,
) -> Option<SlackChannelPermissionInput> {
    if let Some(channel_id) = slack_channel_id {
        let channel_id = channel_id.trim();
        return (!is_direct_message(Some(channel_id)))
            .then(|| slack_permission(channel_id.to_owned()));
    }

    slack_user_id?;
    let conversation_id = slack_conversation_id(thread_key)?;
    is_direct_message(Some(conversation_id)).then(|| slack_permission(conversation_id.to_owned()))
}

fn apply_slack_dm_email(
    thread_key: &str,
    slack_user_email: Option<&str>,
    input: &mut PrincipalInput,
) {
    let Some(conversation_id) = slack_conversation_id(thread_key) else {
        return;
    };
    if is_direct_message(Some(conversation_id)) {
        set_slack_email(input, slack_user_email);
    }
}

/// Label Console's reconciliation reads a principal's email from (the first of
/// its `EMAIL_LABELS`).
const PRINCIPAL_EMAIL_LABEL: &str = "email";

/// Mattermost's channel type for a one-to-one direct message.
const MATTERMOST_DIRECT_CHANNEL_TYPE: &str = "D";
const MATTERMOST_DM_OWNER: &str = "centaur.mattermost_dm_email";

fn set_dm_owner(labels: &mut BTreeMap<String, String>, verified: Option<&str>) {
    if let Some(email) = verified {
        labels.insert(MATTERMOST_DM_OWNER.to_owned(), email.to_owned());
    } else {
        labels.remove(MATTERMOST_DM_OWNER);
    }
}

/// Stamp the Mattermost author's verified email on a Mattermost DM channel
/// principal. The ingress sends `mattermost_user_email` only for a verified
/// address and marks the DM with `mattermost_channel_type`; the thread key
/// alone cannot tell a DM channel from any other. Both must hold on a
/// Mattermost thread, so the email is ignored on every other thread kind and
/// on public, private and group channels. Like Slack's DM email, a blank
/// value leaves the principal untouched and a fresh value replaces the label.
/// Returns the email it stamped.
fn apply_mattermost_dm_email(
    thread_key: &str,
    channel_type: Option<&str>,
    user_email: Option<&str>,
    input: &mut PrincipalInput,
) -> Option<String> {
    let email = mattermost_dm_email(thread_key, channel_type, user_email)?;
    input
        .labels
        .insert(PRINCIPAL_EMAIL_LABEL.to_owned(), email.clone());
    Some(email)
}

/// The trimmed email to stamp, only for a Mattermost DM thread.
fn mattermost_dm_email(
    thread_key: &str,
    channel_type: Option<&str>,
    user_email: Option<&str>,
) -> Option<String> {
    if channel_type.map(str::trim) != Some(MATTERMOST_DIRECT_CHANNEL_TYPE) {
        return None;
    }
    let is_mattermost = matches!(
        ThreadKey::parse(thread_key.to_owned())
            .ok()
            .and_then(|key| key.chat_destination()),
        Some(ChatDestination::Mattermost { .. })
    );
    if !is_mattermost {
        return None;
    }
    user_email
        .map(str::trim)
        .filter(|email| !email.is_empty())
        .map(str::to_owned)
}

/// Stamp ``slack_email`` on a user principal, skipping blank emails. Shared by
/// the DM session path and the channel requester path so a user carries the
/// same identity either way.
fn set_slack_email(input: &mut PrincipalInput, slack_user_email: Option<&str>) {
    let Some(email) = slack_user_email
        .map(str::trim)
        .filter(|email| !email.is_empty())
    else {
        return;
    };
    if input.slack_user_id.is_some() {
        input.slack_email = Some(email.to_owned());
    }
}

fn slack_permission(channel_id: String) -> SlackChannelPermissionInput {
    SlackChannelPermissionInput {
        channel_id,
        upload_enabled: true,
        download_enabled: true,
        history_enabled: true,
    }
}

#[cfg(test)]
mod tests {
    use crate::{PrincipalDerivationError, derive_principal};
    use serde_json::json;

    use super::*;

    #[test]
    fn session_principal_metadata_prefers_slack_user_then_teams_ids() {
        assert_eq!(
            SessionPrincipalMetadata::from_session_metadata(Some(&json!({
                "slack_user_id": "U1",
                "aad_object_id": "aad-user-1",
                "user_id": "teams-user-1"
            })))
            .actor_user_id,
            Some("U1")
        );
        assert_eq!(
            SessionPrincipalMetadata::from_session_metadata(Some(&json!({
                "aad_object_id": "aad-user-1",
                "user_id": "teams-user-1"
            })))
            .actor_user_id,
            Some("aad-user-1")
        );
        assert_eq!(
            SessionPrincipalMetadata::from_session_metadata(Some(&json!({
                "user_id": "teams-user-1"
            })))
            .actor_user_id,
            Some("teams-user-1")
        );
    }

    #[test]
    fn session_principal_metadata_accepts_teams_name() {
        assert_eq!(
            SessionPrincipalMetadata::from_session_metadata(Some(&json!({
                "teams_conversation_name": "Casey Harper"
            })))
            .conversation_name,
            Some("Casey Harper")
        );
    }

    #[test]
    fn session_principal_metadata_accepts_mattermost_name() {
        assert_eq!(
            SessionPrincipalMetadata::from_session_metadata(Some(&json!({
                "mattermost_conversation_name": "ops-alerts"
            })))
            .conversation_name,
            Some("ops-alerts")
        );
    }

    #[test]
    fn session_principal_metadata_carries_slack_team_id() {
        assert_eq!(
            SessionPrincipalMetadata::from_session_metadata(Some(&json!({
                "slack_team_id": "T123"
            })))
            .slack_team_id,
            Some("T123")
        );
    }

    #[test]
    fn session_principal_metadata_carries_slack_user_email() {
        assert_eq!(
            SessionPrincipalMetadata::from_session_metadata(Some(&json!({
                "slack_user_email": "ada@example.com"
            })))
            .slack_user_email,
            Some("ada@example.com")
        );
    }

    #[test]
    fn slack_dm_email_applies_only_to_dm_user_principals() {
        let mut dm_input = derive_principal("slack:T123:D123:ts", Some("U123"), None)
            .expect("DM principal should be derivable")
            .to_principal_input();
        apply_slack_dm_email(
            "slack:T123:D123:1773364194.179929",
            Some(" ada@example.com "),
            &mut dm_input,
        );
        assert_eq!(dm_input.slack_email.as_deref(), Some("ada@example.com"));

        let mut channel_input = derive_principal("slack:T123:C123:ts", Some("U123"), None)
            .expect("channel principal should be derivable")
            .to_principal_input();
        apply_slack_dm_email(
            "slack:T123:C123:1773364194.179929",
            Some("ada@example.com"),
            &mut channel_input,
        );
        assert_eq!(channel_input.slack_email, None);
    }

    fn mattermost_key(channel_id: &str) -> String {
        use base64::Engine;
        format!(
            "mattermost:{}:{}",
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(channel_id),
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode("0123456789abcdefghijklmn"),
        )
    }

    fn mattermost_input(thread_key: &str) -> PrincipalInput {
        derive_principal(thread_key, Some("mattermost-user"), None)
            .expect("principal should be derivable")
            .to_principal_input()
    }

    #[test]
    fn session_principal_metadata_carries_mattermost_dm_fields() {
        let raw = json!({
            "mattermost_channel_type": "D",
            "mattermost_user_email": "ada@example.com"
        });
        let metadata = SessionPrincipalMetadata::from_session_metadata(Some(&raw));
        assert_eq!(metadata.mattermost_channel_type, Some("D"));
        assert_eq!(metadata.mattermost_user_email, Some("ada@example.com"));
    }

    #[test]
    fn mattermost_dm_email_is_stamped_on_the_email_label() {
        let key = mattermost_key("abcdefghijklmnopqrstuvwx12");
        let mut input = mattermost_input(&key);
        apply_mattermost_dm_email(&key, Some("D"), Some(" ada@example.com "), &mut input);
        assert_eq!(
            input.labels.get("email").map(String::as_str),
            Some("ada@example.com")
        );
        assert_eq!(
            input
                .labels
                .get("mattermost_channel_id")
                .map(String::as_str),
            Some("abcdefghijklmnopqrstuvwx12"),
            "derived labels stay"
        );
    }

    #[test]
    fn mattermost_dm_email_needs_a_non_blank_email() {
        let key = mattermost_key("abcdefghijklmnopqrstuvwx12");
        for email in [None, Some(""), Some("   ")] {
            let mut input = mattermost_input(&key);
            apply_mattermost_dm_email(&key, Some("D"), email, &mut input);
            assert!(!input.labels.contains_key("email"), "{email:?}");
        }
    }

    #[test]
    fn mattermost_email_is_ignored_unless_the_channel_is_a_dm() {
        let key = mattermost_key("abcdefghijklmnopqrstuvwx12");
        for channel_type in [None, Some("O"), Some("P"), Some("G"), Some("d"), Some("")] {
            let mut input = mattermost_input(&key);
            apply_mattermost_dm_email(&key, channel_type, Some("ada@example.com"), &mut input);
            assert!(!input.labels.contains_key("email"), "{channel_type:?}");
        }
    }

    #[test]
    fn mattermost_email_is_ignored_on_other_thread_kinds() {
        let slack_dm = "slack:T123:D123:1773364194.179929";
        let mut input = derive_principal(slack_dm, Some("U123"), None)
            .expect("DM principal should be derivable")
            .to_principal_input();
        apply_mattermost_dm_email(slack_dm, Some("D"), Some("ada@example.com"), &mut input);
        assert!(!input.labels.contains_key("email"));
        assert_eq!(input.slack_email, None);

        let slack_channel = "slack:T123:C123:1773364194.179929";
        let mut input = derive_principal(slack_channel, Some("U123"), None)
            .expect("channel principal should be derivable")
            .to_principal_input();
        apply_mattermost_dm_email(
            slack_channel,
            Some("D"),
            Some("ada@example.com"),
            &mut input,
        );
        assert!(!input.labels.contains_key("email"));

        let malformed = "mattermost:not-base64!";
        let mut input = mattermost_input(malformed);
        apply_mattermost_dm_email(malformed, Some("D"), Some("ada@example.com"), &mut input);
        assert!(!input.labels.contains_key("email"));
    }

    #[test]
    fn slack_dm_email_ignores_mattermost_metadata() {
        let mut input = derive_principal("slack:T123:D123:ts", Some("U123"), None)
            .expect("DM principal should be derivable")
            .to_principal_input();
        let raw = json!({
            "mattermost_channel_type": "D",
            "mattermost_user_email": "mallory@example.com"
        });
        let metadata = SessionPrincipalMetadata::from_session_metadata(Some(&raw));
        apply_slack_dm_email(
            "slack:T123:D123:1773364194.179929",
            metadata.slack_user_email,
            &mut input,
        );
        assert_eq!(input.slack_email, None);
    }

    #[tokio::test]
    async fn register_session_rejects_slack_dm_without_team_id() {
        let registrar = SessionRegistrar::new(unconnected_client());
        let metadata = json!({ "slack_user_id": "U123" });

        let error = registrar
            .register_session("slack:D123:1773364194.179929", Some(&metadata))
            .await
            .unwrap_err();

        assert!(matches!(
            error,
            IronControlError::PrincipalDerivation(PrincipalDerivationError::MissingSlackTeamId)
        ));
    }

    #[tokio::test]
    async fn register_session_rejects_slack_dm_without_user_id() {
        let registrar = SessionRegistrar::new(unconnected_client());
        let metadata = json!({ "slack_team_id": "T123" });

        let error = registrar
            .register_session("slack:D123:1773364194.179929", Some(&metadata))
            .await
            .unwrap_err();

        assert!(matches!(
            error,
            IronControlError::PrincipalDerivation(PrincipalDerivationError::MissingSlackUserId)
        ));
    }

    #[test]
    fn principal_write_creates_only_when_allowed() {
        let existing = Principal {
            id: "prn_existing".to_owned(),
            foreign_id: Some("slack-channel-t123-c123".to_owned()),
            name: "Slack Channel #general".to_owned(),
            labels: Default::default(),
            sandbox_observability_enabled: true,
        };

        assert_eq!(
            principal_write(Some(existing.clone()), false),
            PrincipalWrite::UseExisting(existing.clone())
        );
        assert_eq!(principal_write(None, false), PrincipalWrite::Reject);
        assert_eq!(
            principal_write(Some(existing), true),
            PrincipalWrite::Upsert
        );
        assert_eq!(principal_write(None, true), PrincipalWrite::Upsert);
    }

    #[test]
    fn session_slack_permission_preserves_existing_channel_grants() {
        let permission = |thread_key: &str, actor: Option<&str>, exists: bool| {
            let input = derive_principal(thread_key, actor, None)
                .expect("principal should be derivable")
                .to_principal_input();
            session_slack_permission(thread_key, &input, exists)
                .map(|permission| permission.channel_id)
        };

        let channel = "slack:T123:C123:1773364194.179929";
        let dm = "slack:T123:D123:1773364194.179929";
        assert_eq!(
            permission(channel, Some("U123"), false).as_deref(),
            Some("C123")
        );
        assert_eq!(
            permission(channel, Some("U123"), true),
            None,
            "operator edits to an existing channel's permission must survive"
        );
        assert_eq!(permission(dm, Some("U123"), false).as_deref(), Some("D123"));
        assert_eq!(permission(dm, Some("U123"), true).as_deref(), Some("D123"));
        assert_eq!(permission("linear:issue-1", None, false), None);
    }

    #[test]
    fn merge_labels_keeps_existing_labels_under_derived_ones() {
        let mut input = derive_principal("slack:T123:C123:ts", None, None)
            .expect("channel principal should be derivable")
            .to_principal_input();
        let existing = BTreeMap::from([
            ("managed-by".to_owned(), "operator".to_owned()),
            ("team".to_owned(), "finance".to_owned()),
        ]);

        merge_labels(&existing, &mut input);

        assert_eq!(
            input.labels,
            BTreeMap::from([
                ("managed-by".to_owned(), "centaur".to_owned()),
                ("team".to_owned(), "finance".to_owned()),
            ])
        );
    }

    #[test]
    fn requester_plan_skips_ineligible_requesters() {
        let slack_requester = json!({
            "slack_user_id": "U123",
            "slack_team_id": "T123",
            "slack_home_team_id": "T123"
        });
        for (thread_key, metadata) in [
            // The DM conversation principal already is the user's.
            ("slack:T123:D123:1773364194.179929", slack_requester.clone()),
            ("linear:issue-1", slack_requester),
            (
                "slack:T123:C123:1773364194.179929",
                json!({
                    "aad_object_id": "aad-user-1",
                    "user_id": "teams-user-1",
                    "slack_team_id": "T123",
                    "slack_home_team_id": "T123"
                }),
            ),
            (
                "slack:T_HOME:C123:1773364194.179929",
                json!({
                    "slack_user_id": "U123",
                    "slack_team_id": "T_EXTERNAL",
                    "slack_home_team_id": "T_HOME"
                }),
            ),
            (
                "slack:T123:C123:1773364194.179929",
                json!({"slack_user_id": "U123", "slack_team_id": "T123"}),
            ),
            (
                "console:9f1b7a3c-2d4e-4f6a-8b0c-1d2e3f4a5b6c",
                json!({"user_email": "ada@example.com"}),
            ),
            ("github:acme/widgets:12", json!({"user_name": "ada"})),
            (
                "linear:issue-1",
                json!({"user_id": "90210001", "user_name": "ada"}),
            ),
        ] {
            assert!(
                requester_plan(thread_key, &metadata).is_none(),
                "{thread_key} {metadata}"
            );
        }
    }

    #[test]
    fn requester_plan_fetches_console_requesters_on_any_thread() {
        let metadata = json!({
            "requester_principal_foreign_id": " console-user-ada-example-com-abc123 "
        });
        for thread_key in [
            "console:9f1b7a3c-2d4e-4f6a-8b0c-1d2e3f4a5b6c",
            "slack:T123:C123:1773364194.179929",
        ] {
            let Some(RequesterPlan::FetchExisting(foreign_id)) =
                requester_plan(thread_key, &metadata)
            else {
                panic!("expected a console requester fetch for {thread_key}");
            };
            assert_eq!(foreign_id, "console-user-ada-example-com-abc123");
        }
    }

    #[test]
    fn requester_plan_upserts_home_team_slack_channel_requesters() {
        let Some(RequesterPlan::UpsertDerived(principal)) = requester_plan(
            "slack:T123:C123:1773364194.179929",
            &json!({
                "slack_user_id": "U123",
                "slack_team_id": "T123",
                "slack_home_team_id": "T123",
                "slack_display_name": "Ada Lovelace"
            }),
        ) else {
            panic!("expected a Slack requester upsert");
        };
        assert_eq!(principal.foreign_id, "user-t123-u123");
    }

    #[test]
    fn slack_email_applies_only_to_user_principals_with_non_blank_email() {
        let mut user_input = derive_principal("slack:T123:D123:ts", Some("U123"), None)
            .expect("DM principal should be derivable")
            .to_principal_input();
        set_slack_email(&mut user_input, Some(" ada@example.com "));
        assert_eq!(user_input.slack_email.as_deref(), Some("ada@example.com"));

        let mut blank_input = derive_principal("slack:T123:D123:ts", Some("U123"), None)
            .expect("DM principal should be derivable")
            .to_principal_input();
        set_slack_email(&mut blank_input, Some("   "));
        assert_eq!(blank_input.slack_email, None);

        let mut channel_input = derive_principal("slack:T123:C123:ts", None, None)
            .expect("channel principal should be derivable")
            .to_principal_input();
        set_slack_email(&mut channel_input, Some("ada@example.com"));
        assert_eq!(channel_input.slack_email, None);
    }

    #[test]
    fn requester_plan_resolves_github_work_session_keys() {
        let metadata = json!({
            "user_id": "90210001",
            "user_name": "ada"
        });

        for thread_key in [
            "github:acme/widgets:12",
            "github-issue:acme/widgets:12",
            "github-manage:acme/widgets:12",
        ] {
            let Some(RequesterPlan::UpsertDerived(principal)) =
                requester_plan(thread_key, &metadata)
            else {
                panic!("expected a GitHub requester for {thread_key}");
            };
            assert_eq!(principal.foreign_id, "github-user-90210001");
        }
    }

    #[test]
    fn requester_team_eligibility_requires_matching_non_blank_teams() {
        for metadata in [
            json!({"slack_home_team_id": "T123"}),
            json!({"slack_team_id": "T123"}),
            json!({"slack_team_id": "", "slack_home_team_id": "T123"}),
            json!({"slack_team_id": "T123", "slack_home_team_id": "   "}),
            json!({"slack_team_id": "T_EXTERNAL", "slack_home_team_id": "T_HOME"}),
        ] {
            assert_eq!(eligible_slack_requester_team(&metadata), None);
        }

        assert_eq!(
            eligible_slack_requester_team(&json!({
                "slack_team_id": " T123 ",
                "slack_home_team_id": "T123"
            })),
            Some("T123")
        );
    }

    #[test]
    fn slack_permission_for_thread_skips_dm_channel_fallback_without_user() {
        assert_eq!(
            slack_permission_for_thread("slack:D123:ts", Some("D123"), None),
            None
        );
    }

    /// A client whose pool never connects: for paths that fail before any
    /// Console call.
    fn unconnected_client() -> IronControlClient {
        let pool = sqlx::postgres::PgPoolOptions::new()
            .acquire_timeout(std::time::Duration::from_millis(200))
            .connect_lazy("postgres://unused@127.0.0.1:1/unused")
            .expect("a lazy pool never connects");
        IronControlClient::new(pool)
    }
}
