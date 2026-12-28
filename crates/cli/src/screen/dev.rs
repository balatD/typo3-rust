//! The screen of `typo3-rust dev`: addresses, live requests, reloads and builds.

use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::Instant;

use ratatui::Frame;
use ratatui::crossterm::event::{
    self, Event as Input, KeyCode, KeyEvent, KeyEventKind, KeyModifiers,
};
use ratatui::layout::{Constraint, Layout};
use ratatui::text::{Line, Span};
use typo3_project::event::{Event, Record, State};
use typo3_project::{Error, Project, snapshots};

use super::{
    FAST, Feed, Filter, Notice, SLOW, SWEEP, colored, dialog, failed, header, header_height,
    help_line, keys, paint, show, spinner,
};
use crate::projects::browse;
use crate::ui::{self, Color, ui};

/// What the keys do with the project.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Action {
    Reload,
    Rebuild,
}

pub struct Dev<'a> {
    pub name: String,
    pub port: u16,
    pub project: Project,
    pub events: Receiver<Record>,
    pub act: &'a dyn Fn(Action),
    /// Only a view of a project that runs in the background.
    pub is_attached: bool,
}

struct Screen {
    name: String,
    port: u16,
    is_attached: bool,
    feed: Feed,
    filter: Filter,
    state: State,
    compiling: Option<(String, u32, u32)>,
    requests: u64,
    /// Their number at each time.
    counts: Vec<(i64, u64)>,
    errors: u64,
    notice: Option<Notice>,
    is_busy: bool,
    has_help: bool,
    start: Instant,
}

enum Command {
    Act(Action),
    Open(String),
    Snapshot,
    Quit,
}

impl Screen {
    fn site(&self) -> String {
        format!("http://127.0.0.1:{}/", self.port)
    }

    fn add(&mut self, record: Record) {
        match &record.event {
            Event::State { state } => {
                self.state = *state;
                self.compiling = None;
            }
            Event::Compiling { name, done, total } => {
                self.compiling = Some((name.clone(), *done, *total));
            }
            Event::Built { .. } | Event::BuildFailed { .. } => self.compiling = None,
            Event::Request { status, .. } => {
                self.requests += 1;
                self.counts.push((record.time, self.requests));
                let start = record.time - 70;
                self.counts.retain(|(time, _)| *time >= start);
                self.errors += u64::from(*status >= 500);
            }
            _ => {}
        }
        self.feed.add(record);
    }

    fn key(&mut self, key: KeyEvent) -> Option<Command> {
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            return Some(Command::Quit);
        }
        self.notice = None;
        if std::mem::take(&mut self.has_help) {
            return None;
        }
        match key.code {
            KeyCode::Char('q') => return Some(Command::Quit),
            KeyCode::Char('o') => return Some(Command::Open(self.site())),
            KeyCode::Char('b') => return Some(Command::Open(format!("{}typo3/", self.site()))),
            KeyCode::Char('r') => return Some(Command::Act(Action::Reload)),
            KeyCode::Char('R') => return Some(Command::Act(Action::Rebuild)),
            KeyCode::Char('s') if !self.is_busy => return Some(Command::Snapshot),
            KeyCode::Char('l') => {
                self.filter = self.filter.next();
                self.feed.back = 0;
            }
            KeyCode::Char('c') => {
                self.feed.records.clear();
                self.feed.back = 0;
            }
            KeyCode::Char('?') | KeyCode::Char('h') => self.has_help = true,
            KeyCode::Up | KeyCode::Char('k') => self.feed.scroll(1),
            KeyCode::Down | KeyCode::Char('j') => self.feed.scroll(-1),
            KeyCode::PageUp => self.feed.scroll(10),
            KeyCode::PageDown => self.feed.scroll(-10),
            KeyCode::Home => self.feed.scroll(isize::MAX),
            KeyCode::End => self.feed.back = 0,
            _ => {}
        }
        None
    }

    fn is_moving(&self) -> bool {
        self.is_busy
            || self.compiling.is_some()
            || matches!(self.state, State::Starting | State::Building)
            || self.start.elapsed() < SWEEP
    }

    fn state_line(&self) -> Line<'static> {
        let (symbol, color, text) = match self.state {
            State::Starting => (spinner(self.start), Color::Warning, "starting"),
            State::Building => (spinner(self.start), Color::Warning, "building"),
            State::Running => (ui::RUNNING, Color::Good, "running"),
            State::Failed => (ui::FAILED, Color::Bad, "failed"),
        };
        Line::from(vec![
            Span::styled(self.name.clone(), super::bold(Color::Highlight)),
            Span::raw("  "),
            colored(color, format!("{symbol} {text}")),
        ])
    }

    fn draw(&mut self, frame: &mut Frame) {
        let area = frame.area();
        let is_small = area.height < 16;
        let [top, _, addresses, line, body, notice, bottom] = Layout::vertical([
            Constraint::Length(header_height(area)),
            Constraint::Length(u16::from(!is_small)),
            Constraint::Length(if is_small { 1 } else { 2 }),
            Constraint::Length(1),
            Constraint::Min(1),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .areas(area);
        let counts = match self.errors {
            0 => format!("{} requests", self.requests),
            errors => format!("{} requests, {errors} failed", self.requests),
        };
        let now = Record::now(Event::State { state: self.state }).time;
        let bars = super::bars::<20>(&self.counts, now);
        let mut counts = Line::from(colored(Color::Muted, format!("  {counts}")));
        counts.spans.splice(0..0, bars);
        header(frame, top, self.start, vec![self.state_line(), counts]);
        let address = |name: &str, url: String| {
            Line::from(vec![
                colored(Color::Muted, format!("  {name:<9}")),
                colored(Color::Highlight, url),
            ])
        };
        let lines = vec![
            address("Site", self.site()),
            address("Backend", format!("{}typo3/", self.site())),
        ];
        frame.render_widget(ratatui::widgets::Paragraph::new(lines), addresses);
        frame.render_widget(self.separator(line.width), line);
        let body = body.inner(ratatui::layout::Margin::new(2, 0));
        let empty = match self.filter {
            Filter::Problems => "No problems.",
            _ => "Waiting for requests. Press o to open the site.",
        };
        self.feed.render(frame, body, self.filter, empty);
        if let Some(text) = &self.notice {
            frame.render_widget(text.line(), notice);
        } else if self.is_busy {
            let line = vec![
                colored(Color::Orange, format!("  {} ", spinner(self.start))),
                Span::raw("Saving a snapshot"),
            ];
            frame.render_widget(Line::from(line), notice);
        }
        let quit = if self.is_attached { "leave" } else { "stop" };
        keys(
            frame,
            bottom,
            &[
                ("o", "site"),
                ("b", "backend"),
                ("r", "reload"),
                ("l", "filter"),
                ("s", "snapshot"),
                ("?", "help"),
                ("q", quit),
            ],
        );
        if self.has_help {
            self.draw_help(frame);
        }
    }

    /// The line above the events, which shows the progress of a build and the filter.
    fn separator(&self, width: u16) -> Line<'static> {
        let width = usize::from(width).saturating_sub(4);
        let mut spans = vec![Span::raw("  ")];
        if let Some((name, done, total)) = &self.compiling {
            let label = format!(" {done}/{total} {}", ui::clipped(name, 24));
            let room = width.saturating_sub(label.chars().count());
            let filled = (room * *done as usize)
                .checked_div(*total as usize)
                .unwrap_or(0)
                .min(room);
            spans.push(colored(Color::Orange, "━".repeat(filled)));
            spans.push(colored(Color::Muted, "─".repeat(room - filled)));
            spans.push(colored(Color::Muted, label));
            return Line::from(spans);
        }
        let label = match (self.feed.back, self.filter) {
            (0, Filter::All) => String::new(),
            (0, filter) => format!(" {} only", filter.name()),
            (back, _) => format!(" {back} lines back, End follows again"),
        };
        let room = width.saturating_sub(label.chars().count());
        spans.push(colored(Color::Muted, "─".repeat(room)));
        spans.push(Span::styled(
            label,
            ratatui::style::Style::new().fg(paint(Color::Highlight)),
        ));
        Line::from(spans)
    }

    fn draw_help(&self, frame: &mut Frame) {
        let quit = match self.is_attached {
            true => "leave this view, the project keeps running",
            false => "stop the project and leave",
        };
        let lines = vec![
            help_line("o", "open the site in the browser"),
            help_line("b", "open the backend"),
            help_line("r", "boot the site again"),
            help_line("R", "build the Rust code and restart"),
            help_line("s", "save a snapshot of database, settings and files"),
            help_line("l", "show everything, requests or problems"),
            help_line("c", "clear the list"),
            help_line("↑ ↓ PgUp", "older and newer events, End follows again"),
            help_line("q", quit),
        ];
        dialog(frame, "Keys", lines);
    }
}

/// Runs the screen until somebody leaves it or the project ends. True if the project ended.
pub fn run(dev: Dev) -> Result<bool, Error> {
    let mut screen = Screen {
        name: dev.name,
        port: dev.port,
        is_attached: dev.is_attached,
        feed: Feed::new(),
        filter: Filter::All,
        state: State::Starting,
        compiling: None,
        requests: 0,
        counts: Vec::new(),
        errors: 0,
        notice: None,
        is_busy: false,
        has_help: false,
        start: Instant::now(),
    };
    let (sender, finished): (Sender<Notice>, _) = channel();
    show(|terminal| {
        loop {
            loop {
                match dev.events.try_recv() {
                    Ok(record) => screen.add(record),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return Ok(true),
                }
            }
            if let Ok(notice) = finished.try_recv() {
                screen.is_busy = false;
                screen.notice = Some(notice);
            }
            terminal.draw(|frame| screen.draw(frame)).map_err(failed)?;
            let wait = if screen.is_moving() && ui().animate {
                FAST
            } else {
                SLOW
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
            match screen.key(key) {
                None => {}
                Some(Command::Quit) => return Ok(false),
                Some(Command::Act(action)) => (dev.act)(action),
                Some(Command::Open(url)) => {
                    screen.notice = Some(match browse(&url) {
                        Ok(()) => Notice::done(format!("Opened `{url}`")),
                        Err(error) => Notice::error(&error),
                    });
                }
                Some(Command::Snapshot) => {
                    screen.is_busy = true;
                    let (project, sender) = (dev.project.clone(), sender.clone());
                    std::thread::spawn(move || {
                        let _ = sender.send(save(&project));
                    });
                }
            }
        }
    })
}

/// Saves a snapshot and says so.
fn save(project: &Project) -> Notice {
    match snapshots::create(project, None, None) {
        Ok(snapshot) => Notice::done(format!(
            "Saved the snapshot `{}`, {}",
            snapshot.label(),
            crate::snapshot::size(snapshot.size)
        )),
        Err(error) => Notice::error(&error),
    }
}

#[cfg(test)]
mod tests {
    use super::super::screen as render;
    use super::*;

    fn example() -> Screen {
        let mut screen = Screen {
            name: "shop".into(),
            port: 8300,
            is_attached: false,
            feed: Feed::new(),
            filter: Filter::All,
            state: State::Starting,
            compiling: None,
            requests: 0,
            counts: Vec::new(),
            errors: 0,
            notice: None,
            is_busy: false,
            has_help: false,
            start: Instant::now(),
        };
        let request = |path: &str, status, millis, problem: Option<&str>| Event::Request {
            method: "GET".into(),
            path: path.into(),
            status,
            millis,
            problem: problem.map(str::to_string),
        };
        for event in [
            Event::State { state: State::Running },
            request("/", 200, 14, None),
            request("/form", 200, 9, Some("Could not write the mail (1291064151)")),
            request("/a/very/long/path/that/does/not/fit/on/a/small/screen/at/all/really", 404, 3, None),
            request("/typo3/module/web/layout?token=…&id=1", 501, 6, Some("the module web_layout")),
            Event::Changed { file: "/a/b/setup.typoscript".into(), build: false },
            Event::Reloaded { millis: 210 },
            Event::BuildFailed { output: "error[E0425]: cannot find value `x`\n --> src/lib.rs:3:5\n  |\n3 |     x\n  |     ^ not found".into() },
        ] {
            screen.add(Record::now(event));
        }
        screen
    }

    #[test]
    fn everything_is_on_the_screen() {
        let mut screen = example();
        let text = render(90, 24, |frame| screen.draw(frame));
        for part in [
            "shop  ● running",
            "4 requests, 1 failed",
            "Site     http://127.0.0.1:8300/",
            "Backend  http://127.0.0.1:8300/typo3/",
            "GET   /  ",
            "Could not write the mail (1291064151)",
            "Not ported yet: the module web_layout",
            "setup.typoscript changed",
            "Reloaded in 210 ms",
            "The Rust code does not compile",
            "--> src/lib.rs:3:5",
            "o site",
            "q stop",
        ] {
            assert!(text.contains(part), "{part}:\n{text}");
        }
    }

    #[test]
    fn small_screens_show_what_matters() {
        for (width, height) in [(200, 60), (60, 15), (40, 10), (20, 7), (10, 3), (1, 1)] {
            let mut screen = example();
            screen.has_help = height > 20;
            let text = render(width, height, |frame| screen.draw(frame));
            if width >= 40 {
                assert!(text.contains("shop"), "{width}x{height}:\n{text}");
                assert!(text.contains("127.0.0.1:8300"), "{text}");
            }
        }
    }

    #[test]
    fn keys_do_what_the_help_says() {
        let mut screen = example();
        let mut press = |code| screen.key(KeyEvent::new(code, KeyModifiers::NONE));
        assert!(
            matches!(press(KeyCode::Char('o')), Some(Command::Open(url)) if url == "http://127.0.0.1:8300/")
        );
        assert!(
            matches!(press(KeyCode::Char('b')), Some(Command::Open(url)) if url.ends_with("/typo3/"))
        );
        assert!(matches!(
            press(KeyCode::Char('r')),
            Some(Command::Act(Action::Reload))
        ));
        assert!(matches!(
            press(KeyCode::Char('R')),
            Some(Command::Act(Action::Rebuild))
        ));
        assert!(matches!(press(KeyCode::Char('s')), Some(Command::Snapshot)));
        assert!(press(KeyCode::Char('?')).is_none());
        // The first key closes the help
        assert!(press(KeyCode::Char('q')).is_none());
        assert!(matches!(press(KeyCode::Char('q')), Some(Command::Quit)));
        assert!(press(KeyCode::Char('l')).is_none());
        assert_eq!(screen.filter, Filter::Requests);
    }
}
