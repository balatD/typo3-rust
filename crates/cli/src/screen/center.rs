//! The control center: all projects with their state, and for the chosen one requests, log,
//! snapshots and checks.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use ratatui::Frame;
use ratatui::crossterm::event::{
    self, Event as Input, KeyCode, KeyEvent, KeyEventKind, KeyModifiers,
};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};
use typo3_project::Error;
use typo3_project::control::{self, Status};
use typo3_project::event::{Event, Record, State, local};
use typo3_project::projects::{self, Entry};
use typo3_project::snapshots::{self, Snapshot};
use typo3_project::update::{self, Admin};

use super::{
    FAST, Feed, Filter, Notice, SLOW, SWEEP, bold, colored, dialog, failed, header, header_height,
    help_line, keys, marked, panel, show, spinner, style,
};
use crate::doctor::{self, Check};
use crate::projects::{browse, short_path, state};
use crate::ui::{self, Color, ui};

/// Why the control center ended.
pub enum End {
    Quit,
    /// Somebody wants to create a project, which has its own questions.
    New,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum View {
    Requests,
    Log,
    Snapshots,
    Checks,
}

impl View {
    const ALL: [(Self, &str); 4] = [
        (Self::Requests, "Requests"),
        (Self::Log, "Log"),
        (Self::Snapshots, "Snapshots"),
        (Self::Checks, "Doctor"),
    ];

    fn next(self) -> Self {
        let position = Self::ALL.iter().position(|(view, _)| *view == self);
        Self::ALL[(position.unwrap_or(0) + 1) % Self::ALL.len()].0
    }
}

/// What the threads in the background report.
enum Message {
    Projects(Result<Vec<(Entry, Option<Status>)>, Error>),
    /// An event of the project whose number of selection this is.
    Event(u64, Record),
    Snapshots(u64, Result<Vec<Snapshot>, Error>),
    Checks(u64, Vec<Check>),
    Contents(u64, Contents),
    /// What an action does at the moment.
    Progress(String),
    Finished(Notice),
    /// The administrator of an instance that was created.
    Created(Admin),
}

/// A question before something happens.
#[derive(Debug, Clone, PartialEq)]
enum Question {
    Restore(String),
    Delete(String),
    Remove,
}

/// What a key wants, besides changes of the screen.
#[derive(Debug, Clone, PartialEq)]
enum Command {
    Quit,
    New,
    /// Opens the site, or starts the project.
    Enter,
    StartOrStop,
    Restart,
    Open(String),
    Snapshot,
    Restore(String),
    Delete(String),
    Remove,
    /// The chosen project or its view changed.
    Refresh,
}

struct Center {
    projects: Vec<(Entry, Option<Status>)>,
    is_loaded: bool,
    /// The name of the chosen project, as the list can change.
    chosen: String,
    view: View,
    /// The keys work in the panel at the right.
    in_panel: bool,
    feed: Feed,
    snapshots: Vec<Snapshot>,
    snapshot: usize,
    checks: Option<Vec<Check>>,
    contents: Option<Contents>,
    /// The project they belong to.
    contents_of: String,
    /// The number of requests of each running project over time.
    counts: HashMap<String, Vec<(i64, u64)>>,
    progress: Option<String>,
    notice: Option<Notice>,
    created: Option<Admin>,
    question: Option<Question>,
    has_help: bool,
    start: Instant,
}

impl Center {
    fn new() -> Self {
        Self {
            projects: Vec::new(),
            is_loaded: false,
            chosen: String::new(),
            view: View::Requests,
            in_panel: false,
            feed: Feed::new(),
            snapshots: Vec::new(),
            snapshot: 0,
            checks: None,
            contents: None,
            contents_of: String::new(),
            counts: HashMap::new(),
            progress: None,
            notice: None,
            created: None,
            question: None,
            has_help: false,
            start: Instant::now(),
        }
    }

    fn position(&self) -> usize {
        let mut entries = self.projects.iter();
        entries
            .position(|(entry, _)| entry.name == self.chosen)
            .unwrap_or(0)
    }

    fn current(&self) -> Option<&(Entry, Option<Status>)> {
        self.projects.get(self.position())
    }

    /// Takes the list. True if another project is chosen, because the last one is gone.
    fn set_projects(&mut self, projects: Vec<(Entry, Option<Status>)>) -> bool {
        let position = self.position();
        let now = now();
        self.counts
            .retain(|name, _| projects.iter().any(|(entry, _)| entry.name == *name));
        for (entry, status) in &projects {
            let Some(status) = status else {
                self.counts.remove(&entry.name);
                continue;
            };
            let counts = self.counts.entry(entry.name.clone()).or_default();
            // A restart begins with 0
            if counts
                .last()
                .is_some_and(|(_, count)| *count > status.requests)
            {
                counts.clear();
            }
            counts.retain(|(time, _)| *time >= now - 70);
            if counts
                .last()
                .is_none_or(|(_, count)| *count != status.requests)
            {
                counts.push((now, status.requests));
            }
        }
        self.projects = projects;
        self.is_loaded = true;
        if self
            .projects
            .iter()
            .any(|(entry, _)| entry.name == self.chosen)
        {
            return false;
        }
        let last = self.projects.len().saturating_sub(1);
        let next = self.projects.get(position.min(last));
        self.chosen = next
            .map(|(entry, _)| entry.name.clone())
            .unwrap_or_default();
        true
    }

    fn choose(&mut self, step: isize) -> Option<Command> {
        let last = self.projects.len().checked_sub(1)?;
        let position = self.position().saturating_add_signed(step).min(last);
        let name = self.projects[position].0.name.clone();
        if name == self.chosen {
            return None;
        }
        self.chosen = name;
        Some(Command::Refresh)
    }

    /// Moves in the panel: through the snapshots or the events.
    fn scroll(&mut self, up: isize) {
        match self.view {
            View::Requests | View::Log => self.feed.scroll(up),
            View::Snapshots => {
                let last = self.snapshots.len().saturating_sub(1);
                self.snapshot = self.snapshot.saturating_add_signed(-up).min(last);
            }
            View::Checks => {}
        }
    }

    fn show_view(&mut self, view: View) -> Option<Command> {
        self.view = view;
        self.feed.back = 0;
        self.in_panel &= view != View::Checks;
        Some(Command::Refresh)
    }

    fn key(&mut self, key: KeyEvent) -> Option<Command> {
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            return Some(Command::Quit);
        }
        self.notice = None;
        if self.created.is_some() || self.has_help {
            // A password must not vanish with any key
            if self.has_help || matches!(key.code, KeyCode::Enter | KeyCode::Esc) {
                self.created = None;
            }
            self.has_help = false;
            return None;
        }
        if let Some(question) = self.question.take() {
            return match (key.code, question) {
                (KeyCode::Char('y') | KeyCode::Enter, Question::Restore(name)) => {
                    Some(Command::Restore(name))
                }
                (KeyCode::Char('y'), Question::Delete(name)) => Some(Command::Delete(name)),
                (KeyCode::Char('y'), Question::Remove) => Some(Command::Remove),
                _ => None,
            };
        }
        let is_idle = self.progress.is_none();
        let snapshot = self
            .snapshots
            .get(self.snapshot)
            .map(|snapshot| snapshot.name.clone());
        let in_snapshots = self.view == View::Snapshots && self.in_panel;
        match key.code {
            KeyCode::Char('q') => return Some(Command::Quit),
            KeyCode::Esc => self.in_panel = false,
            KeyCode::Char('?') | KeyCode::Char('h') => self.has_help = true,
            KeyCode::Char('n') if is_idle => return Some(Command::New),
            KeyCode::Tab => return self.show_view(self.view.next()),
            KeyCode::Char(number @ '1'..='4') => {
                return self.show_view(View::ALL[number as usize - '1' as usize].0);
            }
            KeyCode::Right => self.in_panel = self.view != View::Checks,
            KeyCode::Left => self.in_panel = false,
            KeyCode::Up | KeyCode::Char('k') if self.in_panel => self.scroll(1),
            KeyCode::Down | KeyCode::Char('j') if self.in_panel => self.scroll(-1),
            KeyCode::Up | KeyCode::Char('k') => return self.choose(-1),
            KeyCode::Down | KeyCode::Char('j') => return self.choose(1),
            KeyCode::PageUp => self.scroll(10),
            KeyCode::PageDown => self.scroll(-10),
            KeyCode::End => self.feed.back = 0,
            // The rest needs a project
            _ if self.projects.is_empty() => {}
            KeyCode::Char('o') => {
                return self.current().map(|(entry, _)| Command::Open(entry.url()));
            }
            KeyCode::Char('b') => {
                return self
                    .current()
                    .map(|(entry, _)| Command::Open(entry.backend()));
            }
            _ if !is_idle => {
                self.notice = Some(Notice {
                    text: "One moment, the last action is not finished".into(),
                    color: Color::Warning,
                });
            }
            KeyCode::Enter if in_snapshots => {
                self.question = snapshot.map(Question::Restore);
            }
            KeyCode::Char('d') | KeyCode::Delete if in_snapshots => {
                self.question = snapshot.map(Question::Delete);
            }
            KeyCode::Enter => return Some(Command::Enter),
            KeyCode::Char(' ') => return Some(Command::StartOrStop),
            KeyCode::Char('r') => return Some(Command::Restart),
            KeyCode::Char('s') => return Some(Command::Snapshot),
            KeyCode::Char('x') => self.question = Some(Question::Remove),
            _ => {}
        }
        None
    }

    fn receive(&mut self, message: Message, selection: u64) -> Option<Command> {
        match message {
            Message::Projects(Ok(projects)) => {
                let before = self.current().map(|(_, status)| status.is_some());
                let is_other = self.set_projects(projects);
                let now = self.current().map(|(_, status)| status.is_some());
                return (is_other || before != now).then_some(Command::Refresh);
            }
            Message::Projects(Err(error)) => {
                self.is_loaded = true;
                self.notice = Some(Notice::error(&error));
            }
            Message::Event(number, record) if number == selection => self.feed.add(record),
            Message::Snapshots(number, Ok(snapshots)) if number == selection => {
                self.snapshot = self.snapshot.min(snapshots.len().saturating_sub(1));
                self.snapshots = snapshots;
            }
            Message::Checks(number, checks) if number == selection => self.checks = Some(checks),
            Message::Contents(number, contents) if number == selection => {
                self.contents = Some(contents);
            }
            Message::Progress(text) => self.progress = Some(text),
            Message::Finished(notice) => {
                self.progress = None;
                self.notice = Some(notice);
                return Some(Command::Refresh);
            }
            Message::Created(admin) => self.created = Some(admin),
            _ => {}
        }
        None
    }

    fn is_moving(&self) -> bool {
        let is_changing = |status: &Option<Status>| {
            let state = status.as_ref().map(|status| status.state);
            matches!(state, Some(State::Starting | State::Building))
        };
        self.progress.is_some()
            || self.start.elapsed() < SWEEP
            || self.projects.iter().any(|(_, status)| is_changing(status))
    }

    fn draw(&mut self, frame: &mut Frame) {
        let area = frame.area();
        let [top, _, body, notice, bottom] = Layout::vertical([
            Constraint::Length(header_height(area)),
            Constraint::Length(u16::from(area.height >= 20)),
            Constraint::Min(1),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .areas(area);
        let running = self
            .projects
            .iter()
            .filter(|(_, status)| status.is_some())
            .count();
        let count = match self.projects.len() {
            1 => "1 project".to_string(),
            count => format!("{count} projects"),
        };
        let right = vec![Line::from(vec![
            Span::raw(count),
            colored(Color::Muted, " · "),
            colored(
                if running > 0 {
                    Color::Good
                } else {
                    Color::Muted
                },
                format!("{running} running"),
            ),
        ])];
        header(frame, top, self.start, right);
        if self.projects.is_empty() {
            self.draw_welcome(frame, body);
        } else {
            let (list, details) = self.split(body);
            self.draw_list(frame, list);
            self.draw_details(frame, details);
        }
        if let Some(text) = &self.progress {
            let mut line = vec![colored(
                Color::Orange,
                format!("  {} ", spinner(self.start)),
            )];
            line.extend(marked(text));
            frame.render_widget(Line::from(line), notice);
        } else if let Some(text) = &self.notice {
            frame.render_widget(text.line(), notice);
        }
        self.draw_keys(frame, bottom);
        self.draw_windows(frame);
    }

    /// The list next to the details, or above them on a narrow screen.
    fn split(&self, area: Rect) -> (Rect, Rect) {
        let rows = self.projects.len() as u16 + 2;
        if area.width >= 80 {
            let widest = self
                .projects
                .iter()
                .map(|(entry, _)| entry.name.chars().count())
                .max();
            let width = (widest.unwrap_or(0) as u16 + 28).clamp(26, (area.width / 3 + 4).max(26));
            let [list, details] =
                Layout::horizontal([Constraint::Length(width), Constraint::Min(1)]).areas(area);
            return (list, details);
        }
        let height = rows.clamp(3, (area.height / 3).max(3));
        let [list, details] =
            Layout::vertical([Constraint::Length(height), Constraint::Min(1)]).areas(area);
        (list, details)
    }

    fn draw_welcome(&self, frame: &mut Frame, area: Rect) {
        let lines = match self.is_loaded {
            false => vec![],
            true => vec![
                Line::raw(""),
                Line::styled("  No projects yet", bold(Color::Orange)),
                Line::raw(""),
                Line::from(
                    [
                        vec![Span::raw("  ")],
                        marked("Press `n` to create the first one."),
                    ]
                    .concat(),
                ),
                Line::from(
                    [
                        vec![Span::raw("  ")],
                        marked(
                            "`typo3-rust add` in a directory puts an existing project on the list.",
                        ),
                    ]
                    .concat(),
                ),
            ],
        };
        frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), area);
    }

    fn draw_list(&self, frame: &mut Frame, area: Rect) {
        let block = panel("Projects", !self.in_panel);
        let inner = block.inner(area);
        frame.render_widget(block, area);
        let height = usize::from(inner.height).max(1);
        let position = self.position();
        let first = (position + 1).saturating_sub(height);
        let width = usize::from(inner.width);
        let lines = self.projects.iter().enumerate().skip(first).take(height);
        let lines = lines.map(|(index, (entry, status))| {
            let (word, symbol, color) = state(entry, status.as_ref());
            let is_changing = ["starting", "building"].contains(&word);
            let symbol = if is_changing {
                spinner(self.start)
            } else {
                symbol
            };
            let right = match word {
                "running" => format!(":{}", entry.port),
                word => word.to_string(),
            };
            let bars = match self.counts.get(&entry.name) {
                Some(counts) if width >= 30 => super::bars::<8>(counts, now()),
                _ => Vec::new(),
            };
            let taken = right.chars().count() + bars.len() + 4;
            let room = width.saturating_sub(taken).max(1);
            let name = ui::clipped(&entry.name, room);
            let look = match index == position {
                true => bold(Color::Highlight),
                false => Style::new(),
            };
            let left = vec![
                colored(Color::Orange, if index == position { "▌" } else { " " }),
                colored(color, format!("{symbol} ")),
                Span::styled(format!("{name:<room$}"), look),
            ];
            let right = vec![
                Span::raw(" "),
                colored(
                    if word == "running" {
                        Color::Good
                    } else {
                        Color::Muted
                    },
                    right,
                ),
            ];
            Line::from([left, bars, right].concat())
        });
        frame.render_widget(Paragraph::new(lines.collect::<Vec<_>>()), inner);
    }

    fn draw_details(&mut self, frame: &mut Frame, area: Rect) {
        let Some((entry, status)) = self.current().cloned() else {
            return;
        };
        let block = panel(&entry.name, self.in_panel);
        let inner = block.inner(area);
        frame.render_widget(block, area);
        let mut facts = facts(&entry, status.as_ref(), inner.width);
        if let (Some(requests), Some(counts)) = (facts.last_mut(), self.counts.get(&entry.name)) {
            requests.push_span(Span::raw("  "));
            requests.spans.extend(super::bars::<20>(counts, now()));
        }
        if let Some(contents) = self.contents.as_ref().filter(|_| inner.height >= 16) {
            facts.extend(contents.lines(inner.width));
        }
        // The addresses matter most on a small screen
        let height = match inner.height {
            0..6 => 1,
            6..12 => 3,
            _ => facts.len() as u16 + 1,
        };
        let [top, tabs, body] = Layout::vertical([
            Constraint::Length(height),
            Constraint::Length(if inner.height < 12 { 1 } else { 2 }),
            Constraint::Min(0),
        ])
        .areas(inner);
        frame.render_widget(Paragraph::new(facts), top);
        let mut spans = Vec::new();
        for (index, (view, name)) in View::ALL.iter().enumerate() {
            let look = match *view == self.view {
                true => bold(Color::Orange).add_modifier(Modifier::UNDERLINED),
                false => style(Color::Muted),
            };
            spans.push(colored(Color::Muted, format!("{} ", index + 1)));
            spans.push(Span::styled(name.to_string(), look));
            spans.push(Span::raw("   "));
        }
        frame.render_widget(Line::from(spans), tabs);
        let is_running = status.is_some();
        let empty = match is_running {
            true => "Waiting for requests. Press o to open the site.",
            false => "The project does not run. Press Enter to start it.",
        };
        match self.view {
            View::Requests => self.feed.render(frame, body, Filter::Requests, empty),
            View::Log => self.feed.render(frame, body, Filter::All, empty),
            View::Snapshots => self.draw_snapshots(frame, body),
            View::Checks => self.draw_checks(frame, body),
        }
    }

    fn draw_snapshots(&self, frame: &mut Frame, area: Rect) {
        if self.snapshots.is_empty() {
            let text = "There are no snapshots yet. Press s to save database, settings and files.";
            let text = Paragraph::new(text).style(style(Color::Muted));
            frame.render_widget(text.wrap(Wrap { trim: true }), area);
            return;
        }
        let height = usize::from(area.height).max(1);
        let first = (self.snapshot + 1).saturating_sub(height);
        let names = self
            .snapshots
            .iter()
            .map(|snapshot| snapshot.label().chars().count())
            .max();
        let names = names
            .unwrap_or(0)
            .min(usize::from(area.width).saturating_sub(30).max(8));
        let lines = self.snapshots.iter().enumerate().skip(first).take(height);
        let lines = lines.map(|(index, snapshot)| {
            let is_chosen = self.in_panel && index == self.snapshot;
            let look = if is_chosen {
                bold(Color::Highlight)
            } else {
                Style::new()
            };
            Line::from(vec![
                colored(Color::Orange, if is_chosen { "▌" } else { " " }),
                Span::styled(
                    format!("{:<names$}", ui::clipped(snapshot.label(), names)),
                    look,
                ),
                Span::raw(local(snapshot.created, "  %Y-%m-%d %H:%M")),
                Span::raw(format!("{:>9}", crate::snapshot::size(snapshot.size))),
                colored(
                    Color::Muted,
                    format!("  {}", snapshot.reason.as_deref().unwrap_or_default()),
                ),
            ])
        });
        frame.render_widget(Paragraph::new(lines.collect::<Vec<_>>()), area);
    }

    fn draw_checks(&self, frame: &mut Frame, area: Rect) {
        let Some(checks) = &self.checks else {
            let line = vec![
                colored(Color::Orange, format!("{} ", spinner(self.start))),
                colored(Color::Muted, "Checking"),
            ];
            return frame.render_widget(Line::from(line), area);
        };
        let mut lines = Vec::new();
        for check in checks {
            let (symbol, color) = doctor::look(check.verdict);
            let start = vec![
                colored(color, format!("{symbol} ")),
                Span::raw(format!("{:<12}", check.name)),
            ];
            lines.extend(super::paragraph(start, &check.text, area.width));
            if let Some(next) = &check.next {
                let start = vec![
                    Span::raw(" ".repeat(14)),
                    colored(Color::Orange, format!("{} ", ui::NEXT)),
                ];
                lines.extend(super::paragraph(start, next, area.width));
            }
        }
        frame.render_widget(Paragraph::new(lines), area);
    }

    fn draw_keys(&self, frame: &mut Frame, area: Rect) {
        let is_running = self.current().is_some_and(|(_, status)| status.is_some());
        let all: &[(&str, &str)] = if self.projects.is_empty() {
            &[("n", "new project"), ("?", "help"), ("q", "quit")]
        } else if self.in_panel && self.view == View::Snapshots {
            &[
                ("⏎", "restore"),
                ("d", "delete"),
                ("s", "new snapshot"),
                ("←", "projects"),
                ("?", "help"),
                ("q", "quit"),
            ]
        } else {
            &[
                ("⏎", if is_running { "open" } else { "start" }),
                ("space", if is_running { "stop" } else { "start" }),
                ("b", "backend"),
                ("s", "snapshot"),
                ("⇥", "view"),
                ("n", "new"),
                ("r", "restart"),
                ("x", "remove"),
                ("?", "help"),
                ("q", "quit"),
            ]
        };
        keys(frame, area, all);
    }

    fn draw_windows(&self, frame: &mut Frame) {
        if let Some(admin) = &self.created {
            let lines = vec![
                Line::raw("The site is new. This is its administrator:"),
                Line::raw(""),
                Line::from(vec![
                    Span::raw("User      "),
                    Span::styled(admin.user.clone(), bold(Color::Highlight)),
                ]),
                Line::from(vec![
                    Span::raw("Password  "),
                    Span::styled(admin.password.clone(), bold(Color::Highlight)),
                ]),
                Line::raw(""),
                Line::styled(
                    "It is shown only now. Enter closes this window.",
                    style(Color::Muted),
                ),
            ];
            return dialog(frame, "Login", lines);
        }
        if let Some(question) = &self.question {
            let (title, texts, keys) = match question {
                Question::Restore(name) => (
                    "Restore",
                    vec![
                        format!("Replace the site by the snapshot `{name}`?"),
                        "The present state is saved before.".into(),
                    ],
                    "y or Enter: restore    any other key: cancel",
                ),
                Question::Delete(name) => (
                    "Delete",
                    vec![format!(
                        "Delete the snapshot `{name}`? It cannot be brought back."
                    )],
                    "y: delete    any other key: cancel",
                ),
                Question::Remove => (
                    "Remove",
                    vec![
                        format!("Take `{}` off the list?", self.chosen),
                        "A running project is stopped. All files stay.".into(),
                    ],
                    "y: remove    any other key: cancel",
                ),
            };
            let mut lines: Vec<Line> = texts.iter().map(|text| Line::from(marked(text))).collect();
            lines.push(Line::raw(""));
            lines.push(Line::styled(keys, style(Color::Muted)));
            return dialog(frame, title, lines);
        }
        if self.has_help {
            let lines = vec![
                help_line("↑ ↓", "choose a project"),
                help_line("⏎", "open its site, or start it"),
                help_line("space", "start or stop it"),
                help_line("r", "restart it"),
                help_line(
                    "o  b",
                    "start it if needed, then open the site or the backend",
                ),
                help_line("s", "save a snapshot of database, settings and files"),
                help_line("⇥  1-4", "requests, log, snapshots, doctor"),
                help_line("→  ←", "into the view at the right and back"),
                help_line("⏎  d", "in the snapshots: restore, delete"),
                help_line("n", "create a project"),
                help_line("x", "take a project off the list, its files stay"),
                help_line("q", "quit; running projects keep running"),
            ];
            dialog(frame, "Keys", lines);
        }
    }
}

fn now() -> i64 {
    let state = State::Running;
    Record::now(Event::State { state }).time
}

/// What a site has.
struct Contents {
    pages: i64,
    elements: i64,
    /// Own extensions.
    extensions: usize,
    /// The size of the database in bytes.
    database: u64,
    snapshot: Option<Snapshot>,
}

impl Contents {
    fn read(entry: &Entry) -> Result<Self, Error> {
        let project = entry.open()?;
        project.check_exists()?;
        let connection = update::open(&project.instance)?;
        let count = |table: &str| {
            let sql = format!("SELECT COUNT(*) AS number FROM {table} WHERE deleted = 0");
            let rows = connection.fetch_all(&sql, &[]);
            let rows = rows.map_err(update::database_error)?;
            Ok::<_, Error>(rows.first().map_or(0, |row| row["number"].as_int()))
        };
        let database = project.instance.join(update::DATABASE);
        Ok(Self {
            pages: count("pages")?,
            elements: count("tt_content")?,
            extensions: project.packages.len(),
            database: database.metadata().map_or(0, |data| data.len()),
            snapshot: snapshots::list(&project)?.into_iter().next(),
        })
    }

    fn lines(&self, width: u16) -> [Line<'static>; 2] {
        let count = |number: i64, one: &str, many: &str| match number {
            1 => format!("1 {one}"),
            number => format!("{number} {many}"),
        };
        let mut parts = vec![
            count(self.pages, "page", "pages"),
            count(self.elements, "content element", "content elements"),
            crate::snapshot::size(self.database),
        ];
        if self.extensions > 0 {
            parts.push(count(
                self.extensions as i64,
                "own extension",
                "own extensions",
            ));
        }
        // Whole parts, as many as fit
        let mut text = parts.remove(0);
        for part in parts {
            if text.chars().count() + part.len() + 3 + 11 <= usize::from(width) {
                text += &format!(" · {part}");
            }
        }
        let snapshot = match &self.snapshot {
            Some(snapshot) => vec![
                Span::raw(snapshot.label().to_string()),
                colored(
                    Color::Muted,
                    format!(", {} ago", ago(now() - snapshot.created)),
                ),
            ],
            None => vec![colored(Color::Muted, "none yet, s saves one")],
        };
        [
            fact("Content", vec![Span::raw(text)]),
            fact("Snapshot", snapshot),
        ]
    }
}

fn fact(name: &str, value: Vec<Span<'static>>) -> Line<'static> {
    let name = colored(Color::Muted, format!("{name:<11}"));
    Line::from([vec![name], value].concat())
}

/// What is known about a project, the most important first.
fn facts(entry: &Entry, status: Option<&Status>, width: u16) -> Vec<Line<'static>> {
    let url = |url: String| match status {
        Some(_) => colored(Color::Highlight, url),
        None => colored(Color::Muted, url),
    };
    let (word, symbol, color) = state(entry, status);
    let mut now = vec![colored(color, format!("{symbol} {word}"))];
    if let Some(status) = status.filter(|status| status.started > 0) {
        let place = if status.is_dev { " in a terminal" } else { "" };
        let since = Record::now(Event::State {
            state: status.state,
        })
        .time
            - status.started;
        now.push(Span::raw(format!(" for {}{place}", ago(since))));
    }
    let mut facts = vec![
        fact("State", now),
        fact("Site", vec![url(entry.url())]),
        fact("Backend", vec![url(entry.backend())]),
        fact(
            "Directory",
            vec![Span::raw(ui::shortened(
                &short_path(&entry.directory),
                usize::from(width).saturating_sub(11),
            ))],
        ),
    ];
    let requests = match status {
        Some(status) if status.errors > 0 => vec![
            Span::raw(format!("{}, ", status.requests)),
            colored(Color::Bad, format!("{} failed", status.errors)),
        ],
        Some(status) => vec![Span::raw(status.requests.to_string())],
        None => vec![colored(Color::Muted, "–")],
    };
    facts.push(fact("Requests", requests));
    facts
}

/// "3 min"
fn ago(seconds: i64) -> String {
    match seconds {
        ..60 => format!("{} s", seconds.max(0)),
        60..3600 => format!("{} min", seconds / 60),
        3600..86_400 => format!("{} h {} min", seconds / 3600, seconds % 3600 / 60),
        _ => format!("{} days", seconds / 86_400),
    }
}

/// The work in the background: the state of the projects, the view of the chosen one, actions.
struct Work {
    messages: Sender<Message>,
    /// The number of the last selection. Threads for an older one end.
    selection: Arc<AtomicU64>,
}

impl Work {
    fn watch_projects(&self) {
        let messages = self.messages.clone();
        std::thread::spawn(move || {
            loop {
                let projects = projects::list().and_then(|entries| {
                    let status = |entry: Entry| {
                        let status = control::status(&entry.name)?;
                        Ok((entry, status))
                    };
                    entries.into_iter().map(status).collect()
                });
                if messages.send(Message::Projects(projects)).is_err() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(400));
            }
        });
    }

    /// Loads what the view of the chosen project shows.
    fn refresh(&self, center: &mut Center) {
        let number = self.selection.fetch_add(1, Ordering::SeqCst) + 1;
        center.feed.records.clear();
        center.checks = None;
        if center.contents_of != center.chosen {
            center.contents = None;
            center.contents_of = center.chosen.clone();
        }
        let Some((entry, status)) = center.current().cloned() else {
            return;
        };
        let (messages, selection) = (self.messages.clone(), self.selection.clone());
        let (of, sender) = (entry.clone(), self.messages.clone());
        std::thread::spawn(move || {
            if let Ok(contents) = Contents::read(&of) {
                let _ = sender.send(Message::Contents(number, contents));
            }
        });
        match center.view {
            View::Requests | View::Log if status.is_some() => std::thread::spawn(move || {
                let Ok(Some(events)) = control::events(&entry.name) else {
                    return;
                };
                for record in events {
                    if selection.load(Ordering::SeqCst) != number {
                        return;
                    }
                    if let Some(record) = record
                        && messages.send(Message::Event(number, record)).is_err()
                    {
                        return;
                    }
                }
            }),
            View::Requests | View::Log => return,
            View::Snapshots => std::thread::spawn(move || {
                let snapshots = entry.open().and_then(|project| snapshots::list(&project));
                let _ = messages.send(Message::Snapshots(number, snapshots));
            }),
            View::Checks => std::thread::spawn(move || {
                let checks = match entry.open() {
                    Ok(project) => doctor::project(&project),
                    Err(error) => vec![doctor::failure("Project", error)],
                };
                let _ = messages.send(Message::Checks(number, checks));
            }),
        };
    }

    /// Runs an action. Its text is at the bottom until it is finished.
    fn act(
        &self,
        text: String,
        action: impl FnOnce(&Sender<Message>) -> Result<String, Error> + Send + 'static,
    ) {
        let messages = self.messages.clone();
        let _ = messages.send(Message::Progress(text));
        std::thread::spawn(move || {
            let notice = match action(&messages) {
                Ok(text) => Notice::done(text),
                Err(error) => Notice::error(&error),
            };
            let _ = messages.send(Message::Finished(notice));
        });
    }

    fn run(&self, command: Command, center: &mut Center) {
        let Some((entry, status)) = center.current().cloned() else {
            return;
        };
        let name = entry.name.clone();
        match command {
            Command::Refresh => self.refresh(center),
            Command::Open(url) => {
                if status.is_some() {
                    center.notice = Some(match browse(&url) {
                        Ok(()) => Notice::done(format!("Opened `{url}`")),
                        Err(error) => Notice::error(&error),
                    });
                    return;
                }
                self.act(format!("Starting `{name}`"), move |messages| {
                    start(&entry, messages)?;
                    browse(&url)?;
                    Ok(format!("Opened `{url}`"))
                });
            }
            Command::Enter if status.is_some() => self.run(Command::Open(entry.url()), center),
            Command::Enter => self.run(Command::StartOrStop, center),
            Command::StartOrStop if status.is_some() => {
                self.act(format!("Stopping `{name}`"), move |_| {
                    control::stop(&name)?;
                    Ok(format!("Stopped `{name}`"))
                });
            }
            Command::StartOrStop => self.act(format!("Starting `{name}`"), move |messages| {
                start(&entry, messages)?;
                Ok(format!("`{name}` runs on `{}`", entry.url()))
            }),
            Command::Restart => self.act(format!("Restarting `{name}`"), move |messages| {
                entry.require()?;
                control::stop(&name)?;
                start(&entry, messages)?;
                Ok(format!("`{name}` runs again"))
            }),
            Command::Snapshot => self.act(format!("Saving a snapshot of `{name}`"), move |_| {
                let snapshot = snapshots::create(&entry.open()?, None, None)?;
                Ok(format!("Saved the snapshot `{}`", snapshot.label()))
            }),
            Command::Restore(snapshot) => {
                self.act(format!("Restoring `{snapshot}`"), move |messages| {
                    let project = entry.open()?;
                    let before = snapshots::restore(&project, Some(&entry), &snapshot)?;
                    if control::status(&name)?.is_some() {
                        start(&entry, messages)?;
                    }
                    Ok(format!(
                        "Restored `{snapshot}`. The state before is `{}`",
                        before.name
                    ))
                });
            }
            Command::Delete(snapshot) => {
                self.act(format!("Deleting `{snapshot}`"), move |_| {
                    snapshots::delete(&entry.open()?, &snapshot)?;
                    Ok(format!("Deleted the snapshot `{snapshot}`"))
                });
            }
            Command::Remove => self.act(format!("Removing `{name}`"), move |_| {
                control::stop(&name)?;
                projects::remove(&name)?;
                Ok(format!(
                    "`{name}` is off the list. Its files stay in {}",
                    short_path(&entry.directory)
                ))
            }),
            Command::Quit | Command::New => {}
        }
    }
}

/// Starts a project and creates its instance before, if there is none.
fn start(entry: &Entry, messages: &Sender<Message>) -> Result<(), Error> {
    let project = entry.open()?;
    if !project.has_instance()
        && let Some(admin) = update::update(&project, &|_| {})?
    {
        let _ = messages.send(Message::Created(admin));
    }
    control::start(entry, &|event| {
        if let Event::Compiling { name, done, total } = event {
            let text = format!(
                "Building `{}`  {} {name}",
                entry.name,
                ui::bar(*done, *total)
            );
            let _ = messages.send(Message::Progress(text));
        }
    })?;
    Ok(())
}

/// Runs the control center until somebody leaves it.
pub fn run(chosen: Option<&str>) -> Result<End, Error> {
    let (messages, received): (_, Receiver<Message>) = channel();
    let work = Work {
        messages,
        selection: Arc::new(AtomicU64::new(0)),
    };
    let mut center = Center::new();
    center.chosen = chosen.unwrap_or_default().into();
    work.watch_projects();
    let result = show(|terminal| {
        loop {
            while let Ok(message) = received.try_recv() {
                let selection = work.selection.load(Ordering::SeqCst);
                if let Some(command) = center.receive(message, selection) {
                    work.run(command, &mut center);
                }
            }
            terminal.draw(|frame| center.draw(frame)).map_err(failed)?;
            let wait = match (center.is_loaded, center.is_moving() && ui().animate) {
                // The list comes in a moment
                (false, _) => Duration::from_millis(5),
                (_, true) => FAST,
                _ => SLOW,
            };
            if !event::poll(wait).map_err(failed)? {
                continue;
            }
            let Input::Key(key) = event::read().map_err(failed)? else {
                continue;
            };
            if key.kind != KeyEventKind::Press {
                continue;
            }
            match center.key(key) {
                None => {}
                Some(Command::Quit) => return Ok(End::Quit),
                Some(Command::New) => return Ok(End::New),
                Some(command) => work.run(command, &mut center),
            }
        }
    });
    work.selection.fetch_add(1, Ordering::SeqCst);
    result
}

#[cfg(test)]
mod tests {
    use super::super::screen as render;
    use super::*;

    fn example() -> Center {
        let entry = |name: &str, port| Entry {
            name: name.into(),
            // Any directory that is no project is "missing"
            directory: std::env::temp_dir(),
            port,
        };
        let status = Status {
            state: State::Running,
            is_dev: false,
            started: Record::now(Event::State {
                state: State::Running,
            })
            .time
                - 200,
            port: 8301,
            requests: 12,
            errors: 2,
            process: 1,
        };
        let mut center = Center::new();
        center.set_projects(vec![
            (entry("blog", 8300), None),
            (entry("shop", 8301), Some(status)),
        ]);
        center
    }

    fn press(center: &mut Center, code: KeyCode) -> Option<Command> {
        center.key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    #[test]
    fn everything_is_on_the_screen() {
        let mut center = example();
        assert_eq!(press(&mut center, KeyCode::Down), Some(Command::Refresh));
        center.feed.add(Record::now(Event::Request {
            method: "POST".into(),
            path: "/typo3/login".into(),
            status: 303,
            millis: 81,
            problem: None,
        }));
        let text = render(100, 26, |frame| center.draw(frame));
        for part in [
            "2 projects · 1 running",
            "Projects",
            "blog",
            "for 3 min",
            "http://127.0.0.1:8301/typo3/",
            "12, 2 failed",
            "1 Requests",
            "4 Doctor",
            "POST  /typo3/login",
            "⏎ open",
            "space stop",
        ] {
            assert!(text.contains(part), "{part}:\n{text}");
        }
    }

    #[test]
    fn all_sizes_can_be_drawn() {
        for (width, height) in [
            (200, 60),
            (79, 24),
            (60, 18),
            (40, 12),
            (20, 6),
            (5, 2),
            (1, 1),
        ] {
            for view in View::ALL {
                let mut center = example();
                center.view = view.0;
                let text = render(width, height, |frame| center.draw(frame));
                if width >= 40 {
                    assert!(text.contains("blog"), "{width}x{height}:\n{text}");
                }
                center.has_help = true;
                render(width, height, |frame| center.draw(frame));
                center.question = Some(Question::Remove);
                render(width, height, |frame| center.draw(frame));
            }
        }
        let mut empty = Center::new();
        empty.is_loaded = true;
        let text = render(80, 20, |frame| empty.draw(frame));
        assert!(text.contains("Press n to create"), "{text}");
        for code in [
            KeyCode::Enter,
            KeyCode::Char('o'),
            KeyCode::Down,
            KeyCode::Char('x'),
        ] {
            assert_eq!(press(&mut empty, code), None);
        }
    }

    #[test]
    fn nothing_is_replaced_or_deleted_without_a_question() {
        let mut center = example();
        center.snapshots = vec![Snapshot {
            name: "first".into(),
            title: None,
            created: 0,
            size: 1,
            reason: None,
        }];
        center.view = View::Snapshots;
        press(&mut center, KeyCode::Right);
        assert_eq!(press(&mut center, KeyCode::Enter), None);
        assert_eq!(center.question, Some(Question::Restore("first".into())));
        assert_eq!(press(&mut center, KeyCode::Char('n')), None);
        press(&mut center, KeyCode::Char('d'));
        // Enter is too easy for something that cannot be undone
        assert_eq!(press(&mut center, KeyCode::Enter), None);
        press(&mut center, KeyCode::Char('d'));
        let deleted = Some(Command::Delete("first".into()));
        assert_eq!(press(&mut center, KeyCode::Char('y')), deleted);
        press(&mut center, KeyCode::Esc);
        press(&mut center, KeyCode::Char('x'));
        assert_eq!(
            press(&mut center, KeyCode::Char('y')),
            Some(Command::Remove)
        );
    }

    #[test]
    fn one_action_at_a_time_and_a_password_stays() {
        let mut center = example();
        center.receive(Message::Progress("Working".into()), 0);
        assert_eq!(press(&mut center, KeyCode::Enter), None);
        center.receive(Message::Finished(Notice::done("done")), 0);
        assert_eq!(press(&mut center, KeyCode::Enter), Some(Command::Enter));
        let admin = Admin {
            user: "admin".into(),
            password: "only-now".into(),
        };
        center.receive(Message::Created(admin), 0);
        press(&mut center, KeyCode::Char('x'));
        assert!(render(80, 24, |frame| center.draw(frame)).contains("only-now"));
        press(&mut center, KeyCode::Enter);
        assert!(center.created.is_none());
    }

    #[test]
    fn the_contents_are_not_cut() {
        let contents = Contents {
            pages: 20,
            elements: 25,
            extensions: 2,
            database: 614_000,
            snapshot: None,
        };
        for (width, text) in [
            (
                80,
                "Content    20 pages · 25 content elements · 614 kB · 2 own extensions",
            ),
            (55, "Content    20 pages · 25 content elements · 614 kB"),
            (30, "Content    20 pages · 614 kB"),
        ] {
            assert_eq!(contents.lines(width)[0].to_string(), text);
        }
    }

    #[test]
    fn the_choice_survives_changes_of_the_list() {
        let mut center = example();
        press(&mut center, KeyCode::Down);
        let mut projects = center.projects.clone();
        projects.remove(0);
        assert!(!center.set_projects(projects));
        assert_eq!(center.chosen, "shop");
        assert!(center.set_projects(Vec::new()));
        assert_eq!(center.chosen, "");
    }
}
