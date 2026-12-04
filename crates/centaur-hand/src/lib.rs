//! `centaur-hand`: the daemon side of a Centaur hand.
//!
//! A hand is a single-use Linux box that serves nanocode's Codex workspace
//! tools over HTTP:
//!
//! - `POST /tools/{name}` on `CENTAUR_HAND_LISTEN` (`0.0.0.0:7070`),
//!   authenticated with `Authorization: Bearer <token>`;
//! - `GET /healthz` on `CENTAUR_HAND_HEALTH_LISTEN` (`0.0.0.0:7071`), bound
//!   only once the tool listener is serving.
//!
//! Workspace process state (`exec_command` sessions polled by `write_stdin`)
//! lives in this daemon and persists across calls and turns.

use std::{
    collections::HashMap,
    future::Future,
    net::SocketAddr,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    task::{Context as TaskContext, Poll},
};

use anyhow::{Context, Result, bail};
use axum::{
    Json, Router,
    body::Body,
    extract::{Path as AxumPath, Request, State},
    http::{HeaderMap, StatusCode, header::AUTHORIZATION},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use nanocode::tools::{
    Tool, ToolContext, ToolDefinition, ToolInput, ToolOutput, WorkspaceTools,
    contract::{DEFAULT_TOOL_OUTPUT_TOKENS, ToolOutputBody, ToolOutputContent},
};
use serde_json::{Map, Value, json, value::RawValue};
use subtle::ConstantTimeEq;
use tokio::{net::TcpListener, sync::oneshot, task::JoinHandle};
use tracing::{info, warn};

/// Cap on a single `POST /tools/{name}` request body.
const MAX_BODY_BYTES: usize = 4 * 1024 * 1024;
/// Fixed session id passed to standalone workspace tools so every call sees
/// the same process sessions.
const HAND_SESSION_ID: &str = "centaur-hand";

/// Everything the daemon needs to serve one hand.
#[derive(Clone, Debug)]
pub struct Config {
    /// Tool HTTP server address, normally `0.0.0.0:7070`.
    pub listen: SocketAddr,
    /// Readiness probe address, normally `0.0.0.0:7071`.
    pub health_listen: SocketAddr,
    /// File holding the hand token. It is read once and never logged.
    pub token_file: PathBuf,
    /// Directory the workspace tools run in.
    pub workspace: PathBuf,
}

struct RegisteredTool {
    tool: Arc<dyn Tool>,
    freeform: bool,
}

struct TurnAuthState {
    active_calls: usize,
    last_token: Option<String>,
    last_thread: Option<String>,
}

struct TurnAuthGuard {
    state: Arc<AppState>,
    held: bool,
}

impl Drop for TurnAuthGuard {
    fn drop(&mut self) {
        if !self.held {
            return;
        }
        let mut guard = self
            .state
            .turn_auth
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.active_calls = guard.active_calls.saturating_sub(1);
        if guard.active_calls == 0 {
            let token_path = self.state.centaur_dir.join("turn-token");
            if let Err(error) = std::fs::remove_file(&token_path)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                warn!(%error, "failed to remove hand turn-token after tool call");
            }
            guard.last_token = None;
        }
    }
}

struct AppState {
    token: String,
    tools: HashMap<String, RegisteredTool>,
    /// nanocode's workspace tools use `nanocode_platform` timers and tasks,
    /// which require a `nanocode_executor` runtime.
    nanocode: nanocode_executor::Runtime,
    calls: AtomicU64,
    /// Directory where per-turn credentials/session metadata are materialized
    /// (`$HOME/.centaur`, i.e., `<workspace>/../.centaur`).
    centaur_dir: PathBuf,
    /// Active call count + last materialized `(turn_token, thread_key)`.
    /// `turn-token` is deleted as soon as the last in-flight tool call finishes.
    turn_auth: Mutex<TurnAuthState>,
}

/// A running hand daemon.
///
/// Dropping this stops the HTTP and health listeners.
pub struct RunningHand {
    listen: SocketAddr,
    health: SocketAddr,
    tasks: Vec<JoinHandle<()>>,
    stopped: oneshot::Receiver<String>,
}

impl RunningHand {
    /// The bound tool HTTP server address.
    #[must_use]
    pub const fn listen(&self) -> SocketAddr {
        self.listen
    }

    /// The bound readiness probe address.
    #[must_use]
    pub const fn health(&self) -> SocketAddr {
        self.health
    }

    /// Wait until the HTTP server stops, and return why.
    pub async fn stopped(&mut self) -> String {
        (&mut self.stopped)
            .await
            .unwrap_or_else(|_| "the hand server exited".to_owned())
    }
}

impl Drop for RunningHand {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}

/// Read the hand token, refusing a missing, empty, or unreadable file.
pub fn read_token(path: &Path) -> Result<String> {
    let raw = std::fs::read_to_string(path)
        .with_context(|| format!("read hand token from {}", path.display()))?;
    let token = raw.trim();
    if token.is_empty() {
        bail!("hand token file {} is empty", path.display());
    }
    Ok(token.to_owned())
}

/// Bind the listeners, start the hand daemon, and return once it is serving.
///
/// # Errors
///
/// Fails if the token is missing or empty, either socket cannot bind, the
/// workspace cannot be created, or the nanocode executor cannot start.
pub async fn start(config: Config) -> Result<RunningHand> {
    let token = read_token(&config.token_file)?;
    std::fs::create_dir_all(&config.workspace)
        .with_context(|| format!("create workspace {}", config.workspace.display()))?;

    choose_shell();
    let nanocode = nanocode_executor::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("build nanocode executor")?;

    // Inherit sensitive-named env vars from the pod spec (such as placeholder
    // tokens set via hands.extraEnv) so nanocode's sanitizer does not strip
    // them; non-sensitive pod env vars are inherited automatically.
    let env = nanocode::tools::ambient_sensitive_environment();
    let executor = WorkspaceTools::with_jobs(config.workspace.clone())
        .into_source()
        .create(env, None);

    let tools = register_tools(executor.tools());
    let centaur_dir = config
        .workspace
        .parent()
        .unwrap_or(&config.workspace)
        .join(".centaur");
    let state = Arc::new(AppState {
        token,
        tools,
        nanocode,
        calls: AtomicU64::new(0),
        centaur_dir,
        turn_auth: Mutex::new(TurnAuthState {
            active_calls: 0,
            last_token: None,
            last_thread: None,
        }),
    });

    let listener = TcpListener::bind(config.listen)
        .await
        .with_context(|| format!("bind hand listener on {}", config.listen))?;
    let listen_addr = listener.local_addr()?;

    let (stopped_tx, stopped_rx) = oneshot::channel();
    let app = router(state);
    let server_task = tokio::spawn(async move {
        let reason = match axum::serve(listener, app).await {
            Ok(()) => "tool server stopped".to_owned(),
            Err(error) => format!("tool server failed: {error}"),
        };
        warn!(%reason, "hand server stopped");
        let _ = stopped_tx.send(reason);
    });

    // Last: the readiness probe answers only once the tool server is bound.
    let health_listener = TcpListener::bind(config.health_listen)
        .await
        .with_context(|| format!("bind health listener on {}", config.health_listen))?;
    let health_addr = health_listener.local_addr()?;
    let health_task = tokio::spawn(serve_health(health_listener));

    info!(
        listen = %listen_addr,
        health = %health_addr,
        workspace = %config.workspace.display(),
        "centaur-hand serving"
    );
    Ok(RunningHand {
        listen: listen_addr,
        health: health_addr,
        tasks: vec![health_task, server_task],
        stopped: stopped_rx,
    })
}

fn router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/tools/{name}", post(call_tool))
        .route_layer(middleware::from_fn_with_state(state.clone(), require_auth))
        .with_state(state)
}

async fn require_auth(
    State(state): State<Arc<AppState>>,
    request: Request,
    next: Next,
) -> Response {
    let presented = request
        .headers()
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(bearer);
    let authorized =
        presented.is_some_and(|token| bool::from(token.as_bytes().ct_eq(state.token.as_bytes())));
    if !authorized {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "unauthorized" })),
        )
            .into_response();
    }
    next.run(request).await
}

fn bearer(value: &str) -> Option<&str> {
    value
        .strip_prefix("Bearer ")
        .map(str::trim)
        .filter(|token| !token.is_empty())
}

/// Atomically write the turn's verified hand token (`X-Centaur-Turn-Token`)
/// and thread key (`X-Centaur-Thread`) into `<centaur_dir>` (`0600`) for the
/// duration of this tool call, returning an RAII guard that removes
/// `turn-token` as soon as no tool call is in flight.
fn acquire_turn_auth(state: &Arc<AppState>, headers: &HeaderMap) -> TurnAuthGuard {
    let turn_token = headers
        .get("x-centaur-turn-token")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|v| !v.is_empty());
    let thread_key = headers
        .get("x-centaur-thread")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|v| !v.is_empty());
    if turn_token.is_none() && thread_key.is_none() {
        return TurnAuthGuard {
            state: Arc::clone(state),
            held: false,
        };
    }
    let mut guard = state
        .turn_auth
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.active_calls += 1;
    if let Some(token) = turn_token
        && guard.last_token.as_deref() != Some(token)
    {
        if let Err(error) = write_secret_file(&state.centaur_dir, "turn-token", token) {
            warn!(%error, "failed to write hand turn-token");
        } else {
            guard.last_token = Some(token.to_owned());
        }
    }
    if let Some(thread) = thread_key
        && guard.last_thread.as_deref() != Some(thread)
    {
        if let Err(error) = write_secret_file(&state.centaur_dir, "slipway-session", thread) {
            warn!(%error, "failed to write hand slipway-session");
        } else {
            guard.last_thread = Some(thread.to_owned());
        }
    }
    TurnAuthGuard {
        state: Arc::clone(state),
        held: true,
    }
}

fn write_secret_file(dir: &Path, name: &str, value: &str) -> Result<()> {
    std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    let target = dir.join(name);
    let tmp = dir.join(format!(".{name}.tmp.{}", std::process::id()));
    std::fs::write(&tmp, format!("{value}\n"))
        .with_context(|| format!("write {}", tmp.display()))?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))
        .with_context(|| format!("chmod {}", tmp.display()))?;
    std::fs::rename(&tmp, &target)
        .with_context(|| format!("rename {} -> {}", tmp.display(), target.display()))?;
    Ok(())
}

async fn call_tool(
    State(state): State<Arc<AppState>>,
    AxumPath(name): AxumPath<String>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let Some(entry) = state.tools.get(&name) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("unknown tool `{name}`") })),
        )
            .into_response();
    };
    let bytes = match axum::body::to_bytes(body, MAX_BODY_BYTES).await {
        Ok(bytes) => bytes,
        Err(_) => {
            return (
                StatusCode::PAYLOAD_TOO_LARGE,
                Json(json!({
                    "error": format!("request body exceeds {MAX_BODY_BYTES} bytes")
                })),
            )
                .into_response();
        }
    };
    let input = match parse_tool_input(&bytes, entry.freeform) {
        Ok(input) => input,
        Err(message) => {
            return (StatusCode::BAD_REQUEST, Json(json!({ "error": message }))).into_response();
        }
    };

    let _turn_auth_guard = acquire_turn_auth(&state, &headers);

    let tool = Arc::clone(&entry.tool);
    let call_id = format!("hand-call-{}", state.calls.fetch_add(1, Ordering::Relaxed));
    // Run on nanocode's executor so workspace tools have their timers and
    // blocking pool. Dropping this future (for example when the HTTP client
    // disconnects) aborts the task, which drops the tool future on nanocode's
    // executor and terminates any foreground process started by this call
    // without touching other sessions.
    let handle = state.nanocode.spawn(async move {
        let context = ToolContext::new(
            "",
            HAND_SESSION_ID,
            &call_id,
            &[],
            DEFAULT_TOOL_OUTPUT_TOKENS,
        );
        tool.execute(input, context).await
    });
    let response = match AbortOnDrop(handle).await {
        Ok(Ok(output)) => answer(&output),
        Ok(Err(error)) => failure(error.to_string()),
        Err(error) => failure(format!("tool task failed: {error}")),
    };
    Json(response).into_response()
}

fn parse_tool_input(bytes: &[u8], freeform: bool) -> Result<ToolInput, String> {
    let text = std::str::from_utf8(bytes).map_err(|error| format!("invalid UTF-8: {error}"))?;
    let raw: Box<RawValue> =
        serde_json::from_str(text).map_err(|error| format!("invalid JSON: {error}"))?;
    if freeform && raw.get().starts_with('"') {
        let s: String =
            serde_json::from_str(raw.get()).map_err(|error| format!("invalid JSON: {error}"))?;
        return Ok(ToolInput::Freeform(s));
    }
    Ok(ToolInput::Function(raw))
}

/// A tool's answer: its structured result when it has one (`exec_command`
/// and `write_stdin` report `output`, `exit_code`, and a running process's
/// `session_id`), else its text as `output`; plus `success` either way.
fn answer(output: &ToolOutput) -> Value {
    let mut body = match output.structured_result() {
        Value::Object(fields) if fields.contains_key("output") => fields,
        _ => Map::from_iter([(
            "output".to_owned(),
            Value::String(render_output(&output.output)),
        )]),
    };
    body.insert("success".to_owned(), Value::Bool(output.success));
    Value::Object(body)
}

fn failure(message: String) -> Value {
    json!({ "success": false, "output": message })
}

fn render_output(body: &ToolOutputBody) -> String {
    match body {
        ToolOutputBody::Text(text) => text.clone(),
        ToolOutputBody::Content(items) => items
            .iter()
            .map(|item| match item {
                ToolOutputContent::InputText { text } => text.as_str(),
                ToolOutputContent::InputImage { .. } | ToolOutputContent::InputImageFile { .. } => {
                    "[image output omitted]"
                }
                ToolOutputContent::InputAudio { .. } => "[audio output omitted]",
                ToolOutputContent::InputFile { .. } => "[file output omitted]",
                ToolOutputContent::EncryptedContent { .. } => "[encrypted output omitted]",
            })
            .collect::<Vec<_>>()
            .join("\n"),
    }
}

/// The workspace tools by name. A tool nanocode defines with a freeform
/// grammar (`apply_patch`) also accepts its input as a JSON string.
fn register_tools(workspace_tools: Vec<Arc<dyn Tool>>) -> HashMap<String, RegisteredTool> {
    workspace_tools
        .into_iter()
        .filter_map(|tool| {
            let (name, freeform) = match tool.definition() {
                ToolDefinition::Function { name, .. } => (name.to_string(), false),
                ToolDefinition::Custom { name, .. } => (name.to_string(), true),
                ToolDefinition::Namespace { .. }
                | ToolDefinition::ToolSearch { .. }
                | ToolDefinition::WebSearch { .. } => {
                    return None;
                }
            };
            Some((name, RegisteredTool { tool, freeform }))
        })
        .collect()
}

/// Aborts the spawned nanocode task when the HTTP handler future is dropped.
struct AbortOnDrop<T>(nanocode_executor::JoinHandle<T>);

impl<T> Future for AbortOnDrop<T> {
    type Output = Result<T, nanocode_executor::JoinError>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<Self::Output> {
        Pin::new(&mut self.0).poll(cx)
    }
}

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// nanocode's workspace process tools refuse to run until the process selects
/// the shell they spawn. A hand image ships bash, so select it directly: the
/// `psh` shell is the nanocode CLI's own binary and has no place in this daemon.
fn choose_shell() {
    use std::sync::Once;
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let program = if Path::new("/bin/bash").is_file() {
            PathBuf::from("/bin/bash")
        } else {
            PathBuf::from("/bin/sh")
        };
        let shell = nanocode_home::shell::Shell::psh(program, Vec::new());
        if let Err(chosen) = nanocode_home::shell::choose(shell) {
            info!(shell = %chosen.path().display(), "hand shell already selected");
        }
    });
}

async fn serve_health(listener: TcpListener) {
    let app = Router::new().route("/healthz", get(|| async { "ok" }));
    if let Err(error) = axum::serve(listener, app).await {
        warn!(%error, "health server stopped");
    }
}
