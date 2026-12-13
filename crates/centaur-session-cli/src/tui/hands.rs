//! Workflow mode shares the session TUI's input reader, terminal guard and renderer.
use std::{io, process::Command, time::Duration};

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
use crate::hands::{Gateway, Run, Target, safe};

#[derive(Default)]
struct Picker {
    runs: Vec<Run>,
    list: ListState,
    confirm: Option<Target>,
    show_logs: bool,
    output: Vec<String>,
    notice: String,
}

impl Picker {
    fn current(&self) -> Option<&Run> {
        self.runs.get(self.list.selected()?)
    }

    fn replace(&mut self, rows: Vec<Run>, keep: Option<Uuid>) {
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
            self.show_logs = false;
        }
    }

    fn move_by(&mut self, delta: isize) {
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
        self.show_logs = false;
        self.output.clear();
        self.notice.clear();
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
        f.render_stateful_widget(
            List::new(rows)
                .block(Block::bordered().title(" Workflows "))
                .highlight_symbol("▎")
                .highlight_style(
                    Style::default()
                        .fg(Color::Black)
                        .bg(Color::Green)
                        .add_modifier(Modifier::BOLD),
                ),
            left,
            &mut self.list,
        );
        let text = if let Some(r) = self.current() {
            if self.show_logs {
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
                let hint = if r.ended {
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
        let title = if self.show_logs {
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
        let prompt = if let Some(t) = &self.confirm {
            format!(
                " Open a shared shell on {}? Commands can change this run. [y/N]",
                t.hand
            )
        } else if self.notice.is_empty() {
            let output = if self.current().and_then(Run::output_target).is_some() {
                "   l output"
            } else {
                ""
            };
            let shell = if self.current().and_then(Run::target).is_some() {
                "   ↵ shell"
            } else {
                ""
            };
            format!(" ↑↓ select{output}{shell}   o web   r refresh   q quit")
        } else {
            format!(" {}   ·   r refresh   q quit", self.notice)
        };
        f.render_widget(
            Paragraph::new(prompt)
                .style(if self.confirm.is_some() {
                    Style::default().fg(Color::Yellow)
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
    ) -> Option<Option<Target>> {
        if key.code == KeyCode::Char('q')
            || (key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL))
        {
            return Some(None);
        }
        if self.confirm.is_some() {
            if key.code == KeyCode::Char('y')
                && let Some(target) = self.confirm()
            {
                return Some(Some(target));
            }
            self.confirm = None;
            return None;
        }
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => self.move_by(-1),
            KeyCode::Down | KeyCode::Char('j') => self.move_by(1),
            KeyCode::Esc if self.show_logs => {
                self.show_logs = false;
                self.output.clear();
                self.notice.clear();
            }
            KeyCode::Esc => return Some(None),
            KeyCode::Char('r') => tick.reset_immediately(),
            KeyCode::Char('o') => {
                let url = gateway.page(self.current().map(|r| r.run_id));
                if browser(&url).is_err() {
                    self.notice = url
                }
            }
            KeyCode::Char('l') | KeyCode::Enter => {
                self.notice.clear();
                if let Some(t) = self.current().and_then(Run::target) {
                    if key.code == KeyCode::Enter {
                        self.confirm = Some(t)
                    } else if self.current().and_then(Run::output_target).is_none() {
                        self.notice = "Job output is unavailable for this run.".into()
                    } else {
                        self.show_logs = !self.show_logs;
                        self.output.clear();
                        tick.reset_immediately();
                    }
                } else {
                    self.notice = "No leased Hand for your account on this run.".into()
                }
            }
            _ => {}
        }
        None
    }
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
    let mut requests = FuturesUnordered::new();
    loop {
        terminal.draw(|frame| app.render(frame))?;
        tokio::select! {
            event = input.recv() => {
                let Some(event) = event else {return Ok(None)};
                if let TerminalInput::Key(key) = event
                    && let Some(result) = app.handle(key, gateway, &mut tick) {
                    return Ok(result);
                }
            }
            _ = tick.tick(), if requests.is_empty() => {
                let target = app.current().filter(|_| app.show_logs).and_then(Run::output_target);
                requests.push(update(gateway, target));
            }
            Some(result) = requests.next(), if !requests.is_empty() => {
                let id = app.current().map(|r|r.run_id).or(previous);
                match result {
                    Ok((rows, output)) => {
                        app.notice.clear();
                        app.replace(rows, id);
                        if let Some((target,lines)) = output
                            && app.show_logs && app.current().and_then(Run::output_target) == Some(target) {
                            app.output = lines;
                        }
                    }
                    Err(_) => {
                        app.replace(vec![], None);
                        app.notice = "Couldn’t refresh. Check your sign-in.".into();
                    }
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

    #[test]
    fn selection_survives_reordering_but_never_retargets_confirmation() {
        let mut app = Picker::default();
        let id = fixture().run_id;
        app.replace(vec![fixture()], None);
        app.confirm = app.current().unwrap().target();
        app.show_logs = true;
        app.output.push("first run".into());
        let mut another = fixture();
        another.run_id = Uuid::nil();
        app.replace(vec![another, fixture()], Some(id));
        assert_eq!(app.confirm().unwrap().run, id);
        let mut replacement = fixture();
        replacement.hand = Some("hnd_bbbbbbbbbbbb".to_owned());
        app.replace(vec![replacement], Some(id));
        assert!(app.confirm().is_none() && app.output.is_empty() && !app.show_logs);
        app.replace(Vec::new(), Some(id));
        assert!(app.current().is_none());
    }

    #[test]
    fn channel_shell_clears_output_when_controls_are_revoked() {
        let mut app = Picker::default();
        app.replace(vec![fixture()], None);
        app.show_logs = true;
        app.output.push("owner output".into());
        let mut shared = fixture();
        shared.owner = false;
        shared.can_manage = true;
        app.replace(vec![shared], None);
        assert!(app.show_logs && !app.output.is_empty());
        let mut shared = fixture();
        shared.owner = false;
        app.replace(vec![shared], None);
        assert!(!app.show_logs && app.output.is_empty());
        app.confirm = app.current().and_then(Run::target);
        assert!(app.confirm().is_some());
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
