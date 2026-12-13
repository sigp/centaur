//! The staff gateway is independent of the operator API token used for session streams.
use std::{
    env,
    io::{self, IsTerminal, Write},
    path::PathBuf,
    process::Stdio,
    time::Duration,
};

use clap::Subcommand;
use eyre::{Result, WrapErr, bail, ensure, eyre};
use reqwest::{
    Client,
    header::{COOKIE, HeaderValue},
};
use serde::{Deserialize, de::DeserializeOwned};
use tokio::{
    process::Command,
    time::{sleep, timeout},
};
use uuid::Uuid;

mod shell;

#[derive(Debug, Subcommand)]
pub(crate) enum Action {
    /// List active workflows I own or can connect to. Use --tui to browse and connect.
    Hands {
        #[arg(long)]
        tui: bool,
    },
    /// Open a separate shell on a running Hand, or choose one interactively.
    Attach {
        run: Option<Uuid>,
        /// Require the original lease from a link.
        #[arg(long, requires = "run", value_parser = hand_id)]
        hand: Option<String>,
    },
    /// List files saved by a workflow or download one to a new file.
    Artifacts {
        run: Uuid,
        #[arg(long, requires = "output")]
        download: Option<Uuid>,
        #[arg(long, requires = "download")]
        output: Option<PathBuf>,
    },
    /// Read the latest background job output. Use -f for updates.
    Logs {
        run: Uuid,
        #[arg(short, long)]
        follow: bool,
    },
}

#[derive(Debug, Deserialize)]
pub(crate) struct Run {
    pub run_id: Uuid,
    pub command: String,
    pub state: String,
    pub hand: Option<String>,
    pub profile: Option<String>,
    pub phase: Option<String>,
    pub elapsed_seconds: Option<u64>,
    pub remaining_seconds: Option<u64>,
    pub turns: Option<u64>,
    pub max_turns: Option<u64>,
    pub ended: bool,
    pub owner: bool,
    #[serde(default)]
    pub can_manage: bool,
    pub attachable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Target {
    pub run: Uuid,
    pub hand: String,
}

fn hand_id(s: &str) -> std::result::Result<String, String> {
    if s.strip_prefix("hnd_").is_some_and(|h| {
        h.len() == 12
            && h.bytes()
                .all(|v| v.is_ascii_hexdigit() && !v.is_ascii_uppercase())
    }) {
        Ok(s.to_owned())
    } else {
        Err("Expected a Hand ID like hnd_abcdef123456".into())
    }
}

impl Run {
    pub fn target(&self) -> Option<Target> {
        if !self.attachable || self.ended {
            return None;
        }
        Some(Target {
            run: self.run_id,
            hand: hand_id(self.hand.as_deref()?).ok()?,
        })
    }
    pub fn controls(&self) -> bool {
        self.owner || self.can_manage
    }
    pub fn output_target(&self) -> Option<Target> {
        self.target().filter(|_| self.controls())
    }
    fn check(&self, id: Uuid, expected: Option<&str>) -> Result<Target> {
        self.target()
            .filter(|t| t.run == id && expected.is_none_or(|h| h == t.hand))
            .ok_or_else(|| eyre!("That Hand is unavailable or you do not have terminal access."))
    }
}

#[derive(Deserialize)]
struct List {
    runs: Vec<Run>,
}
#[derive(Deserialize)]
struct Detail {
    run: Run,
}
#[derive(Deserialize)]
struct Output {
    output: String,
}

pub(crate) struct Gateway {
    origin: String,
    cookie: HeaderValue,
    http: Client,
}

fn origin(value: &str) -> Result<String> {
    let url = url::Url::parse(value).wrap_err("Invalid workflow origin")?;
    ensure!(
        url.scheme() == "https" && url.origin().ascii_serialization() == value,
        "Expected a bare HTTPS origin without a path or credentials"
    );
    Ok(value.to_owned())
}

async fn token(origin: &str) -> Result<Option<String>> {
    let result = timeout(
        Duration::from_secs(30),
        Command::new("cloudflared")
            .args(["access", "token", "--app", origin])
            .kill_on_drop(true)
            .output(),
    )
    .await?
    .wrap_err("Run cloudflared access token")?;
    if !result.status.success() {
        return Ok(None);
    }
    let raw = String::from_utf8_lossy(&result.stdout);
    let jwt = raw.trim();
    let valid = jwt.split('.').count() == 3
        && jwt.split('.').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        });
    Ok(valid.then(|| jwt.to_owned()))
}

impl Gateway {
    async fn new() -> Result<Self> {
        let home = env::var_os("HOME").ok_or_else(|| eyre!("HOME is unset"))?;
        let config = PathBuf::from(home).join(".config/centaur/workflow-origin");
        let origin = origin(
            std::fs::read_to_string(config)
                .wrap_err("Configure the workflow origin with contrib/workflow-client/install.py")?
                .trim(),
        )?;
        let jwt = match token(&origin).await? {
            Some(token) => token,
            None => {
                eprintln!("Sign in to Centaur in your browser.");
                let status = timeout(
                    Duration::from_secs(180),
                    Command::new("cloudflared")
                        .args(["access", "login", "--quiet", "--app", &origin])
                        .stdout(Stdio::null())
                        .kill_on_drop(true)
                        .status(),
                )
                .await??;
                ensure!(status.success(), "Access sign-in did not complete");
                token(&origin)
                    .await?
                    .ok_or_else(|| eyre!("Access sign-in did not return a token"))?
            }
        };
        let mut cookie = HeaderValue::from_str(&format!("CF_Authorization={jwt}"))?;
        cookie.set_sensitive(true);
        let http = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(20))
            .build()?;
        Ok(Self {
            origin,
            cookie,
            http,
        })
    }

    async fn artifacts(
        &self,
        run: Uuid,
        download: Option<Uuid>,
        output: Option<PathBuf>,
    ) -> Result<()> {
        use sha2::{Digest, Sha256};
        #[derive(Deserialize)]
        struct File {
            id: Uuid,
            name: String,
            size: u64,
            sha256: String,
        }
        let path = format!("/{run}/artifacts");
        let files: Vec<File> = self.get(&path).await?;
        let (Some(id), Some(destination)) = (download, output) else {
            for file in files {
                println!(
                    "{}  {}  {} bytes  {}",
                    file.id,
                    safe(&file.name),
                    file.size,
                    file.sha256
                );
            }
            return Ok(());
        };
        let file = files
            .into_iter()
            .find(|f| f.id == id)
            .ok_or_else(|| eyre!("Artifact unavailable"))?;
        let mut res = self
            .http
            .get(format!("{}/api/runs{path}/{id}", self.origin))
            .header(COOKIE, self.cookie.clone())
            .timeout(Duration::from_secs(4 * 3600))
            .send()
            .await?;
        ensure!(res.status().as_u16() == 200, "Artifact unavailable");
        let mut tmp = tempfile::NamedTempFile::new_in(
            destination
                .parent()
                .unwrap_or_else(|| std::path::Path::new(".")),
        )?;
        let mut hash = Sha256::new();
        let mut size = 0;
        while let Some(chunk) = res.chunk().await? {
            size += chunk.len() as u64;
            ensure!(size <= file.size, "Unexpected artifact size");
            hash.update(&chunk);
            tmp.write_all(&chunk)?;
        }
        ensure!(
            size == file.size && hex::encode(hash.finalize()) == file.sha256,
            "Artifact integrity check failed"
        );
        tmp.persist_noclobber(destination)?;
        Ok(())
    }

    async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        let res = self
            .http
            .get(format!("{}/api/runs{path}", self.origin))
            .header(COOKIE, self.cookie.clone())
            .send()
            .await?;
        match res.status().as_u16() {
            200 => Ok(res.json().await?),
            301..=308 | 401 | 403 => bail!(
                "Access denied. Sign in again with cloudflared access login --app {}",
                self.origin
            ),
            status => bail!("Run or Hand unavailable (HTTP {status})."),
        }
    }

    pub async fn list(&self) -> Result<Vec<Run>> {
        Ok(self.get::<List>("").await?.runs)
    }

    async fn detail(&self, id: Uuid) -> Result<Run> {
        let run = self.get::<Detail>(&format!("/{id}")).await?.run;
        ensure!(run.run_id == id, "Workflow changed.");
        Ok(run)
    }

    pub async fn output(&self, t: &Target) -> Result<String> {
        let data: Output = self.get(&format!("/{}/output/{}", t.run, t.hand)).await?;
        Ok(safe(&data.output))
    }

    pub fn page(&self, run: Option<Uuid>) -> String {
        run.map(|r| format!("{}/runs/{r}", self.origin))
            .unwrap_or_else(|| self.origin.clone())
    }
}

// A job can print arbitrary escape sequences. Only the explicitly opened PTY is raw.
pub(crate) fn safe(value: &str) -> String {
    value.chars().filter(|&c| matches!(c,'\n'|'\t') || !(c.is_control() || matches!(c,'\u{061c}'|'\u{200b}'..='\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2060}'..='\u{206f}'|'\u{feff}'))).collect()
}

async fn logs(gateway: &Gateway, target: Target, follow: bool) -> Result<()> {
    let mut previous = String::new();
    loop {
        let output = gateway.output(&target).await?;
        if !follow && output.is_empty() {
            println!("No job output observed yet.");
        }
        if output != previous {
            match output.strip_prefix(&previous) {
                Some(delta) => print!("{delta}"),
                None => print!("\n[Output buffer changed. Showing latest snapshot.]\n{output}"),
            }
            io::stdout().flush()?;
            previous = output;
        }
        if !follow {
            return Ok(());
        }
        sleep(Duration::from_secs(10)).await;
    }
}

pub(crate) async fn run(action: Action, tui: bool) -> Result<()> {
    if tui || matches!(action, Action::Attach { .. } | Action::Hands { tui: true }) {
        ensure!(
            io::stdin().is_terminal() && io::stdout().is_terminal(),
            "An interactive terminal is required."
        );
    }
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let gateway = Gateway::new().await?;
    match action {
        Action::Artifacts {
            run,
            download,
            output,
        } => gateway.artifacts(run, download, output).await?,
        Action::Hands { tui: false } if !tui => {
            let mut found = false;
            for r in gateway
                .list()
                .await?
                .into_iter()
                .filter(|r| !r.ended && (r.controls() || r.target().is_some()))
            {
                found = true;
                println!(
                    "{:<14} {:<17} {:>4}m  {:<10} {}",
                    safe(&r.command),
                    safe(r.hand.as_deref().unwrap_or("pending")),
                    r.elapsed_seconds.unwrap_or(0) / 60,
                    safe(&r.state),
                    r.run_id
                );
            }
            if !found {
                println!("No active workflows for your account. {}", gateway.origin);
            }
        }
        Action::Logs { run, follow } => {
            let target = gateway
                .detail(run)
                .await?
                .output_target()
                .ok_or_else(|| eyre!("Job output requires a live Hand and workflow access."))?;
            logs(&gateway, target, follow).await?
        }
        Action::Attach {
            run: Some(id),
            hand,
        } => {
            let target = gateway.detail(id).await?.check(id, hand.as_deref())?;
            shell::interact(&gateway, &target).await?;
        }
        Action::Hands { .. } | Action::Attach { run: None, .. } => {
            let mut previous = None;
            while let Some(target) = crate::tui::hands::choose(&gateway, previous).await? {
                shell::interact(&gateway, &target).await?;
                previous = Some(target.run);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn fixture() -> Run {
    serde_json::from_value(serde_json::json!({
       "run_id":"123e4567-e89b-12d3-a456-426614174000", "command":"trial", "state":"running",
       "owner":true, "attachable":true, "ended":false, "hand":"hnd_0123456789ab",
    }))
    .unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn action_parser_keeps_session_attach_distinct() {
        let id = fixture().run_id.to_string();
        for args in [
            vec!["hands", "--tui"],
            vec!["--tui", "hands"],
            vec!["attach"],
            vec!["logs", &id, "-f"],
            vec!["attach", &id, "--hand", "hnd_0123456789ab"],
        ] {
            assert!(
                crate::Args::try_parse_from(std::iter::once("centaur").chain(args))
                    .unwrap()
                    .workflow
                    .is_some()
            );
        }
        let legacy = crate::Args::try_parse_from([
            "centaur",
            "--api-token",
            "sample",
            "--tui",
            "--attach",
            "--thread-key",
            "cli:test",
        ])
        .unwrap();
        assert!(legacy.workflow.is_none() && legacy.tui && legacy.attach);
        assert!(
            crate::Args::try_parse_from(["centaur", "attach", "--hand", "hnd_0123456789ab"])
                .is_err()
        );
        assert!(
            crate::Args::try_parse_from(["centaur", "attach", &id, "--hand", "hnd_../other"])
                .is_err()
        );
    }

    #[test]
    fn channel_controls_allow_output_on_the_original_live_hand() {
        let mut r = fixture();
        assert!(r.check(r.run_id, r.hand.as_deref()).is_ok());
        assert!(r.check(r.run_id, Some("hnd_ffffffffffff")).is_err());
        assert!(r.check(Uuid::nil(), None).is_err());
        assert!(r.output_target().is_some());
        r.owner = false;
        assert!(r.check(r.run_id, r.hand.as_deref()).is_ok());
        assert!(r.check(r.run_id, Some("hnd_ffffffffffff")).is_err());
        assert!(r.output_target().is_none());
        r.can_manage = true;
        assert_eq!(r.output_target(), r.target());
        assert!(r.output_target().is_some());
        r.attachable = false;
        assert!(r.output_target().is_none());
        assert!(r.target().is_none());
        r = fixture();
        r.ended = true;
        assert!(r.target().is_none());
        r = fixture();
        r.attachable = false;
        assert!(r.target().is_none());
        r = fixture();
        r.hand = Some("hnd_../other".into());
        assert!(r.target().is_none());
    }

    #[test]
    fn gateway_origin_and_untrusted_job_text() {
        assert!(origin("https://hands.example.org").is_ok());
        for value in [
            "http://hands.example.org",
            "https://x@hands.example.org",
            "https://x/path",
            "https://x?q=1",
        ] {
            assert!(origin(value).is_err())
        }
        assert_eq!(safe("line\x1b[2J\n\u{009b}\u{202e}ok"), "line[2J\nok");
    }
}
