//! Admin-only workflow worker status and bounded `/job-tail` output reader.
//!
//! Lets trusted application backends (such as Slipway) inspect an active
//! workflow run's worker status and recent 32 KiB job output without inferring
//! state from a Mattermost channel and without ever provisioning a Hand,
//! renewing a lease, consuming `job_wait` output, or invoking a model.

use axum::{
    Extension, Json,
    extract::{Path, Query, State, rejection::QueryRejection},
};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    ApiError, AppState,
    auth::{AuthenticatedCaller, CallerClass},
    mattermost_workflow::{bounded_number, bounded_outcome, bounded_phase, label},
};

const MAX_QUERY_TEXT_CHARS: usize = 256;
const MAX_HAND_ID_LEN: usize = 128;
const MAX_PROFILE_LEN: usize = 128;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WorkerQuery {
    thread_key: String,
    principal: String,
    #[serde(default)]
    workflow_name: Option<String>,
    #[serde(default)]
    profile: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct OutputQuery {
    hand: String,
    thread_key: String,
    principal: String,
    #[serde(default)]
    workflow_name: Option<String>,
    #[serde(default)]
    profile: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ValidatedWorkerQuery {
    run_id: String,
    thread_key: String,
    principal: String,
    workflow_name: Option<String>,
    profile: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ValidatedOutputQuery {
    run_id: String,
    hand: String,
    thread_key: String,
    principal: String,
    workflow_name: Option<String>,
    profile: Option<String>,
}

fn require_admin(caller: &AuthenticatedCaller) -> Result<(), ApiError> {
    // Only a trusted application backend authenticating with the admin key may
    // supply thread_key/principal directly. Ingress bots, agents, Console
    // users, and bearer API clients never receive this authority.
    if caller.class() != CallerClass::Admin {
        return Err(ApiError::Forbidden("workflow worker access denied".into()));
    }
    Ok(())
}

fn parse_run_id(raw: &str) -> Result<String, ApiError> {
    Uuid::parse_str(raw)
        .map(|id| id.to_string())
        .map_err(|_| ApiError::BadRequest("invalid run_id".into()))
}

fn validate_required_text(value: &str, max_chars: usize, field: &str) -> Result<String, ApiError> {
    if value.is_empty()
        || value.trim().is_empty()
        || value.chars().count() > max_chars
        || value.chars().any(char::is_control)
    {
        return Err(ApiError::BadRequest(format!("invalid {field}")));
    }
    Ok(value.to_owned())
}

fn validate_optional_text(
    value: Option<String>,
    max_chars: usize,
    field: &str,
) -> Result<Option<String>, ApiError> {
    match value {
        None => Ok(None),
        Some(raw) if raw.is_empty() => Ok(None),
        Some(raw) => validate_required_text(&raw, max_chars, field).map(Some),
    }
}

fn validate_hand_id(value: &str) -> Result<String, ApiError> {
    if value.is_empty()
        || value.len() > MAX_HAND_ID_LEN
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        return Err(ApiError::BadRequest("invalid hand".into()));
    }
    Ok(value.to_owned())
}

fn validate_optional_profile(value: Option<String>) -> Result<Option<String>, ApiError> {
    match value {
        None => Ok(None),
        Some(raw) if raw.is_empty() => Ok(None),
        Some(raw) => {
            if raw.len() > MAX_PROFILE_LEN
                || !raw
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            {
                return Err(ApiError::BadRequest("invalid profile".into()));
            }
            Ok(Some(raw))
        }
    }
}

impl WorkerQuery {
    fn validate(self, run_id: &str) -> Result<ValidatedWorkerQuery, ApiError> {
        Ok(ValidatedWorkerQuery {
            run_id: parse_run_id(run_id)?,
            thread_key: validate_required_text(
                &self.thread_key,
                MAX_QUERY_TEXT_CHARS,
                "thread_key",
            )?,
            principal: validate_required_text(&self.principal, MAX_QUERY_TEXT_CHARS, "principal")?,
            workflow_name: validate_optional_text(
                self.workflow_name,
                MAX_QUERY_TEXT_CHARS,
                "workflow_name",
            )?,
            profile: validate_optional_profile(self.profile)?,
        })
    }
}

impl OutputQuery {
    fn validate(self, run_id: &str) -> Result<ValidatedOutputQuery, ApiError> {
        Ok(ValidatedOutputQuery {
            run_id: parse_run_id(run_id)?,
            hand: validate_hand_id(&self.hand)?,
            thread_key: validate_required_text(
                &self.thread_key,
                MAX_QUERY_TEXT_CHARS,
                "thread_key",
            )?,
            principal: validate_required_text(&self.principal, MAX_QUERY_TEXT_CHARS, "principal")?,
            workflow_name: validate_optional_text(
                self.workflow_name,
                MAX_QUERY_TEXT_CHARS,
                "workflow_name",
            )?,
            profile: validate_optional_profile(self.profile)?,
        })
    }
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct WorkerObservation {
    run_id: String,
    workflow_name: String,
    state: String,
    outcome: Option<String>,
    now: i64,
    started: i64,
    finished: Option<i64>,
    wake: Option<i64>,
    checkpoint: Option<Value>,
    checked: Option<i64>,
    hand: Option<String>,
    hand_state: Option<String>,
    hand_thread_key: Option<String>,
    hand_principal: Option<String>,
    lease_id: Option<String>,
    hand_profile: Option<String>,
    hand_lease_expires_at: Option<i64>,
    hand_deadline: Option<i64>,
}

impl WorkerObservation {
    fn terminal(&self) -> bool {
        matches!(self.state.as_str(), "completed" | "cancelled" | "failed")
    }

    fn number(&self, key: &str) -> Option<i64> {
        bounded_number(self.checkpoint.as_ref(), key)
    }

    fn effective_deadline(&self) -> Option<i64> {
        [
            self.number("deadline"),
            self.hand_deadline,
            self.hand_lease_expires_at,
        ]
        .into_iter()
        .flatten()
        .min()
    }

    fn next_check(&self) -> Option<i64> {
        self.wake.or_else(|| self.number("next_check"))
    }

    fn attachable(
        &self,
        expected_thread_key: &str,
        expected_principal: &str,
        requested_profile: Option<&str>,
    ) -> bool {
        let non_final = matches!(self.state.as_str(), "pending" | "running" | "sleeping");
        let hand_leased = self.hand_state.as_deref() == Some("leased")
            && self.hand.as_deref().is_some_and(|id| !id.is_empty())
            && self.lease_id.as_deref().is_some_and(|id| !id.is_empty());
        let owner_matches = self.hand_thread_key.as_deref() == Some(expected_thread_key)
            && self.hand_principal.as_deref() == Some(expected_principal);
        let lease_valid = self.hand_lease_expires_at.is_some_and(|end| end > self.now);
        // Postgres enforces `(profile IS NULL AND deadline IS NULL) OR
        // (profile IS NOT NULL AND deadline IS NOT NULL)` on `hand_boxes`.
        let hand_deadline_valid = match self.hand_profile.as_deref() {
            Some(_) => self.hand_deadline.is_some_and(|end| end > self.now),
            None => self.hand_deadline.is_none_or(|end| end > self.now),
        };
        let checkpoint_deadline_valid = self.number("deadline").is_none_or(|end| end > self.now);
        let profile_matches = match requested_profile {
            Some(expected) => self.hand_profile.as_deref() == Some(expected),
            None => true,
        };
        non_final
            && hand_leased
            && owner_matches
            && lease_valid
            && hand_deadline_valid
            && checkpoint_deadline_valid
            && profile_matches
    }

    fn matches_binding(
        &self,
        thread_key: &str,
        principal: &str,
        hand: &str,
        lease_id: &str,
        expected_profile: Option<&str>,
    ) -> bool {
        self.attachable(thread_key, principal, expected_profile)
            && self.hand.as_deref() == Some(hand)
            && self.lease_id.as_deref() == Some(lease_id)
            && self.hand_principal.as_deref() == Some(principal)
            && self.hand_profile.as_deref() == expected_profile
            && self.hand_thread_key.as_deref() == Some(thread_key)
    }

    fn reported_profile(&self) -> Option<&str> {
        if self.hand.is_some() {
            label(self.hand_profile.as_deref())
        } else {
            label(
                self.checkpoint
                    .as_ref()
                    .and_then(|cp| cp.get("profile"))
                    .and_then(Value::as_str),
            )
        }
    }

    fn status_json(
        &self,
        expected_thread_key: &str,
        expected_principal: &str,
        requested_profile: Option<&str>,
    ) -> Value {
        let cp = self.checkpoint.as_ref().unwrap_or(&Value::Null);
        let end = self.finished.unwrap_or(self.now);
        json!({
            "run_id": self.run_id,
            "workflow_name": self.workflow_name,
            "state": self.state,
            "phase": bounded_phase(self.checkpoint.as_ref()),
            "outcome": bounded_outcome(self.outcome.as_deref()),
            "turns": self.number("turns"),
            "max_turns": self.number("max_turns"),
            "model": label(cp["model"].as_str()),
            "profile": self.reported_profile(),
            "elapsed_seconds": (end - self.started).max(0),
            "remaining_seconds": self
                .effective_deadline()
                .filter(|_| !self.terminal())
                .map(|t| (t - self.now).max(0)),
            "last_check_seconds": self.checked.map(|t| (self.now - t).max(0)),
            "next_check_seconds": self
                .next_check()
                .filter(|t| !self.terminal() && *t > self.now)
                .map(|t| t - self.now),
            "hand": label(self.hand.as_deref()),
            "hand_state": self.hand_state,
            "attachable": self.attachable(
                expected_thread_key,
                expected_principal,
                requested_profile,
            ),
        })
    }
}

async fn lookup(
    pool: &PgPool,
    run_id: &str,
    thread_key: &str,
    principal: &str,
    workflow_name: Option<&str>,
) -> Result<Option<WorkerObservation>, ApiError> {
    sqlx::query_as::<_, WorkerObservation>(
        r#"
        SELECT r.run_id::text AS run_id,
               coalesce(t.params->>'workflow_name', '') AS workflow_name,
               t.state,
               t.completed_payload #>> '{output,status}' AS outcome,
               extract(epoch FROM now())::bigint AS now,
               extract(epoch FROM t.enqueue_at)::bigint AS started,
               CASE
                   WHEN t.state IN ('completed', 'cancelled', 'failed')
                   THEN extract(epoch FROM coalesce(
                       t.cancelled_at,
                       latest.completed_at,
                       latest.failed_at,
                       r.completed_at,
                       r.failed_at
                   ))::bigint
               END AS finished,
               CASE
                   WHEN t.state = 'sleeping'
                   THEN extract(epoch FROM coalesce(latest.available_at, r.available_at))::bigint
               END AS wake,
               c.state AS checkpoint,
               extract(epoch FROM c.updated_at)::bigint AS checked,
               h.id AS hand,
               h.state AS hand_state,
               h.thread_key AS hand_thread_key,
               h.principal AS hand_principal,
               h.lease_id,
               h.profile AS hand_profile,
               extract(epoch FROM h.lease_expires_at)::bigint AS hand_lease_expires_at,
               extract(epoch FROM h.deadline)::bigint AS hand_deadline
        FROM absurd.r_centaur_workflows r
        JOIN absurd.t_centaur_workflows t ON t.task_id = r.task_id
        LEFT JOIN absurd.r_centaur_workflows latest
            ON latest.run_id = t.last_attempt_run AND latest.task_id = t.task_id
        LEFT JOIN LATERAL (
            SELECT state, updated_at
            FROM absurd.c_centaur_workflows
            WHERE task_id = t.task_id
              AND checkpoint_name LIKE 'bounded:v1:%'
              AND status = 'committed'
            ORDER BY updated_at DESC
            LIMIT 1
        ) c ON true
        LEFT JOIN LATERAL (
            SELECT id, state, profile, deadline, lease_expires_at, thread_key, principal, lease_id
            FROM hand_boxes
            WHERE thread_key = $2
              AND (principal IS NULL OR principal = $3)
            ORDER BY (state = 'deleting'), created_at DESC
            LIMIT 1
        ) h ON true
        WHERE r.run_id = $1::text::uuid
          AND t.task_name = 'centaur.workflow'
          AND ($4::text IS NULL OR t.params->>'workflow_name' = $4)
        "#,
    )
    .bind(run_id)
    .bind(thread_key)
    .bind(principal)
    .bind(workflow_name)
    .fetch_optional(pool)
    .await
    .map_err(|error| ApiError::Internal(error.to_string()))
}

pub(crate) async fn worker(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthenticatedCaller>,
    Path(run_id): Path<String>,
    query: Result<Query<WorkerQuery>, QueryRejection>,
) -> Result<Json<Value>, ApiError> {
    require_admin(&caller)?;
    let Query(raw) = query.map_err(|_| ApiError::BadRequest("invalid query parameters".into()))?;
    let req = raw.validate(&run_id)?;
    let pool = state.pool()?;
    let row = lookup(
        &pool,
        &req.run_id,
        &req.thread_key,
        &req.principal,
        req.workflow_name.as_deref(),
    )
    .await?
    .ok_or_else(|| ApiError::NotFound("workflow run not found".into()))?;
    Ok(Json(row.status_json(
        &req.thread_key,
        &req.principal,
        req.profile.as_deref(),
    )))
}

pub(crate) async fn output(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthenticatedCaller>,
    Path(run_id): Path<String>,
    query: Result<Query<OutputQuery>, QueryRejection>,
) -> Result<Json<Value>, ApiError> {
    require_admin(&caller)?;
    let Query(raw) = query.map_err(|_| ApiError::BadRequest("invalid query parameters".into()))?;
    let req = raw.validate(&run_id)?;
    let pool = state.pool()?;
    let row = lookup(
        &pool,
        &req.run_id,
        &req.thread_key,
        &req.principal,
        req.workflow_name.as_deref(),
    )
    .await?
    .ok_or_else(|| ApiError::NotFound("workflow run not found".into()))?;
    let expected_profile = req.profile.as_deref();
    let lease_id = row
        .lease_id
        .as_deref()
        .filter(|id| !id.is_empty())
        .ok_or_else(|| ApiError::NotFound("Original worker unavailable".into()))?
        .to_owned();
    if !row.matches_binding(
        &req.thread_key,
        &req.principal,
        &req.hand,
        &lease_id,
        expected_profile,
    ) {
        return Err(ApiError::NotFound("Original worker unavailable".into()));
    }
    let output = crate::hands::read_existing_hand_output(
        &state,
        &req.thread_key,
        &req.principal,
        &req.hand,
        &lease_id,
        expected_profile,
    )
    .await?;
    let still_live = lookup(
        &pool,
        &req.run_id,
        &req.thread_key,
        &req.principal,
        req.workflow_name.as_deref(),
    )
    .await
    .ok()
    .flatten()
    .is_some_and(|current| {
        current.matches_binding(
            &req.thread_key,
            &req.principal,
            &req.hand,
            &lease_id,
            expected_profile,
        )
    });
    if !still_live {
        return Err(ApiError::NotFound("Workflow ended".into()));
    }
    Ok(Json(json!({
        "hand": req.hand,
        "output": output,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ApiAuthConfig, auth::Capability, tests::test_router_with_pool};
    use axum::{
        body::{Body, to_bytes},
        http::{Request, StatusCode, header},
    };
    use centaur_session_sqlx::{PgSessionStore, TextSearchBackend};
    use tower::ServiceExt;

    const SAMPLE_RUN_ID: &str = "00000000-0000-0000-0000-000000000042";

    fn sample_observation() -> WorkerObservation {
        WorkerObservation {
            run_id: SAMPLE_RUN_ID.to_owned(),
            workflow_name: "slipway_build".to_owned(),
            state: "running".to_owned(),
            outcome: None,
            now: 1_700_000_120,
            started: 1_700_000_000,
            finished: None,
            wake: None,
            checkpoint: Some(json!({
                "phase": "WAIT",
                "turns": 3,
                "max_turns": 12,
                "model": "claude-sonnet-4-5",
                "profile": "slipway-build",
                "deadline": 1_700_003_600,
                "next_check": 1_700_000_165,
                "secret_prompt": "do-not-leak"
            })),
            checked: Some(1_700_000_105),
            hand: Some("hnd_abc123".to_owned()),
            hand_state: Some("leased".to_owned()),
            hand_thread_key: Some("slipway:run:42".to_owned()),
            hand_principal: Some("prn_slipway".to_owned()),
            lease_id: Some("hls_lease1".to_owned()),
            hand_profile: Some("slipway-build".to_owned()),
            hand_lease_expires_at: Some(1_700_003_600),
            hand_deadline: Some(1_700_007_200),
        }
    }

    #[test]
    fn require_admin_rejects_every_non_admin_caller_class_even_with_workflows_read() {
        let admin = AuthenticatedCaller::new(
            CallerClass::Admin,
            "api-rs-admin",
            [Capability::WorkflowsRead],
            None,
            None,
        );
        assert!(require_admin(&admin).is_ok());

        for class in [
            CallerClass::Console,
            CallerClass::Ingress,
            CallerClass::Principal,
            CallerClass::ApiClient,
        ] {
            let caller = AuthenticatedCaller::new(
                class,
                "non-admin",
                [Capability::WorkflowsRead],
                None,
                None,
            );
            assert!(
                matches!(require_admin(&caller), Err(ApiError::Forbidden(_))),
                "{class:?} must be forbidden"
            );
        }
    }

    #[test]
    fn validates_worker_and_output_query_parameters() {
        let valid = WorkerQuery {
            thread_key: "slipway:run:1".into(),
            principal: "prn_slipway".into(),
            workflow_name: Some("slipway_build".into()),
            profile: Some("".into()),
        }
        .validate(SAMPLE_RUN_ID)
        .unwrap();
        assert_eq!(valid.run_id, SAMPLE_RUN_ID);
        assert_eq!(valid.profile, None);
        assert_eq!(valid.workflow_name.as_deref(), Some("slipway_build"));

        assert!(matches!(
            WorkerQuery {
                thread_key: "slipway:run:1".into(),
                principal: "prn_slipway".into(),
                workflow_name: None,
                profile: None,
            }
            .validate("not-a-uuid"),
            Err(ApiError::BadRequest(_))
        ));
        assert!(matches!(
            WorkerQuery {
                thread_key: "".into(),
                principal: "prn_slipway".into(),
                workflow_name: None,
                profile: None,
            }
            .validate(SAMPLE_RUN_ID),
            Err(ApiError::BadRequest(_))
        ));
        assert!(matches!(
            WorkerQuery {
                thread_key: "bad\nline".into(),
                principal: "prn_slipway".into(),
                workflow_name: None,
                profile: None,
            }
            .validate(SAMPLE_RUN_ID),
            Err(ApiError::BadRequest(_))
        ));
        assert!(matches!(
            WorkerQuery {
                thread_key: "x".repeat(257),
                principal: "prn_slipway".into(),
                workflow_name: None,
                profile: None,
            }
            .validate(SAMPLE_RUN_ID),
            Err(ApiError::BadRequest(_))
        ));
        assert!(matches!(
            WorkerQuery {
                thread_key: "slipway:run:1".into(),
                principal: "   ".into(),
                workflow_name: None,
                profile: None,
            }
            .validate(SAMPLE_RUN_ID),
            Err(ApiError::BadRequest(_))
        ));

        let output_ok = OutputQuery {
            hand: "hnd_abc.1-2".into(),
            thread_key: "slipway:run:1".into(),
            principal: "prn_slipway".into(),
            workflow_name: Some("".into()),
            profile: Some("slipway-build".into()),
        }
        .validate(SAMPLE_RUN_ID)
        .unwrap();
        assert_eq!(output_ok.hand, "hnd_abc.1-2");
        assert_eq!(output_ok.workflow_name, None);
        assert_eq!(output_ok.profile.as_deref(), Some("slipway-build"));

        for bad_hand in ["", "../escape", "hnd/1", "hnd space", &"h".repeat(129)] {
            assert!(
                matches!(
                    OutputQuery {
                        hand: bad_hand.into(),
                        thread_key: "slipway:run:1".into(),
                        principal: "prn_slipway".into(),
                        workflow_name: None,
                        profile: None,
                    }
                    .validate(SAMPLE_RUN_ID),
                    Err(ApiError::BadRequest(_))
                ),
                "hand {bad_hand:?} should be rejected"
            );
        }
    }

    #[test]
    fn parses_bounded_checkpoint_safely_and_projects_exact_contract() {
        let row = sample_observation();
        let body = row.status_json("slipway:run:42", "prn_slipway", Some("slipway-build"));
        assert_eq!(body["run_id"], SAMPLE_RUN_ID);
        assert_eq!(body["workflow_name"], "slipway_build");
        assert_eq!(body["state"], "running");
        assert_eq!(body["phase"], "WAIT");
        assert!(body["outcome"].is_null());
        assert_eq!(body["turns"], 3);
        assert_eq!(body["max_turns"], 12);
        assert_eq!(body["model"], "claude-sonnet-4-5");
        assert_eq!(body["profile"], "slipway-build");
        assert_eq!(body["elapsed_seconds"], 120);
        assert_eq!(body["remaining_seconds"], 3480);
        assert_eq!(body["last_check_seconds"], 15);
        assert_eq!(body["next_check_seconds"], 45);
        assert_eq!(body["hand"], "hnd_abc123");
        assert_eq!(body["hand_state"], "leased");
        assert_eq!(body["attachable"], true);
        assert!(!body.to_string().contains("do-not-leak"));

        // Unknown phase/outcome/unsafe labels and negative numbers are filtered out.
        let mut untrusted = sample_observation();
        untrusted.outcome = Some("unexpected_status".into());
        untrusted.checkpoint = Some(json!({
            "phase": "INJECTED",
            "turns": -1,
            "max_turns": -5,
            "model": "bad model\nwith spaces",
        }));
        let filtered = untrusted.status_json("slipway:run:42", "prn_slipway", None);
        assert!(filtered["phase"].is_null());
        assert!(filtered["outcome"].is_null());
        assert!(filtered["turns"].is_null());
        assert!(filtered["max_turns"].is_null());
        assert!(filtered["model"].is_null());
    }

    #[test]
    fn attachable_enforces_state_ownership_expiry_and_profile_for_both_hand_kinds() {
        let base = sample_observation();
        assert!(base.attachable("slipway:run:42", "prn_slipway", Some("slipway-build")));
        assert!(base.attachable("slipway:run:42", "prn_slipway", None));
        assert!(!base.attachable("slipway:run:42", "prn_slipway", Some("other-profile")));
        assert!(!base.attachable("slipway:run:42", "prn_other", Some("slipway-build")));
        assert!(!base.attachable("slipway:other", "prn_slipway", Some("slipway-build")));

        // Standard warm-pool Hand: profile = None, deadline = None, lease_expires_at > now.
        let mut standard = sample_observation();
        standard.checkpoint = None;
        standard.checked = None;
        standard.hand_profile = None;
        standard.hand_deadline = None;
        assert!(standard.attachable("slipway:run:42", "prn_slipway", None));
        assert!(!standard.attachable("slipway:run:42", "prn_slipway", Some("slipway-build")));
        let standard_json = standard.status_json("slipway:run:42", "prn_slipway", None);
        assert!(standard_json["profile"].is_null());
        assert_eq!(standard_json["attachable"], true);
        assert_eq!(standard_json["remaining_seconds"], 3480);

        // Profiled Hand missing deadline or past deadline is never attachable.
        let mut no_deadline = sample_observation();
        no_deadline.hand_deadline = None;
        assert!(!no_deadline.attachable("slipway:run:42", "prn_slipway", Some("slipway-build")));

        let mut past_deadline = sample_observation();
        past_deadline.hand_deadline = Some(past_deadline.now);
        assert!(!past_deadline.attachable("slipway:run:42", "prn_slipway", Some("slipway-build")));

        // Expired lease is never attachable.
        let mut expired_lease = sample_observation();
        expired_lease.hand_lease_expires_at = Some(expired_lease.now);
        assert!(!expired_lease.attachable("slipway:run:42", "prn_slipway", Some("slipway-build")));

        // Non-leased hand states and terminal run states are never attachable.
        for bad_hand_state in ["creating", "warming", "ready", "binding", "deleting"] {
            let mut row = sample_observation();
            row.hand_state = Some(bad_hand_state.into());
            assert!(!row.attachable("slipway:run:42", "prn_slipway", Some("slipway-build")));
        }
        for terminal in ["completed", "failed", "cancelled"] {
            let mut row = sample_observation();
            row.state = terminal.into();
            row.finished = Some(row.started + 90);
            assert!(!row.attachable("slipway:run:42", "prn_slipway", Some("slipway-build")));
            let body = row.status_json("slipway:run:42", "prn_slipway", Some("slipway-build"));
            assert_eq!(body["elapsed_seconds"], 90);
            assert!(body["remaining_seconds"].is_null());
            assert!(body["next_check_seconds"].is_null());
            assert_eq!(body["attachable"], false);
        }
    }

    #[tokio::test]
    async fn postgres_lookup_tracks_standard_and_profiled_hands_and_cancellation() {
        let Ok(url) = std::env::var("SESSION_RUNTIME_TEST_DATABASE_URL") else {
            eprintln!("skipping: SESSION_RUNTIME_TEST_DATABASE_URL not set");
            return;
        };
        let pool = PgPool::connect(&url).await.unwrap();
        PgSessionStore::new(pool.clone())
            .run_migrations(TextSearchBackend::Postgres)
            .await
            .unwrap();

        let suffix = Uuid::new_v4().simple().to_string();
        let workflow_name = format!("slipway_worker_test_{}", &suffix[..8]);
        let thread_key = format!("slipway:test:{suffix}");
        let principal = "prn_slipway_test";

        let (task_id, run_id): (String, String) = sqlx::query_as(
            "SELECT task_id::text, run_id::text
             FROM absurd.spawn_task('centaur_workflows', 'centaur.workflow', $1, $2)",
        )
        .bind(json!({
            "workflow_name": workflow_name,
            "input": { "secret": "never-expose" },
        }))
        .bind(json!({ "idempotency_key": format!("workflow_worker_test:{suffix}") }))
        .fetch_one(&pool)
        .await
        .unwrap();

        // Wrong workflow_name yields None (404).
        assert!(
            lookup(&pool, &run_id, &thread_key, principal, Some("wrong_wf"))
                .await
                .unwrap()
                .is_none()
        );

        // Before any Hand exists, checkpoint metadata is visible and attachable is false.
        let initial = lookup(&pool, &run_id, &thread_key, principal, Some(&workflow_name))
            .await
            .unwrap()
            .expect("spawned workflow run");
        let deadline = initial.now + 3600;
        sqlx::query(
            "INSERT INTO absurd.c_centaur_workflows (task_id, checkpoint_name, state, updated_at)
             VALUES ($1::text::uuid, 'bounded:v1:build:2:WAIT', $2, now() - interval '20 seconds')",
        )
        .bind(&task_id)
        .bind(json!({
            "phase": "WAIT",
            "turns": 2,
            "max_turns": 8,
            "model": "claude-sonnet-4-5",
            "profile": "slipway-build",
            "deadline": deadline,
            "next_check": initial.now + 60,
            "private": "never-expose",
        }))
        .execute(&pool)
        .await
        .unwrap();

        let pre_hand = lookup(&pool, &run_id, &thread_key, principal, None)
            .await
            .unwrap()
            .unwrap()
            .status_json(&thread_key, principal, None);
        assert_eq!(pre_hand["run_id"], run_id);
        assert_eq!(pre_hand["workflow_name"], workflow_name);
        assert_eq!(pre_hand["phase"], "WAIT");
        assert_eq!(pre_hand["turns"], 2);
        assert_eq!(pre_hand["max_turns"], 8);
        assert_eq!(pre_hand["model"], "claude-sonnet-4-5");
        assert_eq!(pre_hand["profile"], "slipway-build");
        assert!(pre_hand["hand"].is_null());
        assert_eq!(pre_hand["attachable"], false);
        assert!(!pre_hand.to_string().contains("never-expose"));

        // Standard warm-pool Hand (profile IS NULL, deadline IS NULL per DB constraint).
        let std_hand = format!("hnd_std_{}", &suffix[..8]);
        let std_lease = format!("hls_std_{}", &suffix[..8]);
        sqlx::query(
            "INSERT INTO hand_boxes (id, state, thread_key, principal, lease_id, lease_expires_at)
             VALUES ($1, 'leased', $2, $3, $4, now() + interval '15 minutes')",
        )
        .bind(&std_hand)
        .bind(&thread_key)
        .bind(principal)
        .bind(&std_lease)
        .execute(&pool)
        .await
        .unwrap();

        let obs_std = lookup(&pool, &run_id, &thread_key, principal, Some(&workflow_name))
            .await
            .unwrap()
            .unwrap();
        assert!(obs_std.matches_binding(&thread_key, principal, &std_hand, &std_lease, None));
        assert!(!obs_std.matches_binding(
            &thread_key,
            principal,
            &std_hand,
            &std_lease,
            Some("slipway-build"),
        ));
        let std_json = obs_std.status_json(&thread_key, principal, None);
        assert_eq!(std_json["hand"], std_hand);
        assert_eq!(std_json["hand_state"], "leased");
        assert!(std_json["profile"].is_null());
        assert_eq!(std_json["attachable"], true);
        assert!(std_json["remaining_seconds"].as_i64().unwrap() > 0);

        // Another principal must not see or attach to this Hand.
        let wrong_principal = lookup(&pool, &run_id, &thread_key, "prn_other", None)
            .await
            .unwrap()
            .unwrap()
            .status_json(&thread_key, "prn_other", None);
        assert!(wrong_principal["hand"].is_null());
        assert_eq!(wrong_principal["attachable"], false);

        // Upgrade row to a named-profile Hand (profile + deadline both non-null).
        sqlx::query(
            "UPDATE hand_boxes
             SET profile = 'slipway-build', deadline = now() + interval '1 hour'
             WHERE id = $1",
        )
        .bind(&std_hand)
        .execute(&pool)
        .await
        .unwrap();

        let obs_profiled = lookup(&pool, &run_id, &thread_key, principal, Some(&workflow_name))
            .await
            .unwrap()
            .unwrap();
        assert!(obs_profiled.matches_binding(
            &thread_key,
            principal,
            &std_hand,
            &std_lease,
            Some("slipway-build"),
        ));
        assert!(
            !obs_profiled.matches_binding(&thread_key, principal, &std_hand, &std_lease, None,)
        );
        let profiled_json = obs_profiled.status_json(&thread_key, principal, None);
        assert_eq!(profiled_json["profile"], "slipway-build");
        assert_eq!(profiled_json["attachable"], true);
        let mismatch_json = obs_profiled.status_json(&thread_key, principal, Some("other-profile"));
        assert_eq!(mismatch_json["attachable"], false);

        let auth = ApiAuthConfig::testing("test-secret").with_test_admin("test-admin-key");
        let app = test_router_with_pool(pool.clone(), auth);

        let get_json = |uri: String| {
            let app = app.clone();
            async move {
                let response = app
                    .oneshot(
                        Request::builder()
                            .uri(&uri)
                            .header(header::AUTHORIZATION, "Bearer test-admin-key")
                            .body(Body::empty())
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                let status = response.status();
                let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
                let body: Value = serde_json::from_slice(&bytes).unwrap();
                (status, body)
            }
        };
        let encoded_thread = urlencoding::encode(&thread_key);

        // Live profiled Hand via HTTP /worker returns 200 with attachable: true.
        let (status, live_body) = get_json(format!(
            "/api/workflows/runs/{run_id}/worker?thread_key={encoded_thread}&principal={principal}&workflow_name={workflow_name}&profile=slipway-build"
        ))
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(live_body["run_id"], run_id);
        assert_eq!(live_body["workflow_name"], workflow_name);
        assert_eq!(live_body["hand"], std_hand);
        assert_eq!(live_body["hand_state"], "leased");
        assert_eq!(live_body["profile"], "slipway-build");
        assert_eq!(live_body["attachable"], true);

        // Live /output rejects wrong profile (omitted or mismatched) and wrong hand with 404.
        for bad_output_uri in [
            format!(
                "/api/workflows/runs/{run_id}/output?hand={std_hand}&thread_key={encoded_thread}&principal={principal}"
            ),
            format!(
                "/api/workflows/runs/{run_id}/output?hand={std_hand}&thread_key={encoded_thread}&principal={principal}&profile=other"
            ),
            format!(
                "/api/workflows/runs/{run_id}/output?hand=hnd_wrong&thread_key={encoded_thread}&principal={principal}&profile=slipway-build"
            ),
        ] {
            let (status, _) = get_json(bad_output_uri).await;
            assert_eq!(status, StatusCode::NOT_FOUND);
        }

        // Cancelling the workflow immediately makes it non-attachable.
        sqlx::query("SELECT absurd.cancel_task('centaur_workflows', $1::text::uuid)")
            .bind(&task_id)
            .execute(&pool)
            .await
            .unwrap();

        let cancelled = lookup(&pool, &run_id, &thread_key, principal, Some(&workflow_name))
            .await
            .unwrap()
            .unwrap();
        assert!(!cancelled.matches_binding(
            &thread_key,
            principal,
            &std_hand,
            &std_lease,
            Some("slipway-build"),
        ));
        let cancelled_json = cancelled.status_json(&thread_key, principal, Some("slipway-build"));
        assert_eq!(cancelled_json["state"], "cancelled");
        assert_eq!(cancelled_json["attachable"], false);
        assert!(cancelled_json["remaining_seconds"].is_null());

        let (status, body) = get_json(format!(
            "/api/workflows/runs/{run_id}/worker?thread_key={encoded_thread}&principal={principal}&workflow_name={workflow_name}"
        ))
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["run_id"], run_id);
        assert_eq!(body["workflow_name"], workflow_name);
        assert_eq!(body["state"], "cancelled");
        assert_eq!(body["attachable"], false);

        // Workflow mismatch returns 404 on /worker.
        let (status, _) = get_json(format!(
            "/api/workflows/runs/{run_id}/worker?thread_key={encoded_thread}&principal={principal}&workflow_name=wrong"
        ))
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);

        // Unknown run_id returns 404 on /worker and /output.
        let missing = Uuid::new_v4();
        let (status, _) = get_json(format!(
            "/api/workflows/runs/{missing}/worker?thread_key={encoded_thread}&principal={principal}"
        ))
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);

        // Cancelled workflow returns 404 on /output.
        let (status, _) = get_json(format!(
            "/api/workflows/runs/{run_id}/output?hand={std_hand}&thread_key={encoded_thread}&principal={principal}&profile=slipway-build"
        ))
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);

        sqlx::query("DELETE FROM hand_boxes WHERE id = $1")
            .bind(&std_hand)
            .execute(&pool)
            .await
            .unwrap();
    }
}
