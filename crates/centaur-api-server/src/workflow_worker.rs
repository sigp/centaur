//! Admin-only workflow worker status, bounded `/job-tail` output reader, and
//! watch-mode PTY bridge.
//!
//! Lets trusted application backends inspect an active workflow run's worker
//! status, read recent 32 KiB job output, and attach a watch-mode interactive
//! PTY without inferring state from a chat channel and without ever
//! provisioning a Hand, renewing a lease, consuming `job_wait` output, minting
//! turn credentials, or invoking a model.

use axum::{
    Extension, Json,
    extract::{
        Path, Query, State,
        rejection::QueryRejection,
        ws::{WebSocketUpgrade, rejection::WebSocketUpgradeRejection},
    },
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    ApiError, AppState,
    auth::{AuthenticatedCaller, CallerClass},
    workflow_hand::{
        HandBinding, HandSnapshot, WorkflowPtyOptions, WorkflowWatch,
        bounded_checkpoint_lateral_sql, bounded_number, bounded_outcome, bounded_phase,
        effective_deadline, elapsed_seconds, hand_box_columns_sql, hand_box_order_sql,
        is_terminal_state, label, last_check_seconds, next_check, next_check_seconds,
        remaining_seconds,
    },
};

const MAX_QUERY_TEXT_CHARS: usize = 256;
const MAX_HAND_ID_LEN: usize = 128;
const MAX_PROFILE_LEN: usize = 128;
const MAX_CWD_CHARS: usize = 512;
const MIN_PTY_COLS: u16 = 10;
const MAX_PTY_COLS: u16 = 500;
const MIN_PTY_ROWS: u16 = 4;
const MAX_PTY_ROWS: u16 = 200;
const DEFAULT_PTY_CWD: &str = "/work";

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

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PtyQuery {
    hand: String,
    thread_key: String,
    principal: String,
    #[serde(default)]
    workflow_name: Option<String>,
    #[serde(default)]
    profile: Option<String>,
    #[serde(default)]
    requester: Option<String>,
    #[serde(default)]
    cols: Option<u16>,
    #[serde(default)]
    rows: Option<u16>,
    #[serde(default)]
    cwd: Option<String>,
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

#[derive(Debug, Clone, PartialEq, Eq)]
struct ValidatedPtyQuery {
    run_id: String,
    hand: String,
    thread_key: String,
    principal: String,
    workflow_name: Option<String>,
    profile: Option<String>,
    requester: Option<String>,
    cols: Option<u16>,
    rows: Option<u16>,
    cwd: Option<String>,
}

impl ValidatedPtyQuery {
    fn effective_cwd(&self) -> String {
        self.cwd
            .clone()
            .unwrap_or_else(|| DEFAULT_PTY_CWD.to_owned())
    }

    fn to_pty_options(&self) -> WorkflowPtyOptions {
        WorkflowPtyOptions {
            cols: self.cols,
            rows: self.rows,
            cwd: Some(self.effective_cwd()),
            requester: self.requester.clone(),
        }
    }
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

fn validate_optional_cwd(value: Option<String>) -> Result<Option<String>, ApiError> {
    match value {
        None => Ok(None),
        Some(raw) if raw.is_empty() => Ok(None),
        Some(raw) => {
            if raw.trim().is_empty()
                || raw.chars().count() > MAX_CWD_CHARS
                || raw.chars().any(|ch| ch.is_control() || ch == '\0')
            {
                return Err(ApiError::BadRequest("invalid cwd".into()));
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

impl PtyQuery {
    fn validate(self, run_id: &str) -> Result<ValidatedPtyQuery, ApiError> {
        Ok(ValidatedPtyQuery {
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
            requester: validate_optional_text(self.requester, MAX_QUERY_TEXT_CHARS, "requester")?,
            cols: self.cols.map(|c| c.clamp(MIN_PTY_COLS, MAX_PTY_COLS)),
            rows: self.rows.map(|r| r.clamp(MIN_PTY_ROWS, MAX_PTY_ROWS)),
            cwd: validate_optional_cwd(self.cwd)?,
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
        is_terminal_state(&self.state)
    }

    fn number(&self, key: &str) -> Option<i64> {
        bounded_number(self.checkpoint.as_ref(), key)
    }

    fn effective_deadline(&self) -> Option<i64> {
        effective_deadline(
            self.checkpoint.as_ref(),
            self.hand_deadline,
            self.hand_lease_expires_at,
        )
    }

    fn next_check(&self) -> Option<i64> {
        next_check(self.wake, self.checkpoint.as_ref())
    }

    fn hand_snapshot(&self) -> HandSnapshot<'_> {
        HandSnapshot {
            workflow_state: &self.state,
            now: self.now,
            checkpoint_deadline: self.number("deadline"),
            hand: self.hand.as_deref(),
            hand_state: self.hand_state.as_deref(),
            thread_key: self.hand_thread_key.as_deref(),
            principal: self.hand_principal.as_deref(),
            lease_id: self.lease_id.as_deref(),
            profile: self.hand_profile.as_deref(),
            lease_expires_at: self.hand_lease_expires_at,
            deadline: self.hand_deadline,
        }
    }

    fn attachable(
        &self,
        expected_thread_key: &str,
        expected_principal: &str,
        requested_profile: Option<&str>,
    ) -> bool {
        self.hand_snapshot().is_attachable_for_owner(
            expected_thread_key,
            expected_principal,
            requested_profile,
            false,
        )
    }

    fn matches_hand_binding(&self, binding: &HandBinding) -> bool {
        self.hand_snapshot().matches_binding(binding, false)
    }

    #[cfg(test)]
    fn matches_binding(
        &self,
        thread_key: &str,
        principal: &str,
        hand: &str,
        lease_id: &str,
        expected_profile: Option<&str>,
    ) -> bool {
        let binding = HandBinding {
            hand: hand.to_owned(),
            lease_id: lease_id.to_owned(),
            thread_key: thread_key.to_owned(),
            principal: principal.to_owned(),
            profile: expected_profile.map(ToOwned::to_owned),
            requester: None,
        };
        self.matches_hand_binding(&binding)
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
        let terminal = self.terminal();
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
            "elapsed_seconds": elapsed_seconds(self.started, self.finished, self.now),
            "remaining_seconds": remaining_seconds(terminal, self.effective_deadline(), self.now),
            "last_check_seconds": last_check_seconds(self.checked, self.now),
            "next_check_seconds": next_check_seconds(terminal, self.next_check(), self.now),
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
    sqlx::query_as::<_, WorkerObservation>(concat!(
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
        "#,
        bounded_checkpoint_lateral_sql!(),
        r#"
        LEFT JOIN LATERAL (
            SELECT "#,
        hand_box_columns_sql!(),
        r#"
            FROM hand_boxes
            WHERE thread_key = $2
              AND (principal IS NULL OR principal = $3)
            "#,
        hand_box_order_sql!(),
        r#"
        ) h ON true
        WHERE r.run_id = $1::text::uuid
          AND t.task_name = 'centaur.workflow'
          AND ($4::text IS NULL OR t.params->>'workflow_name' = $4)
        "#
    ))
    .bind(run_id)
    .bind(thread_key)
    .bind(principal)
    .bind(workflow_name)
    .fetch_optional(pool)
    .await
    .map_err(|error| ApiError::Internal(error.to_string()))
}

pub(crate) struct LiveWorkerBinding {
    pool: PgPool,
    run_id: String,
    workflow_name: Option<String>,
    binding: HandBinding,
}

impl LiveWorkerBinding {
    pub(crate) fn binding(&self) -> &HandBinding {
        &self.binding
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn resolve(
        pool: PgPool,
        run_id: String,
        workflow_name: Option<String>,
        hand: String,
        thread_key: String,
        principal: String,
        profile: Option<String>,
        requester: Option<String>,
    ) -> Result<Self, ApiError> {
        let row = lookup(
            &pool,
            &run_id,
            &thread_key,
            &principal,
            workflow_name.as_deref(),
        )
        .await?
        .ok_or_else(|| ApiError::NotFound("workflow run not found".into()))?;
        let lease_id = row
            .lease_id
            .as_deref()
            .filter(|id| !id.is_empty())
            .ok_or_else(|| ApiError::NotFound("Original worker unavailable".into()))?
            .to_owned();
        let binding = HandBinding {
            hand,
            lease_id,
            thread_key,
            principal,
            profile,
            requester,
        };
        if row.run_id != run_id || !row.matches_hand_binding(&binding) {
            return Err(ApiError::NotFound("Original worker unavailable".into()));
        }
        Ok(Self {
            pool,
            run_id,
            workflow_name,
            binding,
        })
    }

    pub(crate) async fn current(&self) -> bool {
        lookup(
            &self.pool,
            &self.run_id,
            &self.binding.thread_key,
            &self.binding.principal,
            self.workflow_name.as_deref(),
        )
        .await
        .ok()
        .flatten()
        .is_some_and(|row| row.run_id == self.run_id && row.matches_hand_binding(&self.binding))
    }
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
    let live = LiveWorkerBinding::resolve(
        state.pool()?,
        req.run_id,
        req.workflow_name,
        req.hand,
        req.thread_key,
        req.principal,
        req.profile,
        None,
    )
    .await?;
    let hand = live.binding().hand.clone();
    let output = crate::hands::read_workflow_output(&state, &WorkflowWatch::Worker(live)).await?;
    Ok(Json(json!({
        "hand": hand,
        "output": output,
    })))
}

pub(crate) async fn pty(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthenticatedCaller>,
    Path(run_id): Path<String>,
    query: Result<Query<PtyQuery>, QueryRejection>,
    ws: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Result<Response, ApiError> {
    require_admin(&caller)?;
    let Query(raw) = query.map_err(|_| ApiError::BadRequest("invalid query parameters".into()))?;
    let req = raw.validate(&run_id)?;
    let pool = state.pool()?;
    let ws = match ws {
        Ok(ws) => ws,
        Err(rejection) => return Ok(rejection.into_response()),
    };
    let options = req.to_pty_options();
    let live = LiveWorkerBinding::resolve(
        pool,
        req.run_id,
        req.workflow_name,
        req.hand,
        req.thread_key,
        req.principal,
        req.profile,
        req.requester,
    )
    .await?;
    crate::hands::watch_workflow(state, WorkflowWatch::Worker(live), options, ws).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ApiAuthConfig, auth::Capability, tests::test_router_with_pool};
    use axum::{
        body::{Body, to_bytes},
        http::{Request, StatusCode, header},
    };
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
        crate::tests::ensure_test_migrations(&pool).await;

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

    #[test]
    fn require_admin_rejects_every_non_admin_caller_class_even_with_workflows_write() {
        let admin = AuthenticatedCaller::new(
            CallerClass::Admin,
            "api-rs-admin",
            [Capability::WorkflowsWrite],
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
                [Capability::WorkflowsWrite],
                None,
                None,
            );
            assert!(
                matches!(require_admin(&caller), Err(ApiError::Forbidden(_))),
                "{class:?} must be forbidden even with WorkflowsWrite"
            );
        }
    }

    #[test]
    fn validates_pty_query_parameters_and_rejects_unknown_fields() {
        let minimal: PtyQuery =
            serde_urlencoded::from_str("hand=hnd_1&thread_key=app%3Arun%3A1&principal=prn_worker")
                .unwrap();
        let validated = minimal.validate(SAMPLE_RUN_ID).unwrap();
        assert_eq!(validated.run_id, SAMPLE_RUN_ID);
        assert_eq!(validated.hand, "hnd_1");
        assert_eq!(validated.thread_key, "app:run:1");
        assert_eq!(validated.principal, "prn_worker");
        assert_eq!(validated.workflow_name, None);
        assert_eq!(validated.profile, None);
        assert_eq!(validated.requester, None);
        assert_eq!(validated.cols, None);
        assert_eq!(validated.rows, None);
        assert_eq!(validated.cwd, None);
        assert_eq!(validated.effective_cwd(), "/work");
        assert_eq!(validated.to_pty_options().cwd.as_deref(), Some("/work"));

        // Empty optional fields normalize to None; cols/rows clamp to bounds.
        let clamped = PtyQuery {
            hand: "hnd_abc.1-2".into(),
            thread_key: "app:run:2".into(),
            principal: "prn_worker".into(),
            workflow_name: Some("".into()),
            profile: Some("".into()),
            requester: Some("".into()),
            cols: Some(2),
            rows: Some(999),
            cwd: Some("".into()),
        }
        .validate(SAMPLE_RUN_ID)
        .unwrap();
        assert_eq!(clamped.workflow_name, None);
        assert_eq!(clamped.profile, None);
        assert_eq!(clamped.requester, None);
        assert_eq!(clamped.cols, Some(10));
        assert_eq!(clamped.rows, Some(200));
        assert_eq!(clamped.cwd, None);
        assert_eq!(clamped.effective_cwd(), "/work");

        let full = PtyQuery {
            hand: "hnd_abc".into(),
            thread_key: "app:run:3".into(),
            principal: "prn_worker".into(),
            workflow_name: Some("demo_build".into()),
            profile: Some("worker-build".into()),
            requester: Some("operator@example.org".into()),
            cols: Some(999),
            rows: Some(1),
            cwd: Some("/work/repo".into()),
        }
        .validate(SAMPLE_RUN_ID)
        .unwrap();
        assert_eq!(full.cols, Some(500));
        assert_eq!(full.rows, Some(4));
        assert_eq!(full.cwd.as_deref(), Some("/work/repo"));
        assert_eq!(full.effective_cwd(), "/work/repo");
        assert_eq!(full.requester.as_deref(), Some("operator@example.org"));

        // Exactly 512 chars cwd is allowed; 513 chars is rejected.
        let max_cwd = format!("/{}", "a".repeat(511));
        assert!(
            PtyQuery {
                hand: "hnd_abc".into(),
                thread_key: "app:run:3".into(),
                principal: "prn_worker".into(),
                workflow_name: None,
                profile: None,
                requester: None,
                cols: None,
                rows: None,
                cwd: Some(max_cwd),
            }
            .validate(SAMPLE_RUN_ID)
            .is_ok()
        );

        // Unknown fields rejected by deny_unknown_fields.
        assert!(
            serde_urlencoded::from_str::<PtyQuery>(
                "hand=hnd_1&thread_key=app%3Arun%3A1&principal=prn_worker&extra=1"
            )
            .is_err()
        );

        // Invalid run_id rejected.
        assert!(matches!(
            PtyQuery {
                hand: "hnd_1".into(),
                thread_key: "app:run:1".into(),
                principal: "prn_worker".into(),
                workflow_name: None,
                profile: None,
                requester: None,
                cols: None,
                rows: None,
                cwd: None,
            }
            .validate("not-a-uuid"),
            Err(ApiError::BadRequest(_))
        ));

        // Invalid hand, cwd, requester, and profile rejected.
        for bad_cwd in [
            "   ".to_owned(),
            "/work\n/evil".to_owned(),
            "/work\0/evil".to_owned(),
            "/work\x1b[2J".to_owned(),
            format!("/{}", "a".repeat(512)),
        ] {
            assert!(
                matches!(
                    PtyQuery {
                        hand: "hnd_1".into(),
                        thread_key: "app:run:1".into(),
                        principal: "prn_worker".into(),
                        workflow_name: None,
                        profile: None,
                        requester: None,
                        cols: None,
                        rows: None,
                        cwd: Some(bad_cwd.clone()),
                    }
                    .validate(SAMPLE_RUN_ID),
                    Err(ApiError::BadRequest(_))
                ),
                "cwd {bad_cwd:?} should be rejected"
            );
        }

        for bad_requester in ["   ".to_owned(), "bad\nuser".to_owned(), "u".repeat(257)] {
            assert!(matches!(
                PtyQuery {
                    hand: "hnd_1".into(),
                    thread_key: "app:run:1".into(),
                    principal: "prn_worker".into(),
                    workflow_name: None,
                    profile: None,
                    requester: Some(bad_requester),
                    cols: None,
                    rows: None,
                    cwd: None,
                }
                .validate(SAMPLE_RUN_ID),
                Err(ApiError::BadRequest(_))
            ));
        }

        for bad_hand in ["", "../escape", "hnd/1", "hnd space", &"h".repeat(129)] {
            assert!(matches!(
                PtyQuery {
                    hand: bad_hand.into(),
                    thread_key: "app:run:1".into(),
                    principal: "prn_worker".into(),
                    workflow_name: None,
                    profile: None,
                    requester: None,
                    cols: None,
                    rows: None,
                    cwd: None,
                }
                .validate(SAMPLE_RUN_ID),
                Err(ApiError::BadRequest(_))
            ));
        }
    }

    #[tokio::test]
    async fn postgres_live_worker_binding_ws_enforces_watch_invariants_and_revocation() {
        use axum::{Router, extract::ws::Message as AxumWsMessage, routing::get};
        use futures_util::{SinkExt, StreamExt};
        use std::sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        };
        use std::time::Duration;
        use tokio_tungstenite::tungstenite::Message as ClientWsMessage;

        let Ok(url) = std::env::var("SESSION_RUNTIME_TEST_DATABASE_URL") else {
            eprintln!("skipping: SESSION_RUNTIME_TEST_DATABASE_URL not set");
            return;
        };
        let pool = PgPool::connect(&url).await.unwrap();
        crate::tests::ensure_test_migrations(&pool).await;

        let suffix = Uuid::new_v4().simple().to_string();
        let workflow_name = format!("worker_pty_test_{}", &suffix[..8]);
        let thread_key = format!("app:pty:{suffix}");
        let principal = "prn_worker_pty_test";
        let hand_id = format!("hnd_pty_{}", &suffix[..8]);
        let lease_id = format!("hls_pty_{}", &suffix[..8]);

        let (task_id, run_id): (String, String) = sqlx::query_as(
            "SELECT task_id::text, run_id::text
             FROM absurd.spawn_task('centaur_workflows', 'centaur.workflow', $1, $2)",
        )
        .bind(json!({ "workflow_name": workflow_name, "input": {} }))
        .bind(json!({ "idempotency_key": format!("worker_pty_test:{suffix}") }))
        .fetch_one(&pool)
        .await
        .unwrap();

        sqlx::query(
            "INSERT INTO hand_boxes (id, state, thread_key, principal, lease_id, lease_expires_at)
             VALUES ($1, 'leased', $2, $3, $4, now() + interval '15 minutes')",
        )
        .bind(&hand_id)
        .bind(&thread_key)
        .bind(principal)
        .bind(&lease_id)
        .execute(&pool)
        .await
        .unwrap();

        let initial_expiry: i64 = sqlx::query_scalar(
            "SELECT extract(epoch FROM lease_expires_at)::bigint FROM hand_boxes WHERE id = $1",
        )
        .bind(&hand_id)
        .fetch_one(&pool)
        .await
        .unwrap();

        // Wrong profile or hand is rejected.
        assert!(
            LiveWorkerBinding::resolve(
                pool.clone(),
                run_id.clone(),
                Some(workflow_name.clone()),
                hand_id.clone(),
                thread_key.clone(),
                principal.to_owned(),
                Some("unexpected-profile".into()),
                None,
            )
            .await
            .is_err()
        );
        assert!(
            LiveWorkerBinding::resolve(
                pool.clone(),
                run_id.clone(),
                Some(workflow_name.clone()),
                "hnd_wrong".into(),
                thread_key.clone(),
                principal.to_owned(),
                None,
                None,
            )
            .await
            .is_err()
        );

        let saw_turn_header = Arc::new(AtomicBool::new(false));
        let received_text = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let upstream_closed = Arc::new(tokio::sync::Notify::new());

        let mock_hand = Router::new().route(
            "/pty",
            get({
                let saw_turn_header = Arc::clone(&saw_turn_header);
                let received_text = Arc::clone(&received_text);
                let upstream_closed = Arc::clone(&upstream_closed);
                move |headers: axum::http::HeaderMap, ws: WebSocketUpgrade| {
                    let saw_turn_header = Arc::clone(&saw_turn_header);
                    let received_text = Arc::clone(&received_text);
                    let upstream_closed = Arc::clone(&upstream_closed);
                    async move {
                        if headers.contains_key("x-centaur-turn-token") {
                            saw_turn_header.store(true, Ordering::SeqCst);
                        }
                        ws.on_upgrade(move |mut socket| async move {
                            while let Some(Ok(msg)) = socket.recv().await {
                                match msg {
                                    AxumWsMessage::Binary(data) => {
                                        if socket.send(AxumWsMessage::Binary(data)).await.is_err() {
                                            break;
                                        }
                                    }
                                    AxumWsMessage::Text(text) => {
                                        received_text.lock().unwrap().push(text.to_string());
                                    }
                                    AxumWsMessage::Close(_) => break,
                                    _ => {}
                                }
                            }
                            upstream_closed.notify_one();
                        })
                    }
                }
            }),
        );
        let hand_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let hand_url = format!("http://{}", hand_listener.local_addr().unwrap());
        let hand_server = tokio::spawn(async move {
            axum::serve(hand_listener, mock_hand).await.unwrap();
        });

        let proxy_app = Router::new().route(
            "/pty",
            get({
                let pool = pool.clone();
                let hand_url = hand_url.clone();
                let run_id = run_id.clone();
                let workflow_name = workflow_name.clone();
                let hand_id = hand_id.clone();
                let thread_key = thread_key.clone();
                move |ws: WebSocketUpgrade| {
                    let pool = pool.clone();
                    let hand_url = hand_url.clone();
                    let run_id = run_id.clone();
                    let workflow_name = workflow_name.clone();
                    let hand_id = hand_id.clone();
                    let thread_key = thread_key.clone();
                    async move {
                        let live = LiveWorkerBinding::resolve(
                            pool,
                            run_id,
                            Some(workflow_name),
                            hand_id.clone(),
                            thread_key,
                            principal.to_owned(),
                            None,
                            Some("operator-1".into()),
                        )
                        .await?;
                        let lease = centaur_hands::HandLease {
                            lease_id: live.binding().lease_id.clone(),
                            hand_id,
                            principal: principal.to_owned(),
                            url: hand_url,
                            token: "hand-secret".to_owned(),
                            expires_at: time::OffsetDateTime::now_utc()
                                + time::Duration::minutes(15),
                        };
                        let options = WorkflowPtyOptions {
                            cols: Some(100),
                            rows: Some(30),
                            cwd: Some("/work".into()),
                            requester: Some("operator-1".into()),
                        };
                        crate::hands::test_watch_workflow_proxy(
                            lease,
                            WorkflowWatch::Worker(live),
                            options,
                            ws,
                            Duration::from_millis(50),
                        )
                        .await
                    }
                }
            }),
        );
        let proxy_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy_ws_url = format!("ws://{}/pty", proxy_listener.local_addr().unwrap());
        let proxy_server = tokio::spawn(async move {
            axum::serve(proxy_listener, proxy_app).await.unwrap();
        });

        // Session 1: verify relay, auth stripping, no lease touch, and disconnect on lease replacement.
        let (mut client_ws, _) = tokio_tungstenite::connect_async(&proxy_ws_url)
            .await
            .unwrap();
        client_ws
            .send(ClientWsMessage::Binary(b"ping-1".to_vec().into()))
            .await
            .unwrap();
        let echoed = tokio::time::timeout(Duration::from_secs(2), client_ws.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(echoed, ClientWsMessage::Binary(b"ping-1".to_vec().into()));

        client_ws
            .send(ClientWsMessage::Text(
                r#"{"type":"auth","turn_token":"forged"}"#.into(),
            ))
            .await
            .unwrap();
        client_ws
            .send(ClientWsMessage::Text(
                r#"{"type":"resize","cols":110,"rows":40}"#.into(),
            ))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(160)).await;

        // Replace lease_id on the Hand -> live watch must disconnect both sides immediately.
        let replacement_lease = format!("hls_replaced_{}", &suffix[..8]);
        sqlx::query("UPDATE hand_boxes SET lease_id = $2 WHERE id = $1")
            .bind(&hand_id)
            .bind(&replacement_lease)
            .execute(&pool)
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(2), async {
            while let Some(msg) = client_ws.next().await {
                if matches!(msg, Ok(ClientWsMessage::Close(_)) | Err(_)) {
                    break;
                }
            }
        })
        .await
        .expect("client must disconnect when Hand lease changes");
        tokio::time::timeout(Duration::from_secs(2), upstream_closed.notified())
            .await
            .expect("upstream must disconnect when Hand lease changes");

        // Session 2: reconnect against replacement lease, then cancel the workflow.
        let (mut client_ws2, _) = tokio_tungstenite::connect_async(&proxy_ws_url)
            .await
            .unwrap();
        client_ws2
            .send(ClientWsMessage::Binary(b"ping-2".to_vec().into()))
            .await
            .unwrap();
        let echoed2 = tokio::time::timeout(Duration::from_secs(2), client_ws2.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(echoed2, ClientWsMessage::Binary(b"ping-2".to_vec().into()));

        sqlx::query("SELECT absurd.cancel_task('centaur_workflows', $1::text::uuid)")
            .bind(&task_id)
            .execute(&pool)
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(2), async {
            while let Some(msg) = client_ws2.next().await {
                if matches!(msg, Ok(ClientWsMessage::Close(_)) | Err(_)) {
                    break;
                }
            }
        })
        .await
        .expect("client must disconnect when workflow is cancelled");
        tokio::time::timeout(Duration::from_secs(2), upstream_closed.notified())
            .await
            .expect("upstream must disconnect when workflow is cancelled");

        // Verify lease expiry was NEVER touched, no turn-token header/frame was ever sent,
        // and forged client auth frame was stripped.
        let final_expiry: i64 = sqlx::query_scalar(
            "SELECT extract(epoch FROM lease_expires_at)::bigint FROM hand_boxes WHERE id = $1",
        )
        .bind(&hand_id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(
            final_expiry, initial_expiry,
            "watch PTY must never touch or extend hand lease_expires_at"
        );
        assert!(!saw_turn_header.load(Ordering::SeqCst));
        assert_eq!(
            received_text.lock().unwrap().as_slice(),
            &[r#"{"type":"resize","cols":110,"rows":40}"#.to_owned()]
        );

        proxy_server.abort();
        hand_server.abort();
        sqlx::query("DELETE FROM hand_boxes WHERE id = $1")
            .bind(&hand_id)
            .execute(&pool)
            .await
            .unwrap();
    }
}
