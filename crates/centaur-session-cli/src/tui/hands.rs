//! Workflow mode shares the session TUI's input reader, terminal guard and renderer.
use std::{future::Future, io, pin::Pin, process::Command, time::Duration};

use crossterm::event::{KeyCode, KeyModifiers};
use eyre::{Result, ensure};
use ratatui::{
    Frame, Terminal,
    backend::CrosstermBackend,
    layout::{Constraint, Layout},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, List, ListItem, ListState, Paragraph, Wrap},
};
use tokio::{sync::mpsc, time};
use uuid::Uuid;

use super::{TerminalEventReader, TerminalInput, TerminalRestore, tail_lines};
use crate::hands::{ARTIFACT_PREVIEW_BYTES, Artifact, ArtifactPreview, Gateway, Run, Target, safe};

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
enum Pane {
    #[default]
    Details,
    Output,
    Artifacts,
    ArtifactView,
}

enum UiAction {
    Quit,
    Attach(Target),
    FetchArtifacts(Uuid),
    FetchPreview(Uuid, Artifact),
}

#[derive(Default)]
struct Picker {
    runs: Vec<Run>,
    list: ListState,
    confirm: Option<Target>,
    pane: Pane,
    output: Vec<String>,
    artifacts_run: Option<Uuid>,
    artifacts: Vec<Artifact>,
    artifact_list: ListState,
    artifacts_loading: bool,
    preview_id: Option<Uuid>,
    preview_name: String,
    preview_size: u64,
    preview_raw: String,
    preview_pretty: bool,
    preview_truncated: bool,
    preview_binary: bool,
    preview_scroll: usize,
    preview_loading: bool,
    notice: String,
}

impl Picker {
    fn current(&self) -> Option<&Run> {
        self.runs.get(self.list.selected()?)
    }

    fn selected_artifact(&self) -> Option<&Artifact> {
        self.artifacts.get(self.artifact_list.selected()?)
    }

    fn clear_artifacts(&mut self) {
        self.artifacts_run = None;
        self.artifacts.clear();
        self.artifact_list.select(None);
        self.artifacts_loading = false;
        self.clear_preview();
    }

    fn clear_preview(&mut self) {
        self.preview_id = None;
        self.preview_name.clear();
        self.preview_size = 0;
        self.preview_raw.clear();
        self.preview_pretty = true;
        self.preview_truncated = false;
        self.preview_binary = false;
        self.preview_scroll = 0;
        self.preview_loading = false;
    }

    fn replace(&mut self, rows: Vec<Run>, keep: Option<Uuid>) {
        let before_run = self.current().map(|r| r.run_id);
        let before = self.current().and_then(Run::target);
        let had_output = self.current().and_then(Run::output_target);
        self.runs = rows;
        let selected = self
            .runs
            .iter()
            .position(|r| Some(r.run_id) == keep)
            .or_else(|| self.runs.iter().position(|r| r.target().is_some()))
            .or_else(|| (!self.runs.is_empty()).then_some(0));
        self.list.select(selected);
        if before != self.current().and_then(Run::target) {
            self.confirm = None;
        }
        if had_output != self.current().and_then(Run::output_target) {
            self.output.clear();
            if self.pane == Pane::Output {
                self.pane = Pane::Details;
            }
        }
        let now_run = self.current().map(|r| r.run_id);
        let can_artifacts = self.current().is_some_and(|r| r.owner);
        if before_run != now_run || !can_artifacts {
            self.clear_artifacts();
            if matches!(self.pane, Pane::Artifacts | Pane::ArtifactView) {
                self.pane = Pane::Details;
            }
        }
    }

    fn set_artifacts(&mut self, run: Uuid, files: Vec<Artifact>) {
        if self.current().map(|r| r.run_id) != Some(run) {
            return;
        }
        let keep = self.selected_artifact().map(|a| a.id);
        self.artifacts_run = Some(run);
        self.artifacts = files;
        self.artifacts_loading = false;
        let selected = keep
            .and_then(|id| self.artifacts.iter().position(|a| a.id == id))
            .or_else(|| (!self.artifacts.is_empty()).then_some(0));
        self.artifact_list.select(selected);
    }

    fn set_preview(&mut self, run: Uuid, file: Artifact, preview: ArtifactPreview) {
        if self.current().map(|r| r.run_id) != Some(run) || self.preview_id != Some(file.id) {
            return;
        }
        self.preview_loading = false;
        self.preview_name = file.name;
        self.preview_size = file.size;
        self.preview_raw = preview.text;
        self.preview_truncated = preview.truncated;
        self.preview_binary = preview.binary;
        self.preview_scroll = 0;
    }

    fn move_run(&mut self, delta: isize) {
        if self.runs.is_empty() {
            return;
        }
        let next = self
            .list
            .selected()
            .unwrap_or(0)
            .saturating_add_signed(delta)
            .min(self.runs.len() - 1);
        self.list.select(Some(next));
        self.confirm = None;
        self.pane = Pane::Details;
        self.output.clear();
        self.clear_artifacts();
        self.notice.clear();
    }

    fn move_artifact(&mut self, delta: isize) {
        if self.artifacts.is_empty() {
            return;
        }
        let next = self
            .artifact_list
            .selected()
            .unwrap_or(0)
            .saturating_add_signed(delta)
            .min(self.artifacts.len() - 1);
        self.artifact_list.select(Some(next));
        self.notice.clear();
    }

    fn preview_is_json(&self) -> bool {
        self.preview_name.to_ascii_lowercase().ends_with(".json")
            && serde_json::from_str::<serde_json::Value>(&self.preview_raw).is_ok()
    }

    fn preview_lines(&self) -> Vec<String> {
        let rendered =
            if self.preview_pretty && self.preview_name.to_ascii_lowercase().ends_with(".json") {
                serde_json::from_str::<serde_json::Value>(&self.preview_raw)
                    .ok()
                    .and_then(|value| serde_json::to_string_pretty(&value).ok())
                    .unwrap_or_else(|| self.preview_raw.clone())
            } else {
                self.preview_raw.clone()
            };
        rendered.lines().map(str::to_owned).collect()
    }

    fn scroll_preview(&mut self, delta: isize) {
        let max_scroll = self.preview_lines().len().saturating_sub(1);
        self.preview_scroll = self
            .preview_scroll
            .saturating_add_signed(delta)
            .min(max_scroll);
    }

    fn confirm(&self) -> Option<Target> {
        let current = self.current()?.target()?;
        (self.confirm.as_ref() == Some(&current)).then_some(current)
    }

    fn render(&mut self, f: &mut Frame<'_>) {
        let [header, body, footer] = Layout::vertical([
            Constraint::Length(2),
            Constraint::Min(3),
            Constraint::Length(2),
        ])
        .areas(f.area());
        let green = Style::default()
            .fg(Color::Green)
            .add_modifier(Modifier::BOLD);
        let muted = Style::default().fg(Color::DarkGray);
        let yellow = Style::default().fg(Color::Yellow);
        f.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(" Centaur  /  Hands   ", green),
                Span::raw(format!(
                    "{} active  ·  {} visible",
                    self.runs.iter().filter(|r| !r.ended).count(),
                    self.runs.len()
                )),
            ])),
            header,
        );
        let [left, right] = if body.width >= 86 {
            Layout::horizontal([Constraint::Length(36), Constraint::Min(1)]).areas(body)
        } else {
            Layout::vertical([Constraint::Percentage(40), Constraint::Min(1)]).areas(body)
        };
        let rows = self.runs.iter().map(|r| {
            let glyph = if r.ended { "○" } else { "●" };
            let label = if r.owner { "you" } else { "channel" };
            ListItem::new(vec![
                Line::from(format!(
                    " {glyph} !{:<13} {}",
                    safe(&r.command),
                    safe(&r.state)
                )),
                Line::from(format!(
                    "   {:.8}  ·  {}m  ·  {label}",
                    r.run_id.to_string(),
                    r.elapsed_seconds.unwrap_or(0) / 60
                )),
            ])
        });
        let run_highlight = if matches!(self.pane, Pane::Artifacts | Pane::ArtifactView) {
            Style::default()
                .fg(Color::Green)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default()
                .fg(Color::Black)
                .bg(Color::Green)
                .add_modifier(Modifier::BOLD)
        };
        f.render_stateful_widget(
            List::new(rows)
                .block(Block::bordered().title(" Workflows "))
                .highlight_symbol("▎")
                .highlight_style(run_highlight),
            left,
            &mut self.list,
        );

        match self.pane {
            Pane::Artifacts => {
                if self.artifacts_loading && self.artifacts.is_empty() {
                    f.render_widget(
                        Paragraph::new(vec![Line::from(" Loading saved files…")])
                            .block(Block::bordered().title(" Artifacts ")),
                        right,
                    );
                } else if self.artifacts.is_empty() {
                    f.render_widget(
                        Paragraph::new(vec![Line::from(" No saved files for this run.")])
                            .block(Block::bordered().title(" Artifacts ")),
                        right,
                    );
                } else {
                    let items = self.artifacts.iter().map(|file| {
                        ListItem::new(vec![
                            Line::from(format!(" {}", safe(&file.name))),
                            Line::styled(
                                format!("   {} bytes  ·  {:.12}", file.size, file.sha256),
                                muted,
                            ),
                        ])
                    });
                    f.render_stateful_widget(
                        List::new(items)
                            .block(Block::bordered().title(format!(
                                " Artifacts ({}) · Enter to view ",
                                self.artifacts.len()
                            )))
                            .highlight_symbol("▎")
                            .highlight_style(
                                Style::default()
                                    .fg(Color::Black)
                                    .bg(Color::Green)
                                    .add_modifier(Modifier::BOLD),
                            ),
                        right,
                        &mut self.artifact_list,
                    );
                }
            }
            Pane::ArtifactView => {
                let title = format!(
                    " {} ({} bytes) ",
                    safe(&self.preview_name),
                    self.preview_size
                );
                let lines = if self.preview_loading {
                    vec![Line::from(format!(
                        " Loading {}…",
                        safe(&self.preview_name)
                    ))]
                } else if self.preview_binary {
                    vec![
                        Line::from(" Binary file cannot be previewed inline."),
                        Line::from(""),
                        Line::styled(
                            " Use `centaur artifacts <run> --download <id> --output <file>`.",
                            muted,
                        ),
                    ]
                } else {
                    let all_lines = self.preview_lines();
                    let height = right.height.saturating_sub(2) as usize;
                    let mut visible = Vec::new();
                    let body_height = if self.preview_truncated {
                        visible.push(Line::styled(
                            format!(
                                " Showing first {} MiB of {} bytes. Use --download for the full file.",
                                ARTIFACT_PREVIEW_BYTES / (1024 * 1024),
                                self.preview_size
                            ),
                            yellow,
                        ));
                        height.saturating_sub(1)
                    } else {
                        height
                    };
                    if all_lines.is_empty() {
                        visible.push(Line::styled(" (empty file)", muted));
                    } else {
                        let start = self.preview_scroll.min(all_lines.len().saturating_sub(1));
                        for line in all_lines.into_iter().skip(start).take(body_height.max(1)) {
                            visible.push(Line::from(line));
                        }
                    }
                    visible
                };
                f.render_widget(
                    Paragraph::new(lines)
                        .block(Block::bordered().title(title))
                        .wrap(Wrap { trim: false }),
                    right,
                );
            }
            Pane::Output | Pane::Details => {
                let text = if let Some(r) = self.current() {
                    if self.pane == Pane::Output {
                        if self.output.is_empty() {
                            vec![Line::from(" Waiting for job output…")]
                        } else {
                            tail_lines(&self.output, right.height.saturating_sub(2) as usize)
                        }
                    } else {
                        let mut lines = vec![
                            Line::styled(
                                format!(" !{}  ·  {}", safe(&r.command), safe(&r.state)),
                                green,
                            ),
                            Line::styled(format!(" {}", r.run_id), muted),
                            Line::from(""),
                            Line::from(format!(
                                " Hand      {}",
                                safe(r.hand.as_deref().unwrap_or("—"))
                            )),
                            Line::from(format!(
                                " Profile   {}",
                                safe(r.profile.as_deref().unwrap_or("—"))
                            )),
                            Line::from(format!(
                                " Phase     {}",
                                safe(r.phase.as_deref().unwrap_or("—"))
                            )),
                            Line::from(format!(
                                " Elapsed   {}m",
                                r.elapsed_seconds.unwrap_or(0) / 60
                            )),
                        ];
                        if let Some(left) = r.remaining_seconds {
                            lines.push(Line::from(format!(" Time left {}m", left / 60)))
                        }
                        if let Some(max) = r.max_turns {
                            lines.push(Line::from(format!(
                                " Turns     {} / {max}",
                                r.turns.unwrap_or(0)
                            )))
                        }
                        let hint = if r.ended && r.owner {
                            "Run finished. Press a to browse artifacts or see the thread."
                        } else if r.ended {
                            "Run finished. See the thread for results."
                        } else if !r.controls() && r.target().is_some() {
                            "Channel shell available. Only the starter can view job output."
                        } else if !r.controls() {
                            "No channel shell available for this run."
                        } else if r.target().is_none() {
                            "Waiting for the original Hand."
                        } else {
                            "Ctrl+] detaches the shell and keeps the run active."
                        };
                        lines.extend([Line::from(""), Line::from(format!(" {hint}"))]);
                        lines
                    }
                } else {
                    vec![
                        Line::from(" No recent workflows."),
                        Line::from(" Press o for Mattermost commands."),
                    ]
                };
                let title = if self.pane == Pane::Output {
                    " Job output · latest 32 KiB "
                } else {
                    " Run details "
                };
                f.render_widget(
                    Paragraph::new(text)
                        .block(Block::bordered().title(title))
                        .wrap(Wrap { trim: false }),
                    right,
                );
            }
        }

        let prompt = if let Some(t) = &self.confirm {
            format!(
                " Open a shared shell on {}? Commands can change this run. [y/N]",
                t.hand
            )
        } else if !self.notice.is_empty() {
            format!(" {}   ·   r refresh   q quit", self.notice)
        } else {
            match self.pane {
                Pane::Artifacts => {
                    " ↑↓ select file   ↵ view   Esc back   r refresh   o web   q quit".into()
                }
                Pane::ArtifactView => {
                    let pretty = if self.preview_is_json() {
                        if self.preview_pretty {
                            "   p raw"
                        } else {
                            "   p pretty"
                        }
                    } else {
                        ""
                    };
                    format!(
                        " ↑↓/PgUp/PgDn scroll   g/G top/bottom{pretty}   Esc files   o web   q quit"
                    )
                }
                Pane::Details | Pane::Output => {
                    let output = if self.current().and_then(Run::output_target).is_some() {
                        "   l output"
                    } else {
                        ""
                    };
                    let artifacts = if self.current().is_some_and(|r| r.owner) {
                        "   a artifacts"
                    } else {
                        ""
                    };
                    let shell = if self.current().and_then(Run::target).is_some() {
                        "   ↵ shell"
                    } else {
                        ""
                    };
                    format!(" ↑↓ select{output}{artifacts}{shell}   o web   r refresh   q quit")
                }
            }
        };
        f.render_widget(
            Paragraph::new(prompt)
                .style(if self.confirm.is_some() {
                    yellow
                } else {
                    Style::default()
                })
                .wrap(Wrap { trim: false }),
            footer,
        );
    }
}

fn browser(url: &str) -> Result<()> {
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    ensure!(
        Command::new(opener).arg(url).status()?.success(),
        "Could not open the browser"
    );
    Ok(())
}

async fn update(
    gateway: &Gateway,
    target: Option<Target>,
) -> Result<(Vec<Run>, Option<(Target, Vec<String>)>)> {
    let rows = gateway.list().await?;
    let output = if let Some(target) = target
        && rows
            .iter()
            .any(|r| r.output_target().as_ref() == Some(&target))
    {
        let lines = match gateway.output(&target).await {
            Ok(text) => text.lines().map(str::to_owned).collect(),
            Err(_) => vec![" No job output available for this Hand.".into()],
        };
        Some((target, lines))
    } else {
        None
    };
    Ok((rows, output))
}

impl Picker {
    fn handle(
        &mut self,
        key: crossterm::event::KeyEvent,
        gateway: &Gateway,
        tick: &mut time::Interval,
    ) -> Option<UiAction> {
        if key.code == KeyCode::Char('q')
            || (key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL))
        {
            return Some(UiAction::Quit);
        }
        if self.confirm.is_some() {
            if key.code == KeyCode::Char('y')
                && let Some(target) = self.confirm()
            {
                return Some(UiAction::Attach(target));
            }
            self.confirm = None;
            return None;
        }
        if key.code == KeyCode::Char('o') {
            let url = gateway.page(self.current().map(|r| r.run_id));
            if browser(&url).is_err() {
                self.notice = url;
            }
            return None;
        }

        match self.pane {
            Pane::ArtifactView => match key.code {
                KeyCode::Esc | KeyCode::Backspace => {
                    self.pane = Pane::Artifacts;
                    self.clear_preview();
                    self.notice.clear();
                }
                KeyCode::Up | KeyCode::Char('k') => self.scroll_preview(-1),
                KeyCode::Down | KeyCode::Char('j') => self.scroll_preview(1),
                KeyCode::PageUp | KeyCode::Char('u') => self.scroll_preview(-15),
                KeyCode::PageDown | KeyCode::Char('d') => self.scroll_preview(15),
                KeyCode::Home | KeyCode::Char('g') => self.preview_scroll = 0,
                KeyCode::End | KeyCode::Char('G') => {
                    self.preview_scroll = self.preview_lines().len().saturating_sub(1);
                }
                KeyCode::Char('p') if self.preview_is_json() => {
                    self.preview_pretty = !self.preview_pretty;
                    self.preview_scroll = 0;
                }
                _ => {}
            },
            Pane::Artifacts => match key.code {
                KeyCode::Esc | KeyCode::Char('a') => {
                    self.pane = Pane::Details;
                    self.notice.clear();
                }
                KeyCode::Up | KeyCode::Char('k') => self.move_artifact(-1),
                KeyCode::Down | KeyCode::Char('j') => self.move_artifact(1),
                KeyCode::Char('r') => {
                    if let Some(run) = self.current().filter(|r| r.owner).map(|r| r.run_id) {
                        self.artifacts_loading = true;
                        self.notice.clear();
                        return Some(UiAction::FetchArtifacts(run));
                    }
                }
                KeyCode::Enter => {
                    if let (Some(run), Some(file)) = (
                        self.current().filter(|r| r.owner).map(|r| r.run_id),
                        self.selected_artifact().cloned(),
                    ) {
                        self.clear_preview();
                        self.preview_id = Some(file.id);
                        self.preview_name = file.name.clone();
                        self.preview_size = file.size;
                        self.preview_loading = true;
                        self.pane = Pane::ArtifactView;
                        self.notice.clear();
                        return Some(UiAction::FetchPreview(run, file));
                    }
                }
                _ => {}
            },
            Pane::Details | Pane::Output => match key.code {
                KeyCode::Up | KeyCode::Char('k') => self.move_run(-1),
                KeyCode::Down | KeyCode::Char('j') => self.move_run(1),
                KeyCode::Esc if self.pane == Pane::Output => {
                    self.pane = Pane::Details;
                    self.output.clear();
                    self.notice.clear();
                }
                KeyCode::Esc => return Some(UiAction::Quit),
                KeyCode::Char('r') => tick.reset_immediately(),
                KeyCode::Char('a') => {
                    self.notice.clear();
                    if let Some(run) = self.current().filter(|r| r.owner).map(|r| r.run_id) {
                        self.pane = Pane::Artifacts;
                        if self.artifacts_run != Some(run) {
                            self.clear_artifacts();
                            self.artifacts_loading = true;
                        }
                        return Some(UiAction::FetchArtifacts(run));
                    } else if self.current().is_some() {
                        self.notice =
                            "Saved artifacts are only available to the run starter.".into();
                    }
                }
                KeyCode::Char('l') | KeyCode::Enter => {
                    self.notice.clear();
                    if let Some(t) = self.current().and_then(Run::target) {
                        if key.code == KeyCode::Enter {
                            self.confirm = Some(t);
                        } else if self.current().and_then(Run::output_target).is_none() {
                            self.notice = "Job output is unavailable for this run.".into();
                        } else {
                            self.pane = if self.pane == Pane::Output {
                                Pane::Details
                            } else {
                                Pane::Output
                            };
                            self.output.clear();
                            tick.reset_immediately();
                        }
                    } else {
                        self.notice = "No leased Hand for your account on this run.".into();
                    }
                }
                _ => {}
            },
        }
        None
    }
}

type RunsUpdate = (Vec<Run>, Option<(Target, Vec<String>)>);

enum FetchEvent {
    Runs(Result<RunsUpdate>),
    Artifacts(Uuid, Result<Vec<Artifact>>),
    Preview(Uuid, Artifact, Result<ArtifactPreview>),
}

pub(crate) async fn choose(gateway: &Gateway, previous: Option<Uuid>) -> Result<Option<Target>> {
    use futures_util::{StreamExt, stream::FuturesUnordered};
    let mut app = Picker {
        notice: "Loading workflows…".into(),
        ..Default::default()
    };
    let _restore = TerminalRestore::enter()?;
    let mut terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
    terminal.clear()?;
    let (tx, rx) = mpsc::channel(64);
    let _reader = TerminalEventReader::spawn(tx);
    // Drop the receiver before joining the reader, even on a full input queue.
    let mut input = rx;
    let mut tick = time::interval(Duration::from_secs(10));
    tick.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
    let mut requests: FuturesUnordered<Pin<Box<dyn Future<Output = FetchEvent> + '_>>> =
        FuturesUnordered::new();
    let mut runs_in_flight = false;
    loop {
        terminal.draw(|frame| app.render(frame))?;
        tokio::select! {
            event = input.recv() => {
                let Some(event) = event else { return Ok(None) };
                if let TerminalInput::Key(key) = event
                    && let Some(action) = app.handle(key, gateway, &mut tick) {
                    match action {
                        UiAction::Quit => return Ok(None),
                        UiAction::Attach(target) => return Ok(Some(target)),
                        UiAction::FetchArtifacts(run) => {
                            requests.push(Box::pin(async move {
                                FetchEvent::Artifacts(run, gateway.list_artifacts(run).await)
                            }));
                        }
                        UiAction::FetchPreview(run, file) => {
                            requests.push(Box::pin(async move {
                                let res = gateway
                                    .artifact_preview(run, &file, Some(ARTIFACT_PREVIEW_BYTES))
                                    .await;
                                FetchEvent::Preview(run, file, res)
                            }));
                        }
                    }
                }
            }
            _ = tick.tick(), if !runs_in_flight => {
                runs_in_flight = true;
                let target = app.current().filter(|_| app.pane == Pane::Output).and_then(Run::output_target);
                requests.push(Box::pin(async move {
                    FetchEvent::Runs(update(gateway, target).await)
                }));
            }
            Some(result) = requests.next(), if !requests.is_empty() => {
                match result {
                    FetchEvent::Runs(outcome) => {
                        runs_in_flight = false;
                        let id = app.current().map(|r| r.run_id).or(previous);
                        match outcome {
                            Ok((rows, output)) => {
                                app.notice.clear();
                                app.replace(rows, id);
                                if let Some((target, lines)) = output
                                    && app.pane == Pane::Output
                                    && app.current().and_then(Run::output_target) == Some(target)
                                {
                                    app.output = lines;
                                }
                            }
                            Err(_) => {
                                app.replace(vec![], None);
                                app.notice = "Couldn’t refresh. Check your sign-in.".into();
                            }
                        }
                    }
                    FetchEvent::Artifacts(run, outcome) => match outcome {
                        Ok(files) => app.set_artifacts(run, files),
                        Err(_) if app.current().map(|r| r.run_id) == Some(run) => {
                            app.artifacts_loading = false;
                            app.notice = "Could not load artifacts for this run.".into();
                        }
                        Err(_) => {}
                    },
                    FetchEvent::Preview(run, file, outcome) => match outcome {
                        Ok(preview) => app.set_preview(run, file, preview),
                        Err(_)
                            if app.current().map(|r| r.run_id) == Some(run)
                                && app.preview_id == Some(file.id) =>
                        {
                            app.preview_loading = false;
                            app.pane = Pane::Artifacts;
                            app.notice = "Could not load that artifact.".into();
                        }
                        Err(_) => {}
                    },
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hands::fixture;
    use ratatui::backend::TestBackend;

    fn sample_artifacts() -> Vec<Artifact> {
        vec![
            Artifact {
                id: Uuid::from_u128(1),
                name: "results.json".into(),
                size: 42,
                sha256: "a".repeat(64),
            },
            Artifact {
                id: Uuid::from_u128(2),
                name: "logs-summary.txt".into(),
                size: 100,
                sha256: "b".repeat(64),
            },
        ]
    }

    #[test]
    fn selection_survives_reordering_but_never_retargets_confirmation() {
        let mut app = Picker::default();
        let id = fixture().run_id;
        app.replace(vec![fixture()], None);
        app.confirm = app.current().unwrap().target();
        app.pane = Pane::Output;
        app.output.push("first run".into());
        let mut another = fixture();
        another.run_id = Uuid::nil();
        app.replace(vec![another, fixture()], Some(id));
        assert_eq!(app.confirm().unwrap().run, id);
        let mut replacement = fixture();
        replacement.hand = Some("hnd_bbbbbbbbbbbb".to_owned());
        app.replace(vec![replacement], Some(id));
        assert!(app.confirm().is_none() && app.output.is_empty() && app.pane == Pane::Details);
        app.replace(Vec::new(), Some(id));
        assert!(app.current().is_none());
    }

    #[test]
    fn channel_shell_clears_output_when_controls_are_revoked() {
        let mut app = Picker::default();
        app.replace(vec![fixture()], None);
        app.pane = Pane::Output;
        app.output.push("owner output".into());
        let mut shared = fixture();
        shared.owner = false;
        shared.can_manage = true;
        app.replace(vec![shared], None);
        assert!(app.pane == Pane::Output && !app.output.is_empty());
        let mut shared = fixture();
        shared.owner = false;
        app.replace(vec![shared], None);
        assert!(app.pane == Pane::Details && app.output.is_empty());
        app.confirm = app.current().and_then(Run::target);
        assert!(app.confirm().is_some());
    }

    #[test]
    fn artifacts_browse_and_inline_preview_render_and_scroll() {
        let mut app = Picker::default();
        let mut ended = fixture();
        ended.ended = true;
        ended.state = "completed".into();
        ended.hand = None;
        ended.attachable = false;
        let run_id = ended.run_id;
        app.replace(vec![ended], None);

        app.pane = Pane::Artifacts;
        app.set_artifacts(run_id, sample_artifacts());
        assert_eq!(app.selected_artifact().unwrap().name, "results.json");
        app.move_artifact(1);
        assert_eq!(app.selected_artifact().unwrap().name, "logs-summary.txt");
        app.move_artifact(-1);

        let first = app.selected_artifact().unwrap().clone();
        app.pane = Pane::ArtifactView;
        app.preview_id = Some(first.id);
        app.preview_pretty = true;
        app.set_preview(
            run_id,
            first,
            ArtifactPreview {
                text: r#"{"delta_pct":7.0,"missed":0}"#.into(),
                truncated: false,
                binary: false,
            },
        );
        assert!(app.preview_is_json());
        let pretty = app.preview_lines();
        assert!(pretty.len() >= 4);
        app.scroll_preview(2);
        assert_eq!(app.preview_scroll, 2);

        let mut terminal = Terminal::new(TestBackend::new(110, 20)).unwrap();
        terminal.draw(|f| app.render(f)).unwrap();
        let screen: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(screen.contains("results.json"));
        assert!(screen.contains("\"missed\": 0"));
    }

    #[test]
    fn narrow_and_wide_pickers_render() {
        for (cols, rows) in [(40, 12), (110, 26)] {
            let mut terminal = Terminal::new(TestBackend::new(cols, rows)).unwrap();
            let mut app = Picker::default();
            app.replace(vec![fixture()], None);
            terminal.draw(|f| app.render(f)).unwrap();
            let text = terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(|c| c.symbol())
                .collect::<String>();
            assert!(text.contains("!trial") && text.contains("Hands"));
        }
    }
}
