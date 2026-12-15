//! The staff gateway is independent of the operator API token used for session streams.
use std::{
    env,
    io::{self, IsTerminal, Write},
    path::{Path, PathBuf},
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
        /// Named workflow gateway configured under ~/.config/centaur/workflow-origins/<name>.
        #[arg(long, value_parser = gateway_name)]
        gateway: Option<String>,
    },
    /// Open a separate shell on a running Hand, or choose one interactively.
    Attach {
        run: Option<Uuid>,
        /// Require the original lease from a link.
        #[arg(long, requires = "run", value_parser = hand_id)]
        hand: Option<String>,
        /// Named workflow gateway configured under ~/.config/centaur/workflow-origins/<name>.
        #[arg(long, value_parser = gateway_name)]
        gateway: Option<String>,
    },
    /// List files saved by a workflow, print one inline, or download one to a new file.
    Artifacts {
        run: Uuid,
        /// Print a saved file's text contents to stdout without writing to disk (UUID or filename).
        #[arg(long, conflicts_with_all = ["download", "output"])]
        view: Option<String>,
        #[arg(long, requires = "output", conflicts_with = "view")]
        download: Option<Uuid>,
        #[arg(long, requires = "download", conflicts_with = "view")]
        output: Option<PathBuf>,
        /// Named workflow gateway configured under ~/.config/centaur/workflow-origins/<name>.
        #[arg(long, value_parser = gateway_name)]
        gateway: Option<String>,
    },
    /// Read the latest background job output. Use -f for updates.
    Logs {
        run: Uuid,
        #[arg(short, long)]
        follow: bool,
        /// Named workflow gateway configured under ~/.config/centaur/workflow-origins/<name>.
        #[arg(long, value_parser = gateway_name)]
        gateway: Option<String>,
    },
}

impl Action {
    fn gateway(&self) -> Option<&str> {
        match self {
            Self::Hands { gateway, .. }
            | Self::Attach { gateway, .. }
            | Self::Artifacts { gateway, .. }
            | Self::Logs { gateway, .. } => gateway.as_deref(),
        }
    }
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

pub(crate) fn gateway_name(s: &str) -> std::result::Result<String, String> {
    let bytes = s.as_bytes();
    let valid = !bytes.is_empty()
        && bytes.len() <= 32
        && (bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-');
    if valid {
        Ok(s.to_owned())
    } else {
        Err("Expected a gateway name matching [a-z0-9][a-z0-9-]{0,31}".into())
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GatewayUrl {
    pub(crate) bare_origin: String,
    pub(crate) runs_base_path: String,
    pub(crate) custom_prefix: bool,
}

pub(crate) struct Gateway {
    pub(super) origin: String,
    pub(super) runs_base_path: String,
    custom_prefix: bool,
    pub(super) cookie: HeaderValue,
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

pub(crate) fn parse_gateway_url(value: &str) -> Result<GatewayUrl> {
    ensure!(
        !value.is_empty()
            && !value
                .chars()
                .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '\\' | '?' | '#')),
        "Expected an HTTPS gateway URL without query, fragment, or control characters"
    );
    let rest = value
        .strip_prefix("https://")
        .ok_or_else(|| eyre!("Expected an https:// gateway URL"))?;
    let (raw_authority, raw_path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, ""),
    };
    ensure!(
        !raw_authority.is_empty() && !raw_authority.contains('@'),
        "Expected an HTTPS gateway URL without credentials"
    );
    let url = url::Url::parse(value).wrap_err("Invalid workflow gateway URL")?;
    ensure!(
        url.scheme() == "https"
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
            && url.host_str().is_some(),
        "Expected an HTTPS gateway URL without credentials, query, or fragment"
    );
    let bare_origin = url.origin().ascii_serialization();
    ensure!(
        bare_origin.starts_with("https://"),
        "Expected a valid HTTPS gateway origin"
    );
    if raw_path.is_empty() || raw_path == "/" {
        return Ok(GatewayUrl {
            bare_origin,
            runs_base_path: "/api/runs".to_owned(),
            custom_prefix: false,
        });
    }
    let trimmed = raw_path.strip_suffix('/').unwrap_or(raw_path);
    ensure!(
        trimmed.starts_with('/') && trimmed.len() > 1,
        "Invalid gateway path prefix"
    );
    for segment in trimmed[1..].split('/') {
        ensure!(
            !segment.is_empty()
                && segment != "."
                && segment != ".."
                && segment
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-')),
            "Invalid gateway path segment"
        );
    }
    let parsed_path = url.path().strip_suffix('/').unwrap_or(url.path());
    ensure!(parsed_path == trimmed, "Invalid gateway path prefix");
    Ok(GatewayUrl {
        bare_origin,
        runs_base_path: format!("{trimmed}/runs"),
        custom_prefix: true,
    })
}

fn gateway_config_path(home: &Path, gateway: Option<&str>) -> Result<PathBuf> {
    match gateway {
        None => Ok(home.join(".config/centaur/workflow-origin")),
        Some(name) => {
            let valid = gateway_name(name).map_err(|msg| eyre!(msg))?;
            Ok(home.join(".config/centaur/workflow-origins").join(valid))
        }
    }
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
    async fn new(gateway: Option<&str>) -> Result<Self> {
        let home = env::var_os("HOME").ok_or_else(|| eyre!("HOME is unset"))?;
        let config = gateway_config_path(Path::new(&home), gateway)?;
        let raw = std::fs::read_to_string(&config).wrap_err_with(|| match gateway {
            None => "Configure the workflow origin with contrib/workflow-client/install.py"
                .to_owned(),
            Some(name) => format!(
                "Configure gateway '{name}' with contrib/workflow-client/install.py --gateway {name} <url>"
            ),
        })?;
        let parsed = match gateway {
            None => GatewayUrl {
                bare_origin: origin(raw.trim())?,
                runs_base_path: "/api/runs".to_owned(),
                custom_prefix: false,
            },
            Some(_) => parse_gateway_url(raw.trim())?,
        };
        let jwt = match token(&parsed.bare_origin).await? {
            Some(token) => token,
            None => {
                eprintln!("Sign in to Centaur in your browser.");
                let status = timeout(
                    Duration::from_secs(180),
                    Command::new("cloudflared")
                        .args(["access", "login", "--quiet", "--app", &parsed.bare_origin])
                        .stdout(Stdio::null())
                        .kill_on_drop(true)
                        .status(),
                )
                .await??;
                ensure!(status.success(), "Access sign-in did not complete");
                token(&parsed.bare_origin)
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
            origin: parsed.bare_origin,
            runs_base_path: parsed.runs_base_path,
            custom_prefix: parsed.custom_prefix,
            cookie,
            http,
        })
    }
}

pub(crate) const ARTIFACT_PREVIEW_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct Artifact {
    pub id: Uuid,
    pub name: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ArtifactPreview {
    pub text: String,
    pub truncated: bool,
    pub binary: bool,
}

pub(crate) fn resolve_artifact<'a>(files: &'a [Artifact], query: &str) -> Result<&'a Artifact> {
    if let Ok(id) = Uuid::parse_str(query) {
        return files
            .iter()
            .find(|f| f.id == id)
            .ok_or_else(|| eyre!("Artifact unavailable"));
    }
    let mut matches = files.iter().filter(|f| f.name == query);
    let Some(first) = matches.next() else {
        bail!("Artifact unavailable");
    };
    ensure!(
        matches.next().is_none(),
        "Multiple artifacts share the name {}; pass an artifact UUID instead.",
        safe(query)
    );
    Ok(first)
}

impl Gateway {
    pub(crate) async fn list_artifacts(&self, run: Uuid) -> Result<Vec<Artifact>> {
        self.get(&format!("/{run}/artifacts")).await
    }

    pub(crate) async fn artifact_preview(
        &self,
        run: Uuid,
        file: &Artifact,
        max_bytes: Option<usize>,
    ) -> Result<ArtifactPreview> {
        use sha2::{Digest, Sha256};
        let mut res = self
            .http
            .get(format!(
                "{}{}/{run}/artifacts/{}",
                self.origin, self.runs_base_path, file.id
            ))
            .header(COOKIE, self.cookie.clone())
            .timeout(Duration::from_secs(120))
            .send()
            .await?;
        ensure!(res.status().as_u16() == 200, "Artifact unavailable");

        let mut buf = Vec::new();
        let mut hash = Sha256::new();
        let mut total = 0u64;
        let mut truncated = false;

        while let Some(chunk) = res.chunk().await? {
            if let Some(cap) = max_bytes {
                let remaining = cap.saturating_sub(buf.len());
                if chunk.len() > remaining {
                    buf.extend_from_slice(&chunk[..remaining]);
                    truncated = true;
                    break;
                }
            }
            total += chunk.len() as u64;
            ensure!(total <= file.size, "Unexpected artifact size");
            hash.update(&chunk);
            buf.extend_from_slice(&chunk);
        }

        if !truncated {
            ensure!(
                total == file.size && hex::encode(hash.finalize()) == file.sha256,
                "Artifact integrity check failed"
            );
        }

        if buf.contains(&0) {
            return Ok(ArtifactPreview {
                text: String::new(),
                truncated,
                binary: true,
            });
        }
        Ok(ArtifactPreview {
            text: safe(&String::from_utf8_lossy(&buf)),
            truncated,
            binary: false,
        })
    }

    async fn artifacts(
        &self,
        run: Uuid,
        view: Option<String>,
        download: Option<Uuid>,
        output: Option<PathBuf>,
    ) -> Result<()> {
        use sha2::{Digest, Sha256};
        let path = format!("/{run}/artifacts");
        let files = self.list_artifacts(run).await?;
        if let Some(query) = view {
            let file = resolve_artifact(&files, &query)?;
            let preview = self.artifact_preview(run, file, None).await?;
            ensure!(
                !preview.binary,
                "Binary artifact cannot be viewed inline; use --download instead."
            );
            print!("{}", preview.text);
            if io::stdout().is_terminal()
                && !preview.text.is_empty()
                && !preview.text.ends_with('\n')
            {
                println!();
            }
            io::stdout().flush()?;
            return Ok(());
        }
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
            .get(format!("{}{}{path}/{id}", self.origin, self.runs_base_path))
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
            .get(format!("{}{}{path}", self.origin, self.runs_base_path))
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
        if self.custom_prefix {
            return self.origin.clone();
        }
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
    if tui
        || matches!(
            action,
            Action::Attach { .. } | Action::Hands { tui: true, .. }
        )
    {
        ensure!(
            io::stdin().is_terminal() && io::stdout().is_terminal(),
            "An interactive terminal is required."
        );
    }
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let gateway = Gateway::new(action.gateway()).await?;
    match action {
        Action::Artifacts {
            run,
            view,
            download,
            output,
            ..
        } => gateway.artifacts(run, view, download, output).await?,
        Action::Hands { tui: false, .. } if !tui => {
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
        Action::Logs { run, follow, .. } => {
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
            ..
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

    #[test]
    fn gateway_flag_validates_names_across_all_workflow_subcommands() {
        let id = fixture().run_id.to_string();
        let max_name = "a".repeat(32);
        for args in [
            vec!["hands", "--gateway", "app-1"],
            vec!["hands", "--tui", "--gateway", &max_name],
            vec!["attach", "--gateway", "a"],
            vec![
                "attach",
                &id,
                "--hand",
                "hnd_0123456789ab",
                "--gateway",
                "0-gw",
            ],
            vec!["logs", &id, "-f", "--gateway", "team-gw"],
            vec!["artifacts", &id, "--gateway", "team-gw"],
        ] {
            let parsed = crate::Args::try_parse_from(std::iter::once("centaur").chain(args))
                .unwrap()
                .workflow
                .unwrap();
            assert!(parsed.gateway().is_some());
        }

        let too_long = "a".repeat(33);
        for bad in [
            "",
            "-leading",
            "Upper",
            "under_score",
            "dot.name",
            "../escape",
            "a/b",
            &too_long,
        ] {
            assert!(
                crate::Args::try_parse_from(["centaur", "hands", "--gateway", bad]).is_err(),
                "gateway name {bad:?} should be rejected"
            );
            assert!(
                gateway_config_path(Path::new("/tmp/home"), Some(bad)).is_err(),
                "config path should reject {bad:?}"
            );
        }

        assert_eq!(
            gateway_config_path(Path::new("/tmp/home"), None).unwrap(),
            PathBuf::from("/tmp/home/.config/centaur/workflow-origin")
        );
        assert_eq!(
            gateway_config_path(Path::new("/tmp/home"), Some("team-gw")).unwrap(),
            PathBuf::from("/tmp/home/.config/centaur/workflow-origins/team-gw")
        );
    }

    #[test]
    fn parse_gateway_url_accepts_clean_origins_and_prefixes_and_rejects_malicious_inputs() {
        let bare = parse_gateway_url("https://hands.example.org").unwrap();
        assert_eq!(bare.bare_origin, "https://hands.example.org");
        assert_eq!(bare.runs_base_path, "/api/runs");
        assert!(!bare.custom_prefix);

        let bare_slash = parse_gateway_url("https://hands.example.org/").unwrap();
        assert_eq!(bare_slash, bare);

        let bare_port = parse_gateway_url("https://hands.example.org:8443").unwrap();
        assert_eq!(bare_port.bare_origin, "https://hands.example.org:8443");
        assert_eq!(bare_port.runs_base_path, "/api/runs");
        assert!(!bare_port.custom_prefix);

        let prefixed = parse_gateway_url("https://app.example.org/api/hands").unwrap();
        assert_eq!(prefixed.bare_origin, "https://app.example.org");
        assert_eq!(prefixed.runs_base_path, "/api/hands/runs");
        assert!(prefixed.custom_prefix);

        let prefixed_slash = parse_gateway_url("https://app.example.org/api/hands/").unwrap();
        assert_eq!(prefixed_slash, prefixed);

        let nested = parse_gateway_url("https://app.example.org:8443/v1.0/team_hands").unwrap();
        assert_eq!(nested.bare_origin, "https://app.example.org:8443");
        assert_eq!(nested.runs_base_path, "/v1.0/team_hands/runs");
        assert!(nested.custom_prefix);

        for bad in [
            "",
            "http://app.example.org",
            "http://app.example.org/api/hands",
            "https://user@app.example.org/api/hands",
            "https://user:pass@app.example.org/api/hands",
            "https://@app.example.org/api/hands",
            "https://app.example.org/api/hands?foo=1",
            "https://app.example.org/api/hands?",
            "https://app.example.org/api/hands#frag",
            "https://app.example.org/api/hands#",
            "https://app.example.org/api/../admin",
            "https://app.example.org/api/./hands",
            "https://app.example.org/..",
            "https://app.example.org/.",
            "https://app.example.org//",
            "https://app.example.org/api//hands",
            "https://app.example.org/api/hands//",
            "https://app.example.org/api/%2e%2e/hands",
            "https://app.example.org/api\\hands",
            "https://app.example.org/api/hands\n",
            "https://app.example.org/api/hands\0",
            "https://app.example.org/api/my hands",
        ] {
            assert!(
                parse_gateway_url(bad).is_err(),
                "gateway URL {bad:?} should be rejected"
            );
        }
    }

    #[test]
    fn gateway_page_formats_root_and_custom_prefix_urls() {
        let id = fixture().run_id;
        let root = Gateway {
            origin: "https://hands.example.org".into(),
            runs_base_path: "/api/runs".into(),
            custom_prefix: false,
            cookie: HeaderValue::from_static("CF_Authorization=a.b.c"),
            http: Client::new(),
        };
        assert_eq!(
            root.page(Some(id)),
            format!("https://hands.example.org/runs/{id}")
        );
        assert_eq!(root.page(None), "https://hands.example.org");

        let custom = Gateway {
            origin: "https://app.example.org".into(),
            runs_base_path: "/api/hands/runs".into(),
            custom_prefix: true,
            cookie: HeaderValue::from_static("CF_Authorization=a.b.c"),
            http: Client::new(),
        };
        assert_eq!(custom.page(Some(id)), "https://app.example.org");
        assert_eq!(custom.page(None), "https://app.example.org");
    }

    #[test]
    fn artifacts_view_flag_and_resolution() {
        let id = fixture().run_id.to_string();
        let file_id = Uuid::from_u128(42);
        let parsed = crate::Args::try_parse_from([
            "centaur",
            "artifacts",
            &id,
            "--view",
            "logs-summary.txt",
        ])
        .unwrap();
        assert!(matches!(
            parsed.workflow,
            Some(Action::Artifacts {
                view: Some(ref name),
                download: None,
                output: None,
                ..
            }) if name == "logs-summary.txt"
        ));
        assert!(
            crate::Args::try_parse_from([
                "centaur",
                "artifacts",
                &id,
                "--view",
                "logs-summary.txt",
                "--download",
                &file_id.to_string(),
                "--output",
                "out.txt",
            ])
            .is_err()
        );

        let files = vec![
            Artifact {
                id: file_id,
                name: "logs-summary.txt".into(),
                size: 12,
                sha256: "a".repeat(64),
            },
            Artifact {
                id: Uuid::from_u128(43),
                name: "dup.txt".into(),
                size: 5,
                sha256: "b".repeat(64),
            },
            Artifact {
                id: Uuid::from_u128(44),
                name: "dup.txt".into(),
                size: 6,
                sha256: "c".repeat(64),
            },
        ];
        assert_eq!(
            resolve_artifact(&files, "logs-summary.txt").unwrap().id,
            file_id
        );
        assert_eq!(
            resolve_artifact(&files, &file_id.to_string()).unwrap().name,
            "logs-summary.txt"
        );
        assert!(resolve_artifact(&files, "missing.txt").is_err());
        assert!(resolve_artifact(&files, "dup.txt").is_err());
    }
}
