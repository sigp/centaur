//! Live-streaming background job execution for `centaur-hand`.
//!
//! `nanocode`'s built-in `ShellSessions` buffers background job output privately
//! until the agent calls `job_wait`. While a workflow is sleeping between turns,
//! `GET /job-tail` would otherwise see nothing until the next poll.
//!
//! `HandProcessExecutors` wraps `ShellSessions` and runs pipe-backed `job_start`
//! sessions through `LiveJobs`, which tees every redacted stdout/stderr chunk
//! and the exit marker into `job_tail` in real time while preserving an
//! independent per-session output buffer for `job_wait` / `job_kill`.

use std::{
    collections::HashMap,
    env,
    ffi::{OsStr, OsString},
    io,
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicI64, AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};

use nanocode_process::{NativeForeground, ShellSessions};
use nanocode_process_contracts::{
    DEFAULT_EXEC_YIELD_MS, DEFAULT_POLL_YIELD_MS, DEFAULT_WRITE_YIELD_MS, ExecCommand,
    ExecCommandResult, ForegroundExecutor, LastActivity, MAX_EXEC_YIELD_MS, MAX_POLL_YIELD_MS,
    MIN_POLL_YIELD_MS, MIN_REDACTED_SECRET_BYTES, OutputUnit, ProcessExecutors, ProcessFuture,
    REDACTED, Redactor, RunningProcess, SessionEnvironment, ShellExecutor, WriteStdin,
    effective_token_limit, redact_and_limit_in,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    runtime::Handle,
    sync::Notify,
};

#[cfg(unix)]
use std::os::{
    fd::{AsRawFd, OwnedFd},
    unix::process::{CommandExt, ExitStatusExt},
};

/// Caller tag set by `call_tool` when invoking `job_start`.
pub(crate) const HAND_JOB_START_CALLER: &str = "centaur-hand:job-start";

/// Session ID floor for `LiveJobs` so IDs stay disjoint from `ShellSessions`
/// (which starts at 1). Fits comfortably in `i32` (`WriteStdin.session_id`).
pub(crate) const LIVE_JOB_ID_START: i64 = 1_000_000;

/// Maximum bytes retained in `GET /job-tail` (matches `MAX_JOB_TAIL_OUTPUT_BYTES`).
pub(crate) const JOB_TAIL_LIMIT: usize = 32_768;

/// Cap per-job unread agent output in memory if a verbose build runs while the
/// workflow sleeps between turns.
const MAX_AGENT_OUTPUT_BYTES: usize = 2 * 1024 * 1024;

/// Maximum live/uncollected background jobs tracked concurrently.
const MAX_LIVE_JOBS: usize = 64;

/// Grace window to drain remaining pipe bytes after the shell process exits.
const DRAIN_GRACE: Duration = Duration::from_millis(500);

/// Idle flush delay for partial lines without a trailing newline.
const PARTIAL_FLUSH_DELAY: Duration = Duration::from_millis(200);

const SENSITIVE_ENV_PARTS: [&str; 11] = [
    "AUTH",
    "AUTHORIZATION",
    "COOKIE",
    "CREDENTIAL",
    "CREDENTIALS",
    "KEY",
    "PASS",
    "PASSWD",
    "PASSWORD",
    "SECRET",
    "TOKEN",
];

const NORMALIZED_ENVIRONMENT: [(&str, &str); 10] = [
    ("NO_COLOR", "1"),
    ("TERM", "dumb"),
    ("LANG", "C.UTF-8"),
    ("LC_CTYPE", "C.UTF-8"),
    ("LC_ALL", "C.UTF-8"),
    ("COLORTERM", ""),
    ("PAGER", "cat"),
    ("GIT_PAGER", "cat"),
    ("GH_PAGER", "cat"),
    ("CODEX_CI", "1"),
];

pub(crate) struct HandProcessExecutors {
    job_tail: Arc<Mutex<String>>,
    hand_token: String,
    runtime: Handle,
    live: Arc<LiveJobs>,
}

impl HandProcessExecutors {
    pub(crate) fn new(job_tail: Arc<Mutex<String>>, hand_token: String, runtime: Handle) -> Self {
        let live = Arc::new(LiveJobs::new(
            Arc::clone(&job_tail),
            hand_token.clone(),
            runtime.clone(),
        ));
        Self {
            job_tail,
            hand_token,
            runtime,
            live,
        }
    }

    pub(crate) fn live_jobs(&self) -> Arc<LiveJobs> {
        Arc::clone(&self.live)
    }
}

impl ProcessExecutors for HandProcessExecutors {
    fn shell(&self, environment: Vec<(OsString, OsString)>) -> Arc<dyn ShellExecutor> {
        let env_arc = Arc::new(environment);
        let inner = Arc::new(ShellSessions::with_environment(Arc::clone(&env_arc)));
        self.live.set_environment(env_arc);
        Arc::new(HandShellExecutor {
            inner,
            live: Arc::clone(&self.live),
            _job_tail: Arc::clone(&self.job_tail),
            _hand_token: self.hand_token.clone(),
            _runtime: self.runtime.clone(),
        })
    }

    fn foreground(&self) -> Arc<dyn ForegroundExecutor> {
        Arc::new(NativeForeground)
    }
}

struct HandShellExecutor {
    inner: Arc<ShellSessions>,
    live: Arc<LiveJobs>,
    _job_tail: Arc<Mutex<String>>,
    _hand_token: String,
    _runtime: Handle,
}

impl ShellExecutor for HandShellExecutor {
    fn execute<'a>(
        &'a self,
        command: ExecCommand,
        workspace: &'a Path,
    ) -> ProcessFuture<'a, ExecCommandResult> {
        if command.caller.as_deref() == Some(HAND_JOB_START_CALLER) && !command.tty {
            let live = Arc::clone(&self.live);
            let workspace = workspace.to_path_buf();
            return Box::pin(async move { live.start(command, &workspace).await });
        }
        self.inner.execute(command, workspace)
    }

    fn write_stdin(&self, request: WriteStdin) -> ProcessFuture<'_, ExecCommandResult> {
        if i64::from(request.session_id) >= LIVE_JOB_ID_START {
            let live = Arc::clone(&self.live);
            return Box::pin(async move { live.write_stdin(request).await });
        }
        self.inner.write_stdin(request)
    }

    fn terminate_all(&self) -> ProcessFuture<'_, ()> {
        let inner = Arc::clone(&self.inner);
        let live = Arc::clone(&self.live);
        Box::pin(async move {
            live.terminate_all();
            inner.terminate_all().await;
        })
    }

    fn terminate(&self, session_id: i64, caller: Option<String>) -> ProcessFuture<'_, ()> {
        if session_id >= LIVE_JOB_ID_START {
            let live = Arc::clone(&self.live);
            return Box::pin(async move {
                live.terminate(session_id);
            });
        }
        self.inner.terminate(session_id, caller)
    }

    fn running(&self) -> Vec<RunningProcess> {
        let mut all = self.inner.running();
        all.extend(self.live.running());
        all.sort_unstable_by_key(|process| process.session_id);
        all
    }
}

pub(crate) struct LiveJobs {
    job_tail: Arc<Mutex<String>>,
    hand_token: String,
    runtime: Handle,
    environment: Mutex<Arc<Vec<(OsString, OsString)>>>,
    next_id: AtomicI64,
    uses: AtomicU64,
    sessions: Mutex<HashMap<i64, Arc<LiveJob>>>,
}

struct LiveJob {
    id: i64,
    pgid: Option<i32>,
    command: String,
    workdir: PathBuf,
    caller: Option<String>,
    started_at: SystemTime,
    last_used: AtomicU64,
    activity: LastActivity,
    state: Mutex<LiveJobState>,
    finished: Notify,
}

struct LiveJobState {
    agent_output: String,
    exit_code: Option<i32>,
    in_call: usize,
}

impl LiveJob {
    fn push_agent_output(&self, text: &str) {
        if text.is_empty() {
            return;
        }
        self.activity.touch();
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.agent_output.push_str(text);
        if guard.agent_output.len() > MAX_AGENT_OUTPUT_BYTES {
            let cut = guard
                .agent_output
                .ceil_char_boundary(guard.agent_output.len() - MAX_AGENT_OUTPUT_BYTES);
            guard.agent_output.drain(..cut);
        }
    }

    fn take_agent_output(&self) -> (String, Option<i32>) {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (std::mem::take(&mut guard.agent_output), guard.exit_code)
    }

    fn finish(&self, code: i32) {
        {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.exit_code = Some(code);
        }
        self.finished.notify_waiters();
    }

    fn exit_code(&self) -> Option<i32> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .exit_code
    }

    fn enter_call(self: &Arc<Self>) -> CallGuard {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.in_call += 1;
        CallGuard(Arc::clone(self))
    }

    async fn wait_exit(&self) {
        loop {
            let notified = self.finished.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.exit_code().is_some() {
                return;
            }
            notified.await;
        }
    }

    fn signal_group(&self, signal: libc::c_int) {
        #[cfg(unix)]
        if let Some(pgid) = self.pgid {
            // SAFETY: pgid is a positive process group ID created by
            // Command::process_group(0); sending a signal to -pgid targets only
            // that child process group.
            unsafe {
                libc::kill(-pgid, signal);
            }
        }
        #[cfg(not(unix))]
        let _ = (self.pgid, signal);
    }
}

struct CallGuard(Arc<LiveJob>);

impl Drop for CallGuard {
    fn drop(&mut self) {
        let mut guard = self
            .0
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.in_call = guard.in_call.saturating_sub(1);
    }
}

impl LiveJobs {
    fn new(job_tail: Arc<Mutex<String>>, hand_token: String, runtime: Handle) -> Self {
        Self {
            job_tail,
            hand_token,
            runtime,
            environment: Mutex::new(Arc::new(Vec::new())),
            next_id: AtomicI64::new(LIVE_JOB_ID_START),
            uses: AtomicU64::new(0),
            sessions: Mutex::new(HashMap::new()),
        }
    }

    fn set_environment(&self, environment: Arc<Vec<(OsString, OsString)>>) {
        *self
            .environment
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = environment;
    }

    async fn start(&self, command: ExecCommand, workspace: &Path) -> ExecCommandResult {
        let started_at = Instant::now();
        let workdir = resolve_workdir(workspace, command.workdir.as_deref());
        if let Err(error) = std::fs::metadata(workdir.join(".")) {
            return ExecCommandResult::failed(
                started_at.elapsed(),
                format!("job_start failed: {error}"),
            );
        }

        let overrides: Vec<_> = {
            let env_arc = Arc::clone(
                &self
                    .environment
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner),
            );
            command
                .session
                .as_ref()
                .map(SessionEnvironment::os_variables)
                .unwrap_or_default()
                .into_iter()
                .chain(env_arc.iter().cloned())
                .collect()
        };
        let (environment, redactor) = sanitized_environment(&overrides, &self.hand_token);
        let redactor = Arc::new(redactor);

        let shell_program = shell_program();
        let script = command.script.clone();
        let spawn_dir = workdir.clone();
        // Use std::process::Command instead of tokio::process::Command so we do
        // not install a second SIGCHLD handler that conflicts with
        // nanocode-executor's own SIGCHLD handler.
        let mut cmd = Command::new(&shell_program);
        cmd.arg("-c")
            .arg(&script)
            .current_dir(&spawn_dir)
            .env_clear()
            .envs(environment)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(unix)]
        cmd.process_group(0);

        let mut child = match cmd.spawn() {
            Ok(child) => child,
            Err(error) => {
                return ExecCommandResult::failed(
                    started_at.elapsed(),
                    format!("job_start failed: {error}"),
                );
            }
        };

        let pgid = i32::try_from(child.id()).ok();
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let session_id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let session = Arc::new(LiveJob {
            id: session_id,
            pgid,
            command: command.script,
            workdir,
            caller: command.caller,
            started_at: SystemTime::now(),
            last_used: AtomicU64::new(self.uses.fetch_add(1, Ordering::Relaxed)),
            activity: LastActivity::new(),
            state: Mutex::new(LiveJobState {
                agent_output: String::new(),
                exit_code: None,
                in_call: 0,
            }),
            finished: Notify::new(),
        });

        let stdout_task = stdout.map(|pipe| {
            let session = Arc::clone(&session);
            let job_tail = Arc::clone(&self.job_tail);
            let redactor = Arc::clone(&redactor);
            spawn_pipe_drain(
                &self.runtime,
                OwnedFd::from(pipe),
                session,
                job_tail,
                redactor,
            )
        });
        let stderr_task = stderr.map(|pipe| {
            let session = Arc::clone(&session);
            let job_tail = Arc::clone(&self.job_tail);
            let redactor = Arc::clone(&redactor);
            spawn_pipe_drain(
                &self.runtime,
                OwnedFd::from(pipe),
                session,
                job_tail,
                redactor,
            )
        });

        let reaper_session = Arc::clone(&session);
        let reaper_tail = Arc::clone(&self.job_tail);
        let wait_runtime = self.runtime.clone();
        self.runtime.spawn(async move {
            let code = match wait_runtime.spawn_blocking(move || child.wait()).await {
                Ok(Ok(status)) => exit_code(status),
                Ok(Err(_)) | Err(_) => 1,
            };
            let deadline = tokio::time::Instant::now() + DRAIN_GRACE;
            for task in [stdout_task, stderr_task].into_iter().flatten() {
                let mut task = task;
                if tokio::time::timeout_at(deadline, &mut task).await.is_err() {
                    task.abort();
                }
            }
            append_job_tail_exit(&reaper_tail, code);
            reaper_session.finish(code);
        });

        self.insert(Arc::clone(&session));

        let yield_time = duration_ms(
            command.yield_time_ms,
            DEFAULT_EXEC_YIELD_MS,
            250,
            MAX_EXEC_YIELD_MS,
        );
        let _busy = session.enter_call();
        let wait_session = Arc::clone(&session);
        let _ = self
            .runtime
            .spawn(async move {
                let _ = tokio::time::timeout(yield_time, wait_session.wait_exit()).await;
            })
            .await;

        let (raw_output, exit_code) = session.take_agent_output();
        if exit_code.is_some() {
            self.remove(session_id);
        }
        format_result(
            session_id,
            raw_output,
            exit_code,
            command.max_output_tokens,
            command.output_unit,
            started_at,
        )
    }

    async fn write_stdin(&self, request: WriteStdin) -> ExecCommandResult {
        let started_at = Instant::now();
        let session_id = i64::from(request.session_id);
        let Some(session) = self.get(session_id) else {
            return ExecCommandResult::failed(
                started_at.elapsed(),
                format!(
                    "write_stdin failed: Unknown process id {}",
                    request.session_id
                ),
            );
        };

        if !request.chars.is_empty() && request.chars != "\u{3}" {
            return ExecCommandResult::failed(
                started_at.elapsed(),
                "write_stdin failed: stdin is closed for this session; rerun exec_command with tty=true to keep stdin open"
                    .to_owned(),
            );
        }

        let (default, minimum, maximum) = if request.chars.is_empty() {
            (DEFAULT_POLL_YIELD_MS, MIN_POLL_YIELD_MS, MAX_POLL_YIELD_MS)
        } else {
            (DEFAULT_WRITE_YIELD_MS, 250, MAX_EXEC_YIELD_MS)
        };
        let yield_time = duration_ms(request.yield_time_ms, default, minimum, maximum);
        let yield_time = if request.chars.is_empty() {
            request
                .min_wait_ms
                .map_or(yield_time, |min| yield_time.max(Duration::from_millis(min)))
        } else {
            yield_time
        };

        session
            .last_used
            .store(self.uses.fetch_add(1, Ordering::Relaxed), Ordering::Relaxed);
        let _busy = session.enter_call();

        if request.chars == "\u{3}" && session.exit_code().is_none() {
            session.signal_group(libc::SIGINT);
        }

        if session.exit_code().is_none() {
            let wait_session = Arc::clone(&session);
            let _ = self
                .runtime
                .spawn(async move {
                    let _ = tokio::time::timeout(yield_time, wait_session.wait_exit()).await;
                })
                .await;
        }

        let (raw_output, exit_code) = session.take_agent_output();
        if exit_code.is_some() {
            self.remove(session_id);
        }
        format_result(
            session_id,
            raw_output,
            exit_code,
            request.max_output_tokens,
            request.output_unit,
            started_at,
        )
    }

    fn running(&self) -> Vec<RunningProcess> {
        let guard = self
            .sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard
            .values()
            .filter_map(|session| {
                let state = session
                    .state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if state.exit_code.is_some() {
                    return None;
                }
                Some(RunningProcess {
                    session_id: session.id,
                    caller: session.caller.clone(),
                    command: session.command.clone(),
                    workdir: session.workdir.clone(),
                    started_at: session.started_at,
                    in_call: state.in_call > 0,
                    silent_for: session.activity.silent_for(),
                })
            })
            .collect()
    }

    fn terminate(&self, session_id: i64) {
        if let Some(session) = self.remove(session_id)
            && session.exit_code().is_none()
        {
            session.signal_group(libc::SIGTERM);
        }
    }

    pub(crate) fn terminate_all(&self) {
        let sessions: Vec<Arc<LiveJob>> = {
            let mut guard = self
                .sessions
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.drain().map(|(_, session)| session).collect()
        };
        for session in sessions {
            if session.exit_code().is_none() {
                session.signal_group(libc::SIGKILL);
            }
        }
    }

    fn get(&self, session_id: i64) -> Option<Arc<LiveJob>> {
        self.sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&session_id)
            .cloned()
    }

    fn remove(&self, session_id: i64) -> Option<Arc<LiveJob>> {
        self.sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&session_id)
    }

    fn insert(&self, session: Arc<LiveJob>) {
        let evicted = {
            let mut guard = self
                .sessions
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut evicted = None;
            if guard.len() >= MAX_LIVE_JOBS {
                let victim = guard
                    .values()
                    .filter(|candidate| {
                        candidate
                            .state
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .in_call
                            == 0
                    })
                    .min_by_key(|candidate| {
                        (
                            candidate.exit_code().is_none(),
                            candidate.last_used.load(Ordering::Relaxed),
                        )
                    })
                    .map(|candidate| candidate.id);
                if let Some(id) = victim {
                    evicted = guard.remove(&id);
                }
            }
            guard.insert(session.id, session);
            evicted
        };
        if let Some(evicted) = evicted
            && evicted.exit_code().is_none()
        {
            evicted.signal_group(libc::SIGTERM);
        }
    }
}

impl Drop for LiveJobs {
    fn drop(&mut self) {
        self.terminate_all();
    }
}

#[cfg(unix)]
fn set_nonblocking(fd: &OwnedFd) -> io::Result<()> {
    // SAFETY: valid owned file descriptor; F_GETFL/F_SETFL only toggle O_NONBLOCK.
    let flags = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFL) };
    if flags < 0 {
        return Err(io::Error::last_os_error());
    }
    let rc = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) };
    if rc < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(unix)]
fn spawn_pipe_drain(
    runtime: &Handle,
    fd: OwnedFd,
    session: Arc<LiveJob>,
    job_tail: Arc<Mutex<String>>,
    redactor: Arc<Redactor>,
) -> tokio::task::JoinHandle<()> {
    runtime.spawn(async move {
        if set_nonblocking(&fd).is_err() {
            return;
        }
        let Ok(reader) = tokio::net::unix::pipe::Receiver::from_owned_fd(fd) else {
            return;
        };
        drain_pipe(reader, session, job_tail, redactor).await;
    })
}

/// Continuously reads bytes from a job pipe, decodes UTF-8 across chunk
/// boundaries, redacts secrets, and writes to both the job's agent buffer and
/// the shared `/job-tail` ring buffer.
async fn drain_pipe<R: AsyncRead + Unpin>(
    mut reader: R,
    session: Arc<LiveJob>,
    job_tail: Arc<Mutex<String>>,
    redactor: Arc<Redactor>,
) {
    let mut filter = StreamFilter::new(redactor);
    let mut buf = [0u8; 4096];
    loop {
        if filter.has_pending() {
            match tokio::time::timeout(PARTIAL_FLUSH_DELAY, reader.read(&mut buf)).await {
                Ok(Ok(0)) | Ok(Err(_)) => break,
                Ok(Ok(n)) => {
                    let text = filter.push_bytes(&buf[..n]);
                    emit_chunk(&session, &job_tail, &text);
                }
                Err(_) => {
                    let text = filter.flush_idle();
                    emit_chunk(&session, &job_tail, &text);
                }
            }
        } else {
            match reader.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let text = filter.push_bytes(&buf[..n]);
                    emit_chunk(&session, &job_tail, &text);
                }
            }
        }
    }
    let rest = filter.finish();
    emit_chunk(&session, &job_tail, &rest);
}

fn emit_chunk(session: &LiveJob, job_tail: &Mutex<String>, text: &str) {
    if text.is_empty() {
        return;
    }
    session.push_agent_output(text);
    append_job_tail_chunk(job_tail, text);
}

pub(crate) fn append_job_tail_chunk(job_tail: &Mutex<String>, chunk: &str) {
    if chunk.is_empty() {
        return;
    }
    let mut tail = job_tail
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    tail.push_str(chunk);
    trim_job_tail(&mut tail);
}

pub(crate) fn append_job_tail_exit(job_tail: &Mutex<String>, code: i32) {
    let mut tail = job_tail
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !tail.is_empty() && !tail.ends_with('\n') {
        tail.push('\n');
    }
    tail.push_str(&format!("[exit {code}]\n"));
    trim_job_tail(&mut tail);
}

pub(crate) fn trim_job_tail(tail: &mut String) {
    if tail.len() > JOB_TAIL_LIMIT {
        let cut = tail.ceil_char_boundary(tail.len() - JOB_TAIL_LIMIT);
        tail.drain(..cut);
    }
}

/// Streaming UTF-8 decoder + cross-chunk secret redactor.
struct StreamFilter {
    redactor: Arc<Redactor>,
    max_secret_len: usize,
    secret_has_newline: bool,
    utf8_pending: Vec<u8>,
    text_pending: String,
}

impl StreamFilter {
    fn new(redactor: Arc<Redactor>) -> Self {
        let mut max_secret_len = 0;
        let mut secret_has_newline = false;
        for (form, _) in redactor.forms() {
            max_secret_len = max_secret_len.max(form.len());
            if form.contains('\n') {
                secret_has_newline = true;
            }
        }
        Self {
            redactor,
            max_secret_len,
            secret_has_newline,
            utf8_pending: Vec::new(),
            text_pending: String::new(),
        }
    }

    fn has_pending(&self) -> bool {
        !self.text_pending.is_empty()
    }

    fn push_bytes(&mut self, bytes: &[u8]) -> String {
        self.decode_utf8(bytes, false);
        self.drain_ready(false)
    }

    fn flush_idle(&mut self) -> String {
        self.drain_ready(true)
    }

    fn finish(&mut self) -> String {
        self.decode_utf8(&[], true);
        self.drain_ready(true)
    }

    fn decode_utf8(&mut self, bytes: &[u8], eof: bool) {
        self.utf8_pending.extend_from_slice(bytes);
        loop {
            match std::str::from_utf8(&self.utf8_pending) {
                Ok(valid) => {
                    self.text_pending.push_str(valid);
                    self.utf8_pending.clear();
                    break;
                }
                Err(error) => {
                    let valid_up_to = error.valid_up_to();
                    if valid_up_to > 0 {
                        // SAFETY: validated by std::str::from_utf8 above.
                        let valid = std::str::from_utf8(&self.utf8_pending[..valid_up_to]).unwrap();
                        self.text_pending.push_str(valid);
                        self.utf8_pending.drain(..valid_up_to);
                    }
                    if let Some(error_len) = error.error_len() {
                        self.text_pending.push('\u{FFFD}');
                        self.utf8_pending.drain(..error_len);
                    } else if eof {
                        if !self.utf8_pending.is_empty() {
                            self.text_pending.push('\u{FFFD}');
                            self.utf8_pending.clear();
                        }
                        break;
                    } else {
                        // Wait for more bytes to complete the trailing code point.
                        break;
                    }
                }
            }
        }
    }

    fn drain_ready(&mut self, flush_all: bool) -> String {
        if self.text_pending.is_empty() {
            return String::new();
        }
        self.redactor.text(&mut self.text_pending);
        if flush_all || self.max_secret_len <= 1 {
            return std::mem::take(&mut self.text_pending);
        }
        let holdback = self.max_secret_len - 1;
        let emit_end = if !self.secret_has_newline {
            // No secret contains '\n', so everything through the last newline
            // is complete and can be streamed immediately.
            if let Some(nl) = self.text_pending.rfind('\n') {
                let after_nl = nl + 1;
                let tail_emit = self
                    .text_pending
                    .floor_char_boundary(self.text_pending.len().saturating_sub(holdback));
                after_nl.max(tail_emit)
            } else {
                self.text_pending
                    .floor_char_boundary(self.text_pending.len().saturating_sub(holdback))
            }
        } else {
            self.text_pending
                .floor_char_boundary(self.text_pending.len().saturating_sub(holdback))
        };
        if emit_end == 0 {
            return String::new();
        }
        let remainder = self.text_pending.split_off(emit_end);
        std::mem::replace(&mut self.text_pending, remainder)
    }
}

fn format_result(
    session_id: i64,
    raw_output: String,
    exit_code: Option<i32>,
    max_output_tokens: Option<usize>,
    output_unit: OutputUnit,
    started_at: Instant,
) -> ExecCommandResult {
    let original_token_count = raw_output.len().saturating_add(3) / 4;
    let limit = effective_token_limit(max_output_tokens);
    let (output, _) = redact_and_limit_in(raw_output, &[], limit, output_unit);
    ExecCommandResult {
        error: None,
        chunk_id: None,
        wall_time_seconds: started_at.elapsed().as_secs_f64(),
        exit_code,
        session_id: exit_code.is_none().then_some(session_id),
        original_token_count: Some(original_token_count),
        output,
        time_left_seconds: None,
    }
}

fn shell_program() -> PathBuf {
    if Path::new("/bin/bash").is_file() {
        PathBuf::from("/bin/bash")
    } else {
        PathBuf::from("/bin/sh")
    }
}

fn resolve_workdir(workspace: &Path, requested: Option<&str>) -> PathBuf {
    let requested = requested.filter(|workdir| !workdir.is_empty());
    match requested.map(PathBuf::from) {
        Some(path) if path.is_absolute() => path,
        Some(path) => workspace.join(path),
        None => workspace.to_owned(),
    }
}

fn duration_ms(requested: Option<u64>, default: u64, minimum: u64, maximum: u64) -> Duration {
    let requested = requested.unwrap_or(default);
    Duration::from_millis(requested.clamp(minimum, maximum))
}

#[cfg(unix)]
fn exit_code(status: ExitStatus) -> i32 {
    status
        .code()
        .or_else(|| status.signal().map(|signal| 128_i32.saturating_add(signal)))
        .unwrap_or(1)
}

#[cfg(not(unix))]
fn exit_code(status: ExitStatus) -> i32 {
    status.code().unwrap_or(1)
}

fn sanitized_environment(
    overrides: &[(OsString, OsString)],
    hand_token: &str,
) -> (Vec<(OsString, OsString)>, Redactor) {
    let mut environment = Vec::new();
    let mut redactor = Redactor::raw(MIN_REDACTED_SECRET_BYTES);
    if hand_token.len() >= 8 {
        redactor.add(hand_token, REDACTED);
    }
    for (name, value) in env::vars_os() {
        if SessionEnvironment::controls(&name) {
            continue;
        }
        if is_sensitive_name(&name) {
            if let Some(value) = value.to_str().filter(|value| value.len() >= 8) {
                redactor.add(value, REDACTED);
            }
        } else {
            environment.push((name, value));
        }
    }
    environment.retain(|(candidate, _)| {
        NORMALIZED_ENVIRONMENT
            .iter()
            .all(|(name, _)| candidate != name)
    });
    for (name, value) in NORMALIZED_ENVIRONMENT {
        environment.push((name.into(), value.into()));
    }
    for (name, value) in overrides {
        environment.retain(|(candidate, _)| candidate != name);
        environment.push((name.clone(), value.clone()));
        if is_sensitive_name(name)
            && let Some(value) = value.to_str().filter(|value| value.len() >= 8)
        {
            redactor.add(value, REDACTED);
        }
    }
    (environment, redactor)
}

fn is_sensitive_name(name: &OsStr) -> bool {
    name.as_encoded_bytes()
        .split(|byte| *byte == b'_')
        .any(|part| {
            SENSITIVE_ENV_PARTS
                .iter()
                .any(|sensitive| part.eq_ignore_ascii_case(sensitive.as_bytes()))
        })
}

/// Returns true when the tool call is owned by `LiveJobs` (which already streams
/// stdout/stderr and the `[exit N]` marker into `job_tail` directly).
pub(crate) fn is_live_managed_job_call(name: &str, raw_body: &[u8]) -> bool {
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(raw_body) else {
        return false;
    };
    match name {
        "job_start" => !value
            .get("tty")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
        "job_wait" | "job_kill" => value
            .get("session_id")
            .and_then(serde_json::Value::as_i64)
            .is_some_and(|id| id >= LIVE_JOB_ID_START),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_filter_redacts_secret_across_chunk_boundary_and_flushes_newlines() {
        let mut redactor = Redactor::raw(MIN_REDACTED_SECRET_BYTES);
        redactor.add("super-secret-token-42", REDACTED);
        let mut filter = StreamFilter::new(Arc::new(redactor));

        assert_eq!(filter.push_bytes(b"hello\n"), "hello\n");
        // Split secret across two chunks without newline.
        assert_eq!(filter.push_bytes(b"tok=super-sec"), "");
        assert_eq!(
            filter.push_bytes(b"ret-token-42\nnext\n"),
            "tok=[REDACTED]\nnext\n"
        );
        // Split multi-byte UTF-8 character across chunks.
        let emoji = "λ".as_bytes();
        assert_eq!(filter.push_bytes(&emoji[..1]), "");
        assert_eq!(filter.push_bytes(&emoji[1..]), "");
        assert_eq!(filter.finish(), "λ");
    }

    #[test]
    fn live_managed_call_detection_matches_pipe_jobs_only() {
        assert!(is_live_managed_job_call(
            "job_start",
            br#"{"cmd":"echo hi"}"#
        ));
        assert!(is_live_managed_job_call(
            "job_start",
            br#"{"cmd":"echo hi","tty":false}"#
        ));
        assert!(!is_live_managed_job_call(
            "job_start",
            br#"{"cmd":"echo hi","tty":true}"#
        ));
        assert!(is_live_managed_job_call(
            "job_wait",
            br#"{"session_id":1000000}"#
        ));
        assert!(!is_live_managed_job_call(
            "job_wait",
            br#"{"session_id":1}"#
        ));
        assert!(is_live_managed_job_call(
            "job_kill",
            br#"{"session_id":1000005}"#
        ));
        assert!(!is_live_managed_job_call(
            "exec_command",
            br#"{"cmd":"echo hi"}"#
        ));
    }
}
