//! Turn-token-authenticated lease API for nanocode brain hands.

use std::{
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use axum::{
    Json,
    extract::{Path, State},
    http::{HeaderMap, header},
};
use centaur_codemode_protocol::token::{
    HANDS_AUDIENCE, ToolPolicy, TurnClaims, TurnGrant, TurnTokenSigner, TurnTokenVerifier,
    UPSTREAM_AUDIENCE, bearer,
};
use centaur_hands::{HandLease, HandPool, LeaseExpiry, LeaseRequest};
use centaur_session_core::ThreadKey;
use centaur_session_runtime::HandReleaser;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{ApiError, AppState};

const ALLOWED_EXEC_TOOLS: &[&str] = &[
    "exec_command",
    "write_stdin",
    "job_start",
    "job_wait",
    "job_kill",
];

/// The hand pool plus the verifier for the hands tokens that authorize leases.
/// api-rs derives the verifier from its own signing key and binds it to the
/// `centaur-hands` audience, so a Code Mode turn token cannot lease a hand.
#[derive(Clone)]
pub struct HandsRuntime {
    pool: Arc<HandPool>,
    verifier: TurnTokenVerifier,
    signer: TurnTokenSigner,
    http: reqwest::Client,
}

impl HandsRuntime {
    /// Build from api-rs's turn-token signer. The lease routes accept only
    /// tokens with the hands audience, never the Code Mode turn token.
    #[must_use]
    pub fn new(pool: Arc<HandPool>, signer: &TurnTokenSigner) -> Self {
        let http = reqwest::Client::builder()
            .no_proxy()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(330))
            .build()
            .unwrap_or_default();
        Self {
            pool,
            verifier: signer.verifier_for(HANDS_AUDIENCE),
            signer: signer.clone(),
            http,
        }
    }

    pub fn spawn_background(&self) {
        self.pool.clone().spawn_background();
    }

    pub async fn release_thread(
        &self,
        thread_key: &str,
    ) -> Result<Option<String>, centaur_hands::HandsError> {
        self.pool.release_thread(thread_key).await
    }

    fn claims(&self, headers: &HeaderMap) -> Result<TurnClaims, ApiError> {
        let value = headers
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .ok_or_else(|| ApiError::Unauthorized("a turn token is required".to_owned()))?;
        let token = bearer(value)
            .ok_or_else(|| ApiError::Unauthorized("a bearer turn token is required".to_owned()))?;
        self.verifier
            .verify(token)
            .map_err(|_| ApiError::Unauthorized("invalid turn token".to_owned()))
    }
}

/// Check out the token's thread's hand. Identity comes only from the token;
/// the request has no body.
pub(crate) async fn create_hand_lease(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<HandLease>, ApiError> {
    let hands = hands(&state)?;
    let claims = hands.claims(&headers)?;
    let lease = hands
        .pool
        .lease(LeaseRequest {
            thread_key: &claims.thread_key,
            principal: claims.principal(),
        })
        .await?;
    Ok(Json(lease))
}

/// Count a lease as used: push its expiry out. An expired or unknown lease is
/// 404 and stays gone.
pub(crate) async fn touch_hand_lease(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(lease_id): Path<String>,
) -> Result<Json<LeaseExpiry>, ApiError> {
    let hands = hands(&state)?;
    let claims = hands.claims(&headers)?;
    let expiry = hands
        .pool
        .touch(&lease_id, &claims.thread_key, claims.principal())
        .await?;
    Ok(Json(expiry))
}

#[async_trait::async_trait]
impl HandReleaser for HandsRuntime {
    async fn release_thread(&self, thread_key: &str) -> Result<Option<String>, String> {
        self.pool
            .release_thread(thread_key)
            .await
            .map_err(|error| error.to_string())
    }
}

/// Immediately retire and delete the thread's live hand lease, if any.
/// Protected by `GuardedRoutes` (`Capability::SessionsSandboxRelease`).
pub(crate) async fn release_hand_lease(
    State(state): State<AppState>,
    Path(raw_thread_key): Path<String>,
) -> Result<Json<Value>, ApiError> {
    if !state.hands_enabled() {
        return Err(ApiError::NotFound("hands are not enabled".to_owned()));
    }
    let thread_key = ThreadKey::try_from(raw_thread_key)?;
    let hands = hands(&state)?;
    let hand_id = hands.release_thread(thread_key.as_str()).await?;
    Ok(Json(json!({
        "ok": true,
        "released": hand_id.is_some(),
        "hand_id": hand_id,
    })))
}

#[derive(Debug, Deserialize)]
pub(crate) struct HandExecRequest {
    /// Console principal to bind the hand lease and upstream turn token to.
    pub principal: String,
    /// Optional human requester identity stamped into the upstream turn token.
    #[serde(default)]
    pub requester: Option<String>,
    /// Hand tool name (defaults to `exec_command`).
    #[serde(default = "default_exec_tool")]
    pub tool: String,
    /// Tool arguments passed directly to `POST /tools/{tool}` on the hand.
    #[serde(default = "default_exec_args")]
    pub args: Value,
}

fn default_exec_tool() -> String {
    "exec_command".to_owned()
}

fn default_exec_args() -> Value {
    json!({})
}

/// Lease (or reuse) the thread's hand and execute one literal hand tool call
/// directly without invoking an LLM turn. Protected by `GuardedRoutes`
/// (`Capability::SessionsWrite`).
pub(crate) async fn exec_hand_tool(
    State(state): State<AppState>,
    Path(raw_thread_key): Path<String>,
    Json(body): Json<HandExecRequest>,
) -> Result<Json<Value>, ApiError> {
    if !state.hands_enabled() {
        return Err(ApiError::NotFound("hands are not enabled".to_owned()));
    }
    let thread_key = ThreadKey::try_from(raw_thread_key)?;
    let principal = body.principal.trim();
    if principal.is_empty() {
        return Err(ApiError::BadRequest("principal is required".to_owned()));
    }
    let tool = body.tool.trim();
    if !ALLOWED_EXEC_TOOLS.contains(&tool) {
        return Err(ApiError::BadRequest(format!(
            "unsupported hand tool {tool:?}; allowed: {}",
            ALLOWED_EXEC_TOOLS.join(", ")
        )));
    }
    let hands = hands(&state)?;
    let lease = hands
        .pool
        .lease(LeaseRequest {
            thread_key: thread_key.as_str(),
            principal,
        })
        .await?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let grant = TurnGrant {
        principal: principal.to_owned(),
        requester: body
            .requester
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(ToOwned::to_owned),
        thread_key: thread_key.as_str().to_owned(),
        execution_id: format!("hand-exec-{}", Uuid::new_v4().simple()),
        tools: ToolPolicy::default(),
    };
    let (upstream_token, _) = hands
        .signer
        .sign_for(&grant, now, UPSTREAM_AUDIENCE)
        .map_err(|error| ApiError::Internal(format!("signing upstream turn token: {error}")))?;
    let url = format!("{}/tools/{tool}", lease.url.trim_end_matches('/'));
    let response = hands
        .http
        .post(&url)
        .header(header::AUTHORIZATION, format!("Bearer {}", lease.token))
        .header("x-centaur-turn-token", upstream_token)
        .header("x-centaur-thread", thread_key.as_str())
        .json(&body.args)
        .send()
        .await
        .map_err(|error| ApiError::ServiceUnavailable(format!("hand request failed: {error}")))?;
    let status = response.status();
    let payload: Value = response
        .json()
        .await
        .map_err(|error| ApiError::Internal(format!("unreadable hand response: {error}")))?;
    if !status.is_success() {
        return Err(ApiError::Internal(format!(
            "hand returned HTTP {}: {payload}",
            status.as_u16()
        )));
    }
    Ok(Json(json!({
        "ok": true,
        "lease_id": lease.lease_id,
        "hand_id": lease.hand_id,
        "thread_key": thread_key.as_str(),
        "tool": tool,
        "result": payload,
    })))
}

/// The routes exist only when hands are enabled, so a missing runtime means
/// api-rs is still starting: a retryable 503, never a 404 that a caller could
/// read as "this lease is gone".
fn hands(state: &AppState) -> Result<HandsRuntime, ApiError> {
    state
        .hands()
        .ok_or_else(|| ApiError::ServiceUnavailable("api-rs is still starting".to_owned()))
}
