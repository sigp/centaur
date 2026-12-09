//! Interactive PTY WebSocket endpoint (`GET /pty`) for `centaur-hand`.
//!
//! Framing:
//! - Binary frames carry raw PTY stdin (client → hand) and stdout/stderr (hand → client).
//! - Text frames carry small JSON control messages:
//!   - client → hand: `{"type":"resize","cols":120,"rows":36}`, `{"type":"input","data":"..."}`,
//!     and internal `api-rs`-only `{"type":"auth","turn_token":"..."}` refreshes.
//!   - hand → client: `{"type":"exit","code":0}` or `{"type":"error","message":"..."}`.

use std::{
    fs::File,
    io::{Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    ptr,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use anyhow::{Context, Result};
use axum::{
    Json,
    extract::{
        Query, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::json;
use tokio::sync::{mpsc, oneshot};
use tracing::{info, warn};

use crate::{AppState, TurnAuthGuard, acquire_turn_auth, refresh_turn_token};

const DEFAULT_COLS: u16 = 100;
const DEFAULT_ROWS: u16 = 30;
const MIN_COLS: u16 = 10;
const MAX_COLS: u16 = 500;
const MIN_ROWS: u16 = 4;
const MAX_ROWS: u16 = 200;
const MAX_ACTIVE_PTYS: usize = 8;
const PTY_READ_BUF_BYTES: usize = 8192;
const CHANNEL_CAPACITY: usize = 128;

#[derive(Debug, Deserialize)]
pub(crate) struct PtyQuery {
    cols: Option<u16>,
    rows: Option<u16>,
    cwd: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ClientControl {
    Resize { cols: u16, rows: u16 },
    Auth { turn_token: String },
    Input { data: String },
}

struct PtySlotGuard {
    active: Arc<AtomicUsize>,
}

impl PtySlotGuard {
    fn try_acquire(active: &Arc<AtomicUsize>) -> Option<Self> {
        let mut current = active.load(Ordering::Relaxed);
        while current < MAX_ACTIVE_PTYS {
            match active.compare_exchange_weak(
                current,
                current + 1,
                Ordering::AcqRel,
                Ordering::Relaxed,
            ) {
                Ok(_) => {
                    return Some(Self {
                        active: Arc::clone(active),
                    });
                }
                Err(next) => current = next,
            }
        }
        None
    }
}

impl Drop for PtySlotGuard {
    fn drop(&mut self) {
        self.active.fetch_sub(1, Ordering::AcqRel);
    }
}

fn clamp_cols(cols: Option<u16>) -> u16 {
    cols.unwrap_or(DEFAULT_COLS).clamp(MIN_COLS, MAX_COLS)
}

fn clamp_rows(rows: Option<u16>) -> u16 {
    rows.unwrap_or(DEFAULT_ROWS).clamp(MIN_ROWS, MAX_ROWS)
}

fn resolve_cwd(requested: Option<&str>, fallback: &Path) -> PathBuf {
    if let Some(raw) = requested.map(str::trim).filter(|s| !s.is_empty()) {
        let candidate = PathBuf::from(raw);
        if candidate.is_dir() {
            return candidate;
        }
    }
    fallback.to_path_buf()
}

fn shell_program() -> PathBuf {
    if Path::new("/bin/bash").is_file() {
        PathBuf::from("/bin/bash")
    } else {
        PathBuf::from("/bin/sh")
    }
}

struct SpawnedPty {
    master: Arc<OwnedFd>,
    reader: File,
    writer: File,
    child: Child,
    child_pid: u32,
}

fn spawn_pty(cwd: &Path, cols: u16, rows: u16) -> Result<SpawnedPty> {
    let mut master_raw: libc::c_int = -1;
    let mut slave_raw: libc::c_int = -1;
    let mut winsize = libc::winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    let rc = unsafe {
        libc::openpty(
            &mut master_raw,
            &mut slave_raw,
            ptr::null_mut(),
            ptr::null_mut(),
            &mut winsize,
        )
    };
    if rc != 0 {
        return Err(std::io::Error::last_os_error()).context("openpty failed");
    }
    let master_fd = unsafe { OwnedFd::from_raw_fd(master_raw) };
    let slave_fd = unsafe { OwnedFd::from_raw_fd(slave_raw) };

    unsafe {
        libc::fcntl(master_fd.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC);
        libc::fcntl(slave_fd.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC);
    }

    let stdin_fd = slave_fd.try_clone().context("dup slave fd for stdin")?;
    let stdout_fd = slave_fd.try_clone().context("dup slave fd for stdout")?;
    let stderr_fd = slave_fd.try_clone().context("dup slave fd for stderr")?;

    let program = shell_program();
    let mut cmd = Command::new(&program);
    cmd.arg("-i")
        .current_dir(cwd)
        .env_remove("NO_COLOR")
        .env_remove("PY_COLORS")
        .env("TERM", "xterm-256color")
        .env("COLORTERM", "truecolor")
        .env("SHELL", &program)
        .stdin(Stdio::from(stdin_fd))
        .stdout(Stdio::from(stdout_fd))
        .stderr(Stdio::from(stderr_fd));

    // Start a fresh session and make the slave PTY our controlling terminal so
    // Ctrl+C, job control, and interactive tools (chisel, vim, gdb) work properly.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            #[allow(clippy::useless_conversion)]
            if libc::ioctl(0, libc::TIOCSCTTY.into(), 0 as libc::c_int) == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }

    let child = cmd
        .spawn()
        .with_context(|| format!("spawn interactive shell {}", program.display()))?;
    let child_pid = child.id();
    drop(slave_fd);

    let reader_fd = master_fd.try_clone().context("dup master fd for reader")?;
    let writer_fd = master_fd.try_clone().context("dup master fd for writer")?;

    Ok(SpawnedPty {
        master: Arc::new(master_fd),
        reader: File::from(reader_fd),
        writer: File::from(writer_fd),
        child,
        child_pid,
    })
}

fn resize_pty(master: &OwnedFd, cols: u16, rows: u16) {
    let winsize = libc::winsize {
        ws_row: rows.clamp(MIN_ROWS, MAX_ROWS),
        ws_col: cols.clamp(MIN_COLS, MAX_COLS),
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    #[allow(clippy::useless_conversion)]
    let rc = unsafe { libc::ioctl(master.as_raw_fd(), libc::TIOCSWINSZ.into(), &winsize) };
    if rc != 0 {
        let error = std::io::Error::last_os_error();
        warn!(%error, cols, rows, "TIOCSWINSZ failed");
    }
}

fn signal_process_group(pid: u32, sig: libc::c_int) {
    if let Ok(pgid) = libc::pid_t::try_from(pid)
        && pgid > 0
    {
        unsafe {
            libc::kill(-pgid, sig);
        }
    }
}

pub(crate) async fn open_pty(
    State(state): State<Arc<AppState>>,
    Query(query): Query<PtyQuery>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    let Some(slot_guard) = PtySlotGuard::try_acquire(&state.active_ptys) else {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({ "error": format!("at most {MAX_ACTIVE_PTYS} concurrent PTY sessions are allowed") })),
        )
            .into_response();
    };
    let cols = clamp_cols(query.cols);
    let rows = clamp_rows(query.rows);
    let cwd = resolve_cwd(query.cwd.as_deref(), &state.workspace);
    let turn_auth_guard = acquire_turn_auth(&state, &headers);

    ws.on_upgrade(move |socket| async move {
        serve_pty(socket, state, cwd, cols, rows, turn_auth_guard, slot_guard).await;
    })
}

async fn serve_pty(
    socket: WebSocket,
    state: Arc<AppState>,
    cwd: PathBuf,
    cols: u16,
    rows: u16,
    _turn_auth_guard: TurnAuthGuard,
    _slot_guard: PtySlotGuard,
) {
    let (mut ws_tx, mut ws_rx) = socket.split();
    let spawned = match spawn_pty(&cwd, cols, rows) {
        Ok(spawned) => spawned,
        Err(error) => {
            warn!(%error, cwd = %cwd.display(), "failed to spawn hand PTY");
            let payload = json!({ "type": "error", "message": format!("{error:#}") }).to_string();
            let _ = ws_tx.send(Message::Text(payload.into())).await;
            let _ = ws_tx.send(Message::Close(None)).await;
            return;
        }
    };

    let child_pid = spawned.child_pid;
    let master = spawned.master;
    let mut reader = spawned.reader;
    let mut writer = spawned.writer;
    let mut child = spawned.child;

    info!(pid = child_pid, cwd = %cwd.display(), cols, rows, "opened hand PTY session");

    let (out_tx, mut out_rx) = mpsc::channel::<Vec<u8>>(CHANNEL_CAPACITY);
    let (in_tx, mut in_rx) = mpsc::channel::<Vec<u8>>(CHANNEL_CAPACITY);
    let (exit_tx, mut exit_rx) = oneshot::channel::<i32>();

    let reader_task = tokio::task::spawn_blocking(move || {
        let mut buf = [0u8; PTY_READ_BUF_BYTES];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if out_tx.blocking_send(buf[..n].to_vec()).is_err() {
                        break;
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                // Linux raises EIO on PTY master read once all slave fds close.
                Err(err) if err.raw_os_error() == Some(libc::EIO) => break,
                Err(_) => break,
            }
        }
    });

    let writer_task = tokio::task::spawn_blocking(move || {
        while let Some(data) = in_rx.blocking_recv() {
            if writer.write_all(&data).is_err() {
                break;
            }
        }
    });

    let wait_task = tokio::task::spawn_blocking(move || {
        let code = child
            .wait()
            .ok()
            .and_then(|status| status.code())
            .unwrap_or(-1);
        let _ = exit_tx.send(code);
    });

    let mut exited = false;
    loop {
        tokio::select! {
            chunk = out_rx.recv() => {
                match chunk {
                    Some(data) => {
                        if ws_tx.send(Message::Binary(data.into())).await.is_err() {
                            break;
                        }
                    }
                    None => {
                        if let Ok(Ok(code)) =
                            tokio::time::timeout(Duration::from_millis(500), &mut exit_rx).await
                        {
                            exited = true;
                            let payload = json!({ "type": "exit", "code": code }).to_string();
                            let _ = ws_tx.send(Message::Text(payload.into())).await;
                        }
                        let _ = ws_tx.send(Message::Close(None)).await;
                        break;
                    }
                }
            }
            res = &mut exit_rx, if !exited => {
                exited = true;
                let code = res.unwrap_or(-1);
                // Drain remaining tail output briefly until PTY EOF before reporting exit.
                let deadline = tokio::time::Instant::now() + Duration::from_millis(200);
                while let Ok(Some(data)) = tokio::time::timeout_at(deadline, out_rx.recv()).await {
                    if ws_tx.send(Message::Binary(data.into())).await.is_err() {
                        break;
                    }
                }
                let payload = json!({ "type": "exit", "code": code }).to_string();
                let _ = ws_tx.send(Message::Text(payload.into())).await;
                let _ = ws_tx.send(Message::Close(None)).await;
                break;
            }
            incoming = ws_rx.next() => {
                match incoming {
                    Some(Ok(Message::Binary(data))) => {
                        if !data.is_empty() && in_tx.send(data.to_vec()).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Text(text))) => {
                        if let Ok(ctrl) = serde_json::from_str::<ClientControl>(&text) {
                            match ctrl {
                                ClientControl::Resize { cols, rows } => resize_pty(&master, cols, rows),
                                ClientControl::Auth { turn_token } => refresh_turn_token(&state, &turn_token),
                                ClientControl::Input { data } => {
                                    if !data.is_empty() && in_tx.send(data.into_bytes()).await.is_err() {
                                        break;
                                    }
                                }
                            }
                        }
                    }
                    Some(Ok(Message::Ping(payload))) => {
                        if ws_tx.send(Message::Pong(payload)).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Pong(_))) => {}
                    Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                }
            }
        }
    }

    drop(in_tx);
    drop(master);

    if !exited {
        signal_process_group(child_pid, libc::SIGHUP);
        tokio::spawn(async move {
            if tokio::time::timeout(Duration::from_millis(750), wait_task)
                .await
                .is_err()
            {
                signal_process_group(child_pid, libc::SIGKILL);
            }
        });
    } else {
        let _ = wait_task.await;
    }
    reader_task.abort();
    writer_task.abort();
    info!(pid = child_pid, exited, "closed hand PTY session");
}
