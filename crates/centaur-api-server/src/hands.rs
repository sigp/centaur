//! Turn-token-authenticated lease API for nanocode brain hands.

use std::{
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use axum::{
    Extension, Json,
    extract::{
        Path, Query, State,
        ws::{Message as AxumWsMessage, WebSocket as AxumWebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, header},
    response::Response,
};
use centaur_codemode_protocol::token::{
    HAND_EXEC_TTL_SECS, HAND_UPSTREAM_AUDIENCE, HANDS_AUDIENCE, ToolPolicy, TurnClaims, TurnGrant,
    TurnTokenSigner, TurnTokenVerifier, bearer,
};
use centaur_hands::{HandLease, HandPool, LeaseExpiry, LeaseRequest};
use centaur_session_core::ThreadKey;
use centaur_session_runtime::{HandReleaser, SessionRuntimeError};
use centaur_session_sqlx::SessionStoreError;
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::{
    Message as UpstreamWsMessage,
    client::IntoClientRequest,
    http::{HeaderName as WsHeaderName, HeaderValue as WsHeaderValue},
};
use uuid::Uuid;

use crate::{
    ApiError, AppState,
    api_clients::{ApiClientContext, select_principal},
    auth::{AuthenticatedCaller, CallerClass},
};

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
    pub(crate) pool: Arc<HandPool>,
    profiles: centaur_hands::Profiles,
    verifier: TurnTokenVerifier,
    signer: TurnTokenSigner,
    http: reqwest::Client,
    tail_http: reqwest::Client,
}

const MAX_JOB_TAIL_BODY_BYTES: u64 = 220_000;
const MAX_JOB_TAIL_OUTPUT_BYTES: usize = 32_768;

fn build_tail_http() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(4))
        .timeout(Duration::from_secs(4))
        .build()
        .unwrap_or_default()
}

impl HandsRuntime {
    pub(crate) fn profile_daily_limit(&self, name: &str) -> Option<i32> {
        self.profiles
            .get(name)
            .map(|profile| profile.max_starts_per_day)
    }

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
        let tail_http = build_tail_http();
        Self {
            pool,
            profiles: Default::default(),
            verifier: signer.verifier_for(HANDS_AUDIENCE),
            signer: signer.clone(),
            http,
            tail_http,
        }
    }

    #[must_use]
    pub fn with_profiles(mut self, profiles: centaur_hands::Profiles) -> Self {
        self.profiles = profiles;
        self
    }

    async fn authorize_profile(
        &self,
        state: &AppState,
        name: &str,
        principal: &str,
    ) -> Result<&centaur_hands::HandProfile, ApiError> {
        self.check_profile(state.console_db()?, name, principal)
            .await
    }

    pub(crate) async fn check_profile(
        &self,
        db: sqlx::PgPool,
        name: &str,
        principal: &str,
    ) -> Result<&centaur_hands::HandProfile, ApiError> {
        use centaur_console_db::areas::principals::{find_principal_by_oid, principal_roles};
        let denied = || ApiError::Forbidden("hand profile unavailable to this principal".into());
        let spec = self.profiles.get(name).ok_or_else(denied)?;
        let view = find_principal_by_oid(&db, principal)
            .await
            .map_err(|_| denied())?;
        let roles = principal_roles(&db, view.row.id)
            .await
            .map_err(|_| denied())?;
        if !roles
            .iter()
            .any(|r| r.foreign_id.as_deref() == Some(spec.role.as_str()))
        {
            return Err(denied());
        }
        Ok(spec)
    }

    async fn checkout(
        &self,
        state: &AppState,
        req: LeaseRequest<'_>,
        requested: Option<String>,
    ) -> Result<HandLease, ApiError> {
        let name = match requested {
            Some(name) => Some(name),
            None => self.pool.thread_profile(req.thread_key).await?,
        };
        if let Some(name) = name {
            let profile = self.authorize_profile(state, &name, req.principal).await?;
            Ok(self.pool.lease_profile(req, &name, profile).await?)
        } else {
            Ok(self.pool.lease(req).await?)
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

    pub(crate) fn claims(&self, headers: &HeaderMap) -> Result<TurnClaims, ApiError> {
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

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Checkout {
    profile: Option<String>,
}

/// Only the machine profile comes from the caller. Identity is signed.
pub(crate) async fn create_hand_lease(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: axum::body::Body,
) -> Result<Json<HandLease>, ApiError> {
    let hands = hands(&state)?;
    let claims = hands.claims(&headers)?;
    let body = axum::body::to_bytes(body, 4096)
        .await
        .map_err(|_| ApiError::BadRequest("invalid hand checkout".into()))?;
    let checkout = if body.is_empty() {
        Checkout::default()
    } else {
        serde_json::from_slice::<Checkout>(&body)
            .map_err(|_| ApiError::BadRequest("expected an optional hand profile name".into()))?
    };
    let lease = hands
        .checkout(
            &state,
            LeaseRequest {
                thread_key: &claims.thread_key,
                principal: claims.principal(),
            },
            checkout.profile,
        )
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
    if let Some(name) = hands.pool.thread_profile(&claims.thread_key).await? {
        hands
            .authorize_profile(&state, &name, claims.principal())
            .await?;
    }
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
    tracing::info!(
        component = "api_server",
        event = "hand_lease_released",
        thread_key = %thread_key,
        released = hand_id.is_some(),
        hand_id = hand_id.as_deref().unwrap_or(""),
        "released hand lease"
    );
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

const PTY_PING_INTERVAL: Duration = Duration::from_secs(25);
const PTY_LEASE_REFRESH_INTERVAL: Duration = Duration::from_secs(300);

#[derive(Debug, Deserialize)]
pub(crate) struct HandPtyQuery {
    #[serde(default)]
    principal: String,
    #[serde(default)]
    requester: Option<String>,
    #[serde(default)]
    cols: Option<u16>,
    #[serde(default)]
    rows: Option<u16>,
    #[serde(default)]
    cwd: Option<String>,
}

async fn resolve_hand_principal(
    state: &AppState,
    api_client: Option<Extension<ApiClientContext>>,
    thread_key: &ThreadKey,
    raw_requested_principal: &str,
) -> Result<String, ApiError> {
    let requested_principal = raw_requested_principal.trim();
    let existing_principal = if let Ok(runtime) = state.runtime() {
        match runtime.session(thread_key).await {
            Ok(session) => session
                .iron_control_principal
                .map(|p| p.trim().to_owned())
                .filter(|p| !p.is_empty()),
            Err(SessionRuntimeError::Store(SessionStoreError::NotFound { .. })) => None,
            Err(error) => return Err(error.into()),
        }
    } else {
        None
    };
    let principal = match (existing_principal.as_deref(), requested_principal) {
        (Some(bound), req) if !req.is_empty() && req != bound => {
            return Err(ApiError::Forbidden(
                "principal does not match the thread's bound session principal".to_owned(),
            ));
        }
        (Some(bound), _) => bound.to_owned(),
        (None, req) if !req.is_empty() => req.to_owned(),
        (None, _) => return Err(ApiError::BadRequest("principal is required".to_owned())),
    };
    if let Some(Extension(client)) = api_client {
        let attached = client.principals(&state.console_db()?).await?;
        select_principal(
            &attached,
            (!requested_principal.is_empty()).then_some(requested_principal),
            existing_principal.as_deref(),
        )
    } else {
        Ok(principal)
    }
}

fn sign_hand_turn_token(
    hands: &HandsRuntime,
    thread_key: &ThreadKey,
    principal: &str,
    requester: Option<&str>,
    prefix: &str,
) -> Result<String, ApiError> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let grant = TurnGrant {
        principal: principal.to_owned(),
        fallback_principal: None,
        requester: requester.map(ToOwned::to_owned),
        thread_key: thread_key.as_str().to_owned(),
        execution_id: format!("{prefix}-{}", Uuid::new_v4().simple()),
        tools: ToolPolicy::default(),
        as_of: None,
    };
    let (token, _) = hands
        .signer
        .sign_for_with_ttl(&grant, now, HAND_UPSTREAM_AUDIENCE, HAND_EXEC_TTL_SECS)
        .map_err(|error| ApiError::Internal(format!("signing hand turn token: {error}")))?;
    Ok(token)
}

fn hand_pty_ws_url(base_url: &str, query: &HandPtyQuery) -> Result<String, ApiError> {
    let trimmed = base_url.trim_end_matches('/');
    let ws_base = if let Some(rest) = trimmed.strip_prefix("http://") {
        format!("ws://{rest}")
    } else if let Some(rest) = trimmed.strip_prefix("https://") {
        format!("wss://{rest}")
    } else {
        return Err(ApiError::Internal(format!(
            "unsupported hand url scheme: {trimmed}"
        )));
    };
    let mut url = url::Url::parse(&format!("{ws_base}/pty"))
        .map_err(|error| ApiError::Internal(format!("invalid hand pty url: {error}")))?;
    {
        let mut pairs = url.query_pairs_mut();
        if let Some(cols) = query.cols {
            pairs.append_pair("cols", &cols.to_string());
        }
        if let Some(rows) = query.rows {
            pairs.append_pair("rows", &rows.to_string());
        }
        if let Some(cwd) = query
            .cwd
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            pairs.append_pair("cwd", cwd);
        }
    }
    Ok(url.into())
}

fn is_internal_auth_frame(text: &str) -> bool {
    serde_json::from_str::<Value>(text)
        .ok()
        .and_then(|v| v.get("type").and_then(Value::as_str).map(|t| t == "auth"))
        .unwrap_or(false)
}

/// Lease (or reuse) the thread's hand and execute one literal hand tool call
/// directly without invoking an LLM turn. Protected by `GuardedRoutes`
/// (`Capability::SessionsSandboxRelease`).
pub(crate) async fn exec_hand_tool(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthenticatedCaller>,
    api_client: Option<Extension<ApiClientContext>>,
    Path(raw_thread_key): Path<String>,
    Json(body): Json<HandExecRequest>,
) -> Result<Json<Value>, ApiError> {
    if !state.hands_enabled() {
        return Err(ApiError::NotFound("hands are not enabled".to_owned()));
    }
    if !matches!(caller.class(), CallerClass::Admin | CallerClass::ApiClient) {
        return Err(ApiError::Forbidden(
            "caller is not authorized to execute hand tools".to_owned(),
        ));
    }
    let started = Instant::now();
    let thread_key = ThreadKey::try_from(raw_thread_key)?;
    let principal =
        resolve_hand_principal(&state, api_client, &thread_key, &body.principal).await?;
    let tool = body.tool.trim();
    if !ALLOWED_EXEC_TOOLS.contains(&tool) {
        return Err(ApiError::BadRequest(format!(
            "unsupported hand tool {tool:?}; allowed: {}",
            ALLOWED_EXEC_TOOLS.join(", ")
        )));
    }
    let hands = hands(&state)?;
    let lease = hands
        .checkout(
            &state,
            LeaseRequest {
                thread_key: thread_key.as_str(),
                principal: &principal,
            },
            None,
        )
        .await?;
    let requester = body
        .requester
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(ToOwned::to_owned);
    let hand_token = sign_hand_turn_token(
        &hands,
        &thread_key,
        &principal,
        requester.as_deref(),
        "hand-exec",
    )?;
    let url = format!("{}/tools/{tool}", lease.url.trim_end_matches('/'));
    let response = hands
        .http
        .post(&url)
        .header(header::AUTHORIZATION, format!("Bearer {}", lease.token))
        .header("x-centaur-turn-token", hand_token)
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
    tracing::info!(
        component = "api_server",
        event = "hand_tool_executed",
        thread_key = %thread_key,
        principal = %principal,
        requester = requester.as_deref().unwrap_or(""),
        tool = %tool,
        hand_id = %lease.hand_id,
        lease_id = %lease.lease_id,
        status = status.as_u16(),
        duration_ms = started.elapsed().as_millis() as u64,
        "executed direct hand tool call"
    );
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

/// Lease (or reuse) the thread's hand and bridge an interactive WebSocket PTY
/// session directly to `centaur-hand`'s `/pty` endpoint while renewing the
/// lease and refreshing the materialized turn token. Protected by `GuardedRoutes`
/// (`Capability::SessionsSandboxRelease`).
pub(crate) async fn pty_hand_session(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthenticatedCaller>,
    api_client: Option<Extension<ApiClientContext>>,
    Path(raw_thread_key): Path<String>,
    Query(query): Query<HandPtyQuery>,
    ws: WebSocketUpgrade,
) -> Result<Response, ApiError> {
    if !state.hands_enabled() {
        return Err(ApiError::NotFound("hands are not enabled".to_owned()));
    }
    if !matches!(caller.class(), CallerClass::Admin | CallerClass::ApiClient) {
        return Err(ApiError::Forbidden(
            "caller is not authorized to open hand PTY sessions".to_owned(),
        ));
    }
    let thread_key = ThreadKey::try_from(raw_thread_key)?;
    let principal =
        resolve_hand_principal(&state, api_client, &thread_key, &query.principal).await?;
    let hands = hands(&state)?;
    let lease = hands
        .checkout(
            &state,
            LeaseRequest {
                thread_key: thread_key.as_str(),
                principal: &principal,
            },
            None,
        )
        .await?;
    let requester = query
        .requester
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(ToOwned::to_owned);
    let hand_token = sign_hand_turn_token(
        &hands,
        &thread_key,
        &principal,
        requester.as_deref(),
        "hand-pty",
    )?;
    let ws_url = hand_pty_ws_url(&lease.url, &query)?;
    let mut upstream_req = ws_url
        .into_client_request()
        .map_err(|error| ApiError::Internal(format!("building hand pty request: {error}")))?;
    let auth_header = WsHeaderValue::from_str(&format!("Bearer {}", lease.token))
        .map_err(|error| ApiError::Internal(format!("invalid hand bearer token: {error}")))?;
    let turn_header = WsHeaderValue::from_str(&hand_token)
        .map_err(|error| ApiError::Internal(format!("invalid hand turn token: {error}")))?;
    let thread_header = WsHeaderValue::from_str(thread_key.as_str())
        .map_err(|error| ApiError::Internal(format!("invalid thread header: {error}")))?;
    upstream_req
        .headers_mut()
        .insert(WsHeaderName::from_static("authorization"), auth_header);
    upstream_req.headers_mut().insert(
        WsHeaderName::from_static("x-centaur-turn-token"),
        turn_header,
    );
    upstream_req
        .headers_mut()
        .insert(WsHeaderName::from_static("x-centaur-thread"), thread_header);

    let (upstream_ws, _) = tokio::time::timeout(
        Duration::from_secs(15),
        tokio_tungstenite::connect_async(upstream_req),
    )
    .await
    .map_err(|_| ApiError::ServiceUnavailable("timed out connecting to hand PTY".to_owned()))?
    .map_err(|error| {
        ApiError::ServiceUnavailable(format!("hand PTY connection failed: {error}"))
    })?;

    Ok(ws.on_upgrade(move |client_ws| async move {
        proxy_hand_pty(
            client_ws,
            upstream_ws,
            PtyContext {
                hands,
                lease,
                thread_key,
                principal,
                requester,
                workflow: None,
            },
        )
        .await;
    }))
}

struct PtyContext {
    hands: HandsRuntime,
    lease: HandLease,
    thread_key: ThreadKey,
    principal: String,
    requester: Option<String>,
    workflow: Option<crate::mattermost_workflow::LiveRun>,
}

async fn current_lease(
    state: &AppState,
    run: &crate::mattermost_workflow::LiveRun,
) -> Result<(HandsRuntime, HandLease), ApiError> {
    let hands = hands(state)?;
    hands
        .authorize_profile(state, &run.profile, &run.principal)
        .await?;
    let lease = hands
        .pool
        .existing(
            LeaseRequest {
                thread_key: &run.thread,
                principal: &run.principal,
            },
            &run.hand,
            Some(&run.profile),
        )
        .await?;
    if lease.lease_id != run.lease {
        return Err(ApiError::NotFound("Workflow lease changed".into()));
    }
    Ok((hands, lease))
}

async fn fetch_job_tail(hands: &HandsRuntime, lease: &HandLease) -> Result<String, ApiError> {
    fetch_job_tail_with_client(&hands.tail_http, lease).await
}

async fn fetch_job_tail_with_client(
    client: &reqwest::Client,
    lease: &HandLease,
) -> Result<String, ApiError> {
    let response = client
        .get(format!("{}/job-tail", lease.url.trim_end_matches('/')))
        .bearer_auth(&lease.token)
        .send()
        .await
        .map_err(|_| ApiError::ServiceUnavailable("Worker unavailable".into()))?;
    if !response.status().is_success()
        || response
            .content_length()
            .is_none_or(|size| size > MAX_JOB_TAIL_BODY_BYTES)
    {
        return Err(ApiError::NotFound("Output unavailable".into()));
    }
    let bytes = response
        .bytes()
        .await
        .map_err(|_| ApiError::ServiceUnavailable("Output unavailable".into()))?;
    if bytes.len() as u64 > MAX_JOB_TAIL_BODY_BYTES {
        return Err(ApiError::NotFound("Output unavailable".into()));
    }
    let body: Value = serde_json::from_slice(&bytes)
        .map_err(|_| ApiError::ServiceUnavailable("Output unavailable".into()))?;
    let output = body["output"]
        .as_str()
        .filter(|s| s.len() <= MAX_JOB_TAIL_OUTPUT_BYTES)
        .ok_or_else(|| ApiError::ServiceUnavailable("Output unavailable".into()))?;
    Ok(output.to_owned())
}

/// Read the bounded `/job-tail` ring buffer of a pinned, already-leased Hand
/// without provisioning a Hand, renewing its lease, consuming `job_wait`
/// output, or calling a model.
pub(crate) async fn read_existing_hand_output(
    state: &AppState,
    thread_key: &str,
    principal: &str,
    hand_id: &str,
    lease_id: &str,
    profile: Option<&str>,
) -> Result<String, ApiError> {
    let hands = hands(state)?;
    if let Some(profile_name) = profile {
        hands
            .authorize_profile(state, profile_name, principal)
            .await?;
    }
    let lease = hands
        .pool
        .existing(
            LeaseRequest {
                thread_key,
                principal,
            },
            hand_id,
            profile,
        )
        .await?;
    if lease.lease_id != lease_id {
        return Err(ApiError::NotFound("Workflow lease changed".into()));
    }
    fetch_job_tail(&hands, &lease).await
}

pub(crate) async fn workflow_output(
    state: AppState,
    run: crate::mattermost_workflow::LiveRun,
) -> Result<Json<Value>, ApiError> {
    let output = read_existing_hand_output(
        &state,
        &run.thread,
        &run.principal,
        &run.hand,
        &run.lease,
        Some(&run.profile),
    )
    .await?;
    if !run.current().await {
        return Err(ApiError::NotFound("Workflow ended".into()));
    }
    Ok(Json(json!({"output": output})))
}

/// Unlike a Slipway session this shell cannot issue a fresh turn credential
/// or keep its worker alive. The workflow owns the workspace lifetime.
pub(crate) async fn watch_workflow(
    state: AppState,
    run: crate::mattermost_workflow::LiveRun,
    ws: WebSocketUpgrade,
) -> Result<Response, ApiError> {
    let (hands, lease) = current_lease(&state, &run).await?;
    let query = HandPtyQuery {
        principal: run.principal.clone(),
        requester: None,
        cols: None,
        rows: None,
        cwd: None,
    };
    let url = hand_pty_ws_url(&lease.url, &query)?;
    let mut req = url
        .into_client_request()
        .map_err(|_| ApiError::Internal("invalid hand request".into()))?;
    let bearer = WsHeaderValue::from_str(&format!("Bearer {}", lease.token))
        .map_err(|_| ApiError::Internal("invalid hand authorization".into()))?;
    req.headers_mut()
        .insert(WsHeaderName::from_static("authorization"), bearer);
    let (upstream, _) = tokio::time::timeout(
        Duration::from_secs(10),
        tokio_tungstenite::connect_async(req),
    )
    .await
    .map_err(|_| ApiError::ServiceUnavailable("Worker did not respond".into()))?
    .map_err(|_| ApiError::ServiceUnavailable("Worker unavailable".into()))?;
    if !run.current().await {
        return Err(ApiError::NotFound("Workflow ended".into()));
    }
    let ctx = PtyContext {
        hands,
        lease,
        thread_key: ThreadKey::try_from(run.thread.clone())?,
        principal: run.principal.clone(),
        requester: run.requester().map(str::to_owned),
        workflow: Some(run),
    };
    Ok(ws
        .max_message_size(65536)
        .on_upgrade(move |client| proxy_hand_pty(client, upstream, ctx)))
}

async fn proxy_hand_pty<S>(
    client_ws: AxumWebSocket,
    upstream_ws: tokio_tungstenite::WebSocketStream<S>,
    ctx: PtyContext,
) where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let PtyContext {
        hands,
        lease,
        thread_key,
        principal,
        requester,
        workflow,
    } = ctx;
    let started = Instant::now();
    tracing::info!(
        component = "api_server",
        event = "hand_pty_opened",
        thread_key = %thread_key,
        principal = %principal,
        requester = requester.as_deref().unwrap_or(""),
        hand_id = %lease.hand_id,
        lease_id = %lease.lease_id,
        "opened direct hand PTY proxy session"
    );

    let (mut client_tx, mut client_rx) = client_ws.split();
    let (mut upstream_tx, mut upstream_rx) = upstream_ws.split();

    let mut ping_tick = tokio::time::interval(PTY_PING_INTERVAL);
    ping_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    ping_tick.tick().await;

    let mut refresh_tick = tokio::time::interval(if workflow.is_some() {
        Duration::from_secs(5)
    } else {
        PTY_LEASE_REFRESH_INTERVAL
    });
    refresh_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    refresh_tick.tick().await;

    loop {
        tokio::select! {
            incoming = client_rx.next() => {
                match incoming {
                    Some(Ok(AxumWsMessage::Binary(data))) => {
                        if upstream_tx.send(UpstreamWsMessage::Binary(data)).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(AxumWsMessage::Text(text))) => {
                        if is_internal_auth_frame(&text) {
                            continue;
                        }
                        if upstream_tx.send(UpstreamWsMessage::Text(text.as_str().into())).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(AxumWsMessage::Ping(payload))) => {
                        if client_tx.send(AxumWsMessage::Pong(payload)).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(AxumWsMessage::Pong(_))) => {}
                    Some(Ok(AxumWsMessage::Close(_))) | Some(Err(_)) | None => {
                        let _ = upstream_tx.send(UpstreamWsMessage::Close(None)).await;
                        break;
                    }
                }
            }
            outgoing = upstream_rx.next() => {
                match outgoing {
                    Some(Ok(UpstreamWsMessage::Binary(data))) => {
                        if client_tx.send(AxumWsMessage::Binary(data)).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(UpstreamWsMessage::Text(text))) => {
                        if client_tx.send(AxumWsMessage::Text(text.as_str().into())).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(UpstreamWsMessage::Ping(payload))) => {
                        if upstream_tx.send(UpstreamWsMessage::Pong(payload)).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(UpstreamWsMessage::Pong(_))) | Some(Ok(UpstreamWsMessage::Frame(_))) => {}
                    Some(Ok(UpstreamWsMessage::Close(_))) | Some(Err(_)) | None => {
                        let _ = client_tx.send(AxumWsMessage::Close(None)).await;
                        break;
                    }
                }
            }
            _ = ping_tick.tick() => {
                if client_tx.send(AxumWsMessage::Ping(Default::default())).await.is_err()
                    || upstream_tx.send(UpstreamWsMessage::Ping(Default::default())).await.is_err()
                {
                    break;
                }
            }
            _ = refresh_tick.tick() => {
                if let Some(run) = &workflow {
                    if !tokio::time::timeout(Duration::from_secs(4),run.current()).await.unwrap_or(false) {
                        break;
                    }
                    continue;
                }
                if let Err(error) = hands.pool.touch(&lease.lease_id, thread_key.as_str(), &principal).await {
                    tracing::warn!(
                        component = "api_server",
                        thread_key = %thread_key,
                        lease_id = %lease.lease_id,
                        %error,
                        "failed to renew hand lease during active PTY session"
                    );
                }
                match sign_hand_turn_token(
                    &hands,
                    &thread_key,
                    &principal,
                    requester.as_deref(),
                    "hand-pty",
                ) {
                    Ok(fresh) => {
                        let payload = json!({ "type": "auth", "turn_token": fresh }).to_string();
                        if upstream_tx.send(UpstreamWsMessage::Text(payload.into())).await.is_err() {
                            break;
                        }
                    }
                    Err(error) => {
                        tracing::warn!(
                            component = "api_server",
                            thread_key = %thread_key,
                            ?error,
                            "failed to refresh hand PTY turn token"
                        );
                    }
                }
            }
        }
    }

    tracing::info!(
        component = "api_server",
        event = "hand_pty_closed",
        thread_key = %thread_key,
        principal = %principal,
        requester = requester.as_deref().unwrap_or(""),
        hand_id = %lease.hand_id,
        lease_id = %lease.lease_id,
        duration_ms = started.elapsed().as_millis() as u64,
        "closed direct hand PTY proxy session"
    );
}

/// The routes exist only when hands are enabled, so a missing runtime means
/// api-rs is still starting: a retryable 503, never a 404 that a caller could
/// read as "this lease is gone".
fn hands(state: &AppState) -> Result<HandsRuntime, ApiError> {
    state
        .hands()
        .ok_or_else(|| ApiError::ServiceUnavailable("api-rs is still starting".to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Router, http::StatusCode, response::IntoResponse, routing::get};

    fn test_lease(url: String) -> HandLease {
        HandLease {
            lease_id: "hls_test".to_owned(),
            hand_id: "hnd_test".to_owned(),
            principal: "prn_test".to_owned(),
            url,
            token: "hand-secret".to_owned(),
            expires_at: time::OffsetDateTime::now_utc() + time::Duration::minutes(5),
        }
    }

    #[tokio::test]
    async fn fetch_job_tail_enforces_auth_size_limits_and_no_redirects() {
        let mode = Arc::new(std::sync::Mutex::new("ok".to_owned()));
        let app = Router::new().route(
            "/job-tail",
            get({
                let mode = Arc::clone(&mode);
                move |headers: HeaderMap| {
                    let mode = Arc::clone(&mode);
                    async move {
                        let auth = headers
                            .get(header::AUTHORIZATION)
                            .and_then(|v| v.to_str().ok());
                        if auth != Some("Bearer hand-secret") {
                            return StatusCode::UNAUTHORIZED.into_response();
                        }
                        let current = mode.lock().unwrap().clone();
                        match current.as_str() {
                            "ok" => Json(json!({ "output": "hello world\n" })).into_response(),
                            "max_output" => {
                                Json(json!({ "output": "a".repeat(MAX_JOB_TAIL_OUTPUT_BYTES) }))
                                    .into_response()
                            }
                            "over_output" => Json(json!({
                                "output": "a".repeat(MAX_JOB_TAIL_OUTPUT_BYTES + 1)
                            }))
                            .into_response(),
                            "over_body" => Json(json!({
                                "output": "ok",
                                "pad": "x".repeat(MAX_JOB_TAIL_BODY_BYTES as usize + 10)
                            }))
                            .into_response(),
                            "redirect" => {
                                (StatusCode::FOUND, [(header::LOCATION, "/other")]).into_response()
                            }
                            _ => StatusCode::NOT_FOUND.into_response(),
                        }
                    }
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let client = build_tail_http();
        let lease = test_lease(url);

        assert_eq!(
            fetch_job_tail_with_client(&client, &lease).await.unwrap(),
            "hello world\n"
        );

        *mode.lock().unwrap() = "max_output".to_owned();
        assert_eq!(
            fetch_job_tail_with_client(&client, &lease)
                .await
                .unwrap()
                .len(),
            MAX_JOB_TAIL_OUTPUT_BYTES
        );

        *mode.lock().unwrap() = "over_output".to_owned();
        assert!(matches!(
            fetch_job_tail_with_client(&client, &lease).await,
            Err(ApiError::ServiceUnavailable(_))
        ));

        *mode.lock().unwrap() = "over_body".to_owned();
        assert!(matches!(
            fetch_job_tail_with_client(&client, &lease).await,
            Err(ApiError::NotFound(_))
        ));

        *mode.lock().unwrap() = "redirect".to_owned();
        assert!(matches!(
            fetch_job_tail_with_client(&client, &lease).await,
            Err(ApiError::NotFound(_))
        ));

        server.abort();
    }
}
