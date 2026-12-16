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
    workflow_hand::{HandBinding, WorkflowPtyOptions, WorkflowWatch},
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

/// Principal-level Hand egress policy stored in Console `principals.labels`.
/// Any principal with `{"hand_egress": "offline"}` receives only offline Hand pods
/// (`centaur.ai/hand-egress=offline`), regardless of whether it requests a named
/// profile or a default Hand.
fn principal_labels_allow_public_egress(labels: &Value) -> bool {
    labels.get("hand_egress").and_then(Value::as_str) != Some("offline")
}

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
            .filter(|&limit| limit > 0)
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

    async fn principal_allows_public_egress(
        &self,
        state: &AppState,
        principal: &str,
    ) -> Result<bool, ApiError> {
        use centaur_console_db::areas::principals::{PrincipalError, find_principal_by_oid};
        let Ok(db) = state.console_db() else {
            return Ok(true);
        };
        match find_principal_by_oid(&db, principal).await {
            Ok(view) => Ok(principal_labels_allow_public_egress(&view.row.labels)),
            Err(PrincipalError::NotFound(_)) => Ok(true),
            Err(error) => Err(ApiError::Internal(format!(
                "failed to check principal hand egress policy: {error:?}"
            ))),
        }
    }

    async fn checkout(
        &self,
        state: &AppState,
        req: LeaseRequest<'_>,
        requested: Option<String>,
    ) -> Result<HandLease, ApiError> {
        let allow_public_egress = self
            .principal_allows_public_egress(state, req.principal)
            .await?;
        let name = match requested {
            Some(name) => Some(name),
            None => self.pool.thread_profile(req.thread_key).await?,
        };
        if let Some(name) = name {
            let profile = self.authorize_profile(state, &name, req.principal).await?;
            Ok(self
                .pool
                .lease_profile_with_egress(req, &name, profile, allow_public_egress)
                .await?)
        } else {
            Ok(self
                .pool
                .lease_with_egress(req, allow_public_egress)
                .await?)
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
const PTY_WORKFLOW_RECHECK_INTERVAL: Duration = Duration::from_secs(5);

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
        principal_foreign_id: None,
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

fn hand_pty_ws_url(
    base_url: &str,
    cols: Option<u16>,
    rows: Option<u16>,
    cwd: Option<&str>,
) -> Result<String, ApiError> {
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
    let cwd = cwd.map(str::trim).filter(|s| !s.is_empty());
    if cols.is_some() || rows.is_some() || cwd.is_some() {
        let mut pairs = url.query_pairs_mut();
        if let Some(cols) = cols {
            pairs.append_pair("cols", &cols.to_string());
        }
        if let Some(rows) = rows {
            pairs.append_pair("rows", &rows.to_string());
        }
        if let Some(cwd) = cwd {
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
    let ws_url = hand_pty_ws_url(&lease.url, query.cols, query.rows, query.cwd.as_deref())?;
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
                hands: Some(hands),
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
    hands: Option<HandsRuntime>,
    lease: HandLease,
    thread_key: ThreadKey,
    principal: String,
    requester: Option<String>,
    workflow: Option<WorkflowWatch>,
}

async fn resolve_existing_lease(
    state: &AppState,
    binding: &HandBinding,
) -> Result<(HandsRuntime, HandLease), ApiError> {
    let hands = hands(state)?;
    if let Some(profile) = binding.profile.as_deref() {
        hands
            .authorize_profile(state, profile, &binding.principal)
            .await?;
    }
    let lease = hands
        .pool
        .existing(
            LeaseRequest {
                thread_key: &binding.thread_key,
                principal: &binding.principal,
            },
            &binding.hand,
            binding.profile.as_deref(),
        )
        .await?;
    if lease.lease_id != binding.lease_id {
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

/// Read the bounded `/job-tail` ring buffer of a pinned, already-leased
/// workflow Hand without provisioning a Hand, renewing its lease, consuming
/// `job_wait` output, or calling a model. Re-verifies the workflow binding
/// after fetching so ended runs never leak output.
pub(crate) async fn read_workflow_output(
    state: &AppState,
    watch: &WorkflowWatch,
) -> Result<String, ApiError> {
    let (hands, lease) = resolve_existing_lease(state, watch.binding()).await?;
    let output = fetch_job_tail(&hands, &lease).await?;
    if !watch.current().await {
        return Err(ApiError::NotFound("Workflow ended".into()));
    }
    Ok(output)
}

async fn connect_watch_upstream(
    lease: &HandLease,
    options: &WorkflowPtyOptions,
) -> Result<
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
    ApiError,
> {
    let url = hand_pty_ws_url(
        &lease.url,
        options.cols,
        options.rows,
        options.cwd.as_deref(),
    )?;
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
    Ok(upstream)
}

/// Unlike an interactive Hand PTY session, a workflow watch shell never
/// provisions a Hand, never extends its lease, and never mints or refreshes
/// turn credentials. The workflow owns the workspace lifetime.
pub(crate) async fn watch_workflow(
    state: AppState,
    watch: WorkflowWatch,
    options: WorkflowPtyOptions,
    ws: WebSocketUpgrade,
) -> Result<Response, ApiError> {
    let binding = watch.binding();
    let thread_key = ThreadKey::try_from(binding.thread_key.clone())?;
    let principal = binding.principal.clone();
    let requester = options
        .requester
        .clone()
        .or_else(|| binding.requester.clone());
    let (_hands, lease) = resolve_existing_lease(&state, binding).await?;
    let mut upstream = connect_watch_upstream(&lease, &options).await?;
    if !watch.current().await {
        let _ = tokio::time::timeout(Duration::from_millis(500), upstream.close(None)).await;
        return Err(ApiError::NotFound("Workflow ended".into()));
    }
    let ctx = PtyContext {
        hands: None,
        lease,
        thread_key,
        principal,
        requester,
        workflow: Some(watch),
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
    proxy_hand_pty_with_intervals(
        client_ws,
        upstream_ws,
        ctx,
        PTY_PING_INTERVAL,
        PTY_WORKFLOW_RECHECK_INTERVAL,
    )
    .await;
}

async fn proxy_hand_pty_with_intervals<S>(
    client_ws: AxumWebSocket,
    upstream_ws: tokio_tungstenite::WebSocketStream<S>,
    ctx: PtyContext,
    ping_interval: Duration,
    workflow_recheck_interval: Duration,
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

    let mut ping_tick = tokio::time::interval(ping_interval);
    ping_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    ping_tick.tick().await;

    let mut refresh_tick = tokio::time::interval(if workflow.is_some() {
        workflow_recheck_interval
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
                if let Some(watch) = &workflow {
                    if !tokio::time::timeout(Duration::from_secs(4), watch.current())
                        .await
                        .unwrap_or(false)
                    {
                        let _ = tokio::time::timeout(
                            Duration::from_millis(500),
                            client_tx.send(AxumWsMessage::Close(None)),
                        )
                        .await;
                        let _ = tokio::time::timeout(
                            Duration::from_millis(500),
                            upstream_tx.send(UpstreamWsMessage::Close(None)),
                        )
                        .await;
                        break;
                    }
                    continue;
                }
                let Some(hands) = &hands else {
                    break;
                };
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
                    hands,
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
pub(crate) async fn test_watch_workflow_proxy(
    lease: HandLease,
    watch: WorkflowWatch,
    options: WorkflowPtyOptions,
    ws: WebSocketUpgrade,
    recheck_interval: Duration,
) -> Result<Response, ApiError> {
    let binding = watch.binding();
    let thread_key = ThreadKey::try_from(binding.thread_key.clone())?;
    let principal = binding.principal.clone();
    let requester = options
        .requester
        .clone()
        .or_else(|| binding.requester.clone());
    let mut upstream = connect_watch_upstream(&lease, &options).await?;
    if !watch.current().await {
        let _ = tokio::time::timeout(Duration::from_millis(500), upstream.close(None)).await;
        return Err(ApiError::NotFound("Workflow ended".into()));
    }
    let ctx = PtyContext {
        hands: None,
        lease,
        thread_key,
        principal,
        requester,
        workflow: Some(watch),
    };
    Ok(ws.max_message_size(65536).on_upgrade(move |client| {
        proxy_hand_pty_with_intervals(
            client,
            upstream,
            ctx,
            Duration::from_secs(60),
            recheck_interval,
        )
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Router, http::StatusCode, response::IntoResponse, routing::get};
    use std::sync::atomic::{AtomicBool, Ordering};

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

    #[test]
    fn hand_pty_ws_url_forwards_cols_rows_and_cwd() {
        let url =
            hand_pty_ws_url("http://127.0.0.1:7070/", Some(132), Some(42), Some("/work")).unwrap();
        assert_eq!(url, "ws://127.0.0.1:7070/pty?cols=132&rows=42&cwd=%2Fwork");

        let bare = hand_pty_ws_url("https://hand.example", None, None, Some("   ")).unwrap();
        assert_eq!(bare, "wss://hand.example/pty");
    }

    #[tokio::test]
    async fn watch_workflow_pty_relays_strips_auth_never_touches_lease_and_disconnects_on_revocation()
     {
        let received_query = Arc::new(std::sync::Mutex::new(String::new()));
        let received_auth = Arc::new(std::sync::Mutex::new(None::<String>));
        let saw_turn_header = Arc::new(AtomicBool::new(false));
        let saw_thread_header = Arc::new(AtomicBool::new(false));
        let received_text = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let upstream_closed = Arc::new(tokio::sync::Notify::new());

        let mock_hand = Router::new().route(
            "/pty",
            get({
                let received_query = Arc::clone(&received_query);
                let received_auth = Arc::clone(&received_auth);
                let saw_turn_header = Arc::clone(&saw_turn_header);
                let saw_thread_header = Arc::clone(&saw_thread_header);
                let received_text = Arc::clone(&received_text);
                let upstream_closed = Arc::clone(&upstream_closed);
                move |uri: axum::http::Uri, headers: HeaderMap, ws: WebSocketUpgrade| {
                    let received_query = Arc::clone(&received_query);
                    let received_auth = Arc::clone(&received_auth);
                    let saw_turn_header = Arc::clone(&saw_turn_header);
                    let saw_thread_header = Arc::clone(&saw_thread_header);
                    let received_text = Arc::clone(&received_text);
                    let upstream_closed = Arc::clone(&upstream_closed);
                    async move {
                        *received_query.lock().unwrap() =
                            uri.query().unwrap_or_default().to_owned();
                        *received_auth.lock().unwrap() = headers
                            .get(header::AUTHORIZATION)
                            .and_then(|v| v.to_str().ok())
                            .map(ToOwned::to_owned);
                        if headers.contains_key("x-centaur-turn-token") {
                            saw_turn_header.store(true, Ordering::SeqCst);
                        }
                        if headers.contains_key("x-centaur-thread") {
                            saw_thread_header.store(true, Ordering::SeqCst);
                        }
                        ws.on_upgrade(move |mut socket| async move {
                            while let Some(Ok(msg)) = socket.recv().await {
                                match msg {
                                    AxumWsMessage::Binary(data) => {
                                        let mut echoed = b"echo:".to_vec();
                                        echoed.extend_from_slice(&data);
                                        if socket
                                            .send(AxumWsMessage::Binary(echoed.into()))
                                            .await
                                            .is_err()
                                        {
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

        let live = Arc::new(AtomicBool::new(true));
        let lease = test_lease(hand_url);

        let proxy_app = Router::new().route(
            "/watch",
            get({
                let lease = lease.clone();
                let live = Arc::clone(&live);
                move |ws: WebSocketUpgrade| {
                    let lease = lease.clone();
                    let live = Arc::clone(&live);
                    async move {
                        let watch = WorkflowWatch::Callback {
                            binding: HandBinding {
                                hand: lease.hand_id.clone(),
                                lease_id: lease.lease_id.clone(),
                                thread_key: "workflow:test:1".to_owned(),
                                principal: lease.principal.clone(),
                                profile: None,
                                requester: Some("user-1".to_owned()),
                            },
                            check: Arc::new(move || live.load(Ordering::SeqCst)),
                        };
                        let options = WorkflowPtyOptions {
                            cols: Some(132),
                            rows: Some(42),
                            cwd: Some("/work/sub".to_owned()),
                            requester: Some("user-1".to_owned()),
                        };
                        test_watch_workflow_proxy(
                            lease,
                            watch,
                            options,
                            ws,
                            Duration::from_millis(40),
                        )
                        .await
                    }
                }
            }),
        );
        let proxy_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy_ws_url = format!("ws://{}/watch", proxy_listener.local_addr().unwrap());
        let proxy_server = tokio::spawn(async move {
            axum::serve(proxy_listener, proxy_app).await.unwrap();
        });

        let (mut client_ws, _) = tokio_tungstenite::connect_async(&proxy_ws_url)
            .await
            .unwrap();

        // 1. Binary relay works end-to-end.
        client_ws
            .send(UpstreamWsMessage::Binary(b"hello\n".to_vec().into()))
            .await
            .unwrap();
        let reply = tokio::time::timeout(Duration::from_secs(2), client_ws.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(
            reply,
            UpstreamWsMessage::Binary(b"echo:hello\n".to_vec().into())
        );

        // 2. Resize control frame is forwarded, while forged internal auth frames are stripped.
        client_ws
            .send(UpstreamWsMessage::Text(
                r#"{"type":"auth","turn_token":"forged-token"}"#.into(),
            ))
            .await
            .unwrap();
        client_ws
            .send(UpstreamWsMessage::Text(
                r#"{"type":"resize","cols":120,"rows":36}"#.into(),
            ))
            .await
            .unwrap();

        // Wait across multiple watch recheck ticks so we verify no turn-token auth frame is
        // emitted and no lease touch is attempted while the watch remains live.
        tokio::time::sleep(Duration::from_millis(160)).await;
        client_ws
            .send(UpstreamWsMessage::Binary(b"still-live".to_vec().into()))
            .await
            .unwrap();
        let reply2 = tokio::time::timeout(Duration::from_secs(2), client_ws.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(
            reply2,
            UpstreamWsMessage::Binary(b"echo:still-live".to_vec().into())
        );

        // 3. Flipping watch state immediately disconnects both client and upstream.
        live.store(false, Ordering::SeqCst);
        let closed = tokio::time::timeout(Duration::from_secs(2), async {
            while let Some(msg) = client_ws.next().await {
                if matches!(msg, Ok(UpstreamWsMessage::Close(_)) | Err(_)) {
                    return true;
                }
            }
            true
        })
        .await
        .unwrap();
        assert!(closed, "client WebSocket should close when watch ends");
        tokio::time::timeout(Duration::from_secs(2), upstream_closed.notified())
            .await
            .expect("upstream mock Hand WebSocket should close when watch ends");

        assert_eq!(
            received_query.lock().unwrap().as_str(),
            "cols=132&rows=42&cwd=%2Fwork%2Fsub"
        );
        assert_eq!(
            received_auth.lock().unwrap().as_deref(),
            Some("Bearer hand-secret")
        );
        assert!(!saw_turn_header.load(Ordering::SeqCst));
        assert!(!saw_thread_header.load(Ordering::SeqCst));
        assert_eq!(
            received_text.lock().unwrap().as_slice(),
            &[r#"{"type":"resize","cols":120,"rows":36}"#.to_owned()]
        );

        proxy_server.abort();
        hand_server.abort();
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

    #[test]
    fn principal_hand_egress_label_opt_out() {
        assert!(principal_labels_allow_public_egress(&json!({})));
        assert!(principal_labels_allow_public_egress(
            &json!({ "hand_egress": "online" })
        ));
        assert!(!principal_labels_allow_public_egress(
            &json!({ "hand_egress": "offline" })
        ));
        assert!(principal_labels_allow_public_egress(&Value::Null));
    }
}
