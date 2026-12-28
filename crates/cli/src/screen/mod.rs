//! What the two full screens share: colors, logotype, events as lines, keys.

pub mod center;
pub mod dev;

use std::time::{Duration, Instant};

use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color as Paint, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, Paragraph, Wrap};
use ratatui::{DefaultTerminal, Frame};
use typo3_project::Error;
use typo3_project::event::{Event, Record};

use crate::command::VERSION;
use crate::ui::{self, Color, Depth, LOGOTYPE, gradient, ui};

/// How often a screen is drawn while something moves, and while nothing does.
const FAST: Duration = Duration::from_millis(50);
const SLOW: Duration = Duration::from_millis(200);

/// Shows a screen until `run` ends. The terminal is as before afterwards, also after an error or a
/// panic.
fn show<T>(run: impl FnOnce(&mut DefaultTerminal) -> Result<T, Error>) -> Result<T, Error> {
    let mut terminal = ratatui::try_init().map_err(|error| Error::new(error.to_string()))?;
    let result = run(&mut terminal);
    ratatui::restore();
    result
}

fn failed(error: std::io::Error) -> Error {
    Error::new(format!("terminal: {error}"))
}

fn paint(color: Color) -> Paint {
    let (r, g, b) = color.rgb();
    match ui().err {
        Depth::True => Paint::Rgb(r, g, b),
        Depth::Indexed => Paint::Indexed(color.indexed()),
        Depth::None => Paint::Reset,
    }
}

fn style(color: Color) -> Style {
    Style::new().fg(paint(color))
}

fn bold(color: Color) -> Style {
    style(color).add_modifier(Modifier::BOLD)
}

fn colored(color: Color, text: impl Into<String>) -> Span<'static> {
    Span::styled(text.into(), style(color))
}

/// A text with commands and names in backticks, which become a color.
fn marked(text: &str) -> Vec<Span<'static>> {
    let parts = text.split('`').enumerate();
    parts
        .map(|(index, part)| match index % 2 {
            1 => colored(Color::Highlight, part),
            _ => Span::raw(part.to_string()),
        })
        .collect()
}

/// How long the light takes to pass the logotype.
const SWEEP: Duration = Duration::from_millis(700);

/// The logotype. At the beginning a light passes over it, which delays nothing.
fn logotype(start: Instant) -> Vec<Line<'static>> {
    let elapsed = start.elapsed();
    let is_moving = ui().animate && elapsed < SWEEP;
    let progress = elapsed.as_secs_f32() / SWEEP.as_secs_f32();
    LOGOTYPE
        .iter()
        .map(|line| {
            let width = line.chars().count() as f32;
            let letters = line.chars().enumerate().map(|(column, letter)| {
                let position = column as f32 / width;
                let color = match ui().err {
                    Depth::True => {
                        let (r, g, b) = gradient(position);
                        let distance = (progress * 1.3 - position).abs();
                        let light = if is_moving {
                            (1.0 - distance * 6.0).max(0.0)
                        } else {
                            0.0
                        };
                        let bright = |part: u8| part + ((255 - part) as f32 * light) as u8;
                        Paint::Rgb(bright(r), bright(g), bright(b))
                    }
                    _ => paint(match position {
                        position if position < 0.35 => Color::Highlight,
                        position if position < 0.7 => Color::Orange,
                        _ => Color::Rust,
                    }),
                };
                // It has not arrived there yet
                let is_hidden = is_moving && position > progress * 1.3;
                let letter = if is_hidden { ' ' } else { letter };
                Span::styled(letter.to_string(), Style::new().fg(color))
            });
            Line::from(letters.collect::<Vec<_>>())
        })
        .collect()
}

/// The logotype with the version at the left, and lines at the right. A small screen has one line.
fn header(frame: &mut Frame, area: Rect, start: Instant, right: Vec<Line<'static>>) {
    let width = LOGOTYPE[0].chars().count() as u16;
    let area = area.inner(ratatui::layout::Margin::new(2, 0));
    if area.height < 2 || area.width < width + 24 {
        let mut line = vec![
            Span::styled("TYPO3 ", Style::new().add_modifier(Modifier::BOLD)),
            Span::styled("Rust  ", bold(Color::Orange)),
        ];
        line.extend(right.into_iter().next().unwrap_or_default().spans);
        frame.render_widget(Line::from(line), area);
        return;
    }
    let mut left = logotype(start);
    if let Some(last) = left.last_mut()
        && area.width > width + 60
    {
        last.push_span(colored(Color::Muted, format!("  {VERSION}")));
    }
    frame.render_widget(Paragraph::new(left), area);
    frame.render_widget(Paragraph::new(right).right_aligned(), area);
}

/// How many lines a header may use.
fn header_height(area: Rect) -> u16 {
    if area.height < 16 { 1 } else { 2 }
}

/// The keys at the bottom, as many as fit; the last two are always there.
fn keys(frame: &mut Frame, area: Rect, keys: &[(&str, &str)]) {
    let length = |(key, meaning): &(&str, &str)| key.chars().count() + meaning.chars().count() + 4;
    let (others, last) = keys.split_at(keys.len().saturating_sub(2));
    let mut room = usize::from(area.width).saturating_sub(last.iter().map(length).sum());
    let others = others.iter().take_while(|entry| {
        let fits = length(entry) <= room;
        room = room.saturating_sub(length(entry));
        fits
    });
    let mut spans = vec![Span::raw("  ")];
    for (key, meaning) in others.chain(last) {
        spans.push(Span::styled(key.to_string(), bold(Color::Orange)));
        spans.push(colored(Color::Muted, format!(" {meaning}   ")));
    }
    frame.render_widget(Line::from(spans), area);
}

/// The requests of the last minute as small bars, the present at the right. `counts` has the
/// number of all requests at a time.
fn bars<const N: usize>(counts: &[(i64, u64)], now: i64) -> Vec<Span<'static>> {
    const BARS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let mut slots = [0_u64; N];
    for pair in counts.windows(2) {
        let (time, more) = (pair[1].0, pair[1].1.saturating_sub(pair[0].1));
        let age = (now - time).max(0) as usize * N / 60;
        if age < N {
            slots[N - 1 - age] += more;
        }
    }
    let most = slots
        .iter()
        .copied()
        .max()
        .unwrap_or(0)
        .max(BARS.len() as u64);
    let bars = slots.iter().map(|count| match count {
        0 => colored(Color::Muted, "▁"),
        count => {
            let bar = BARS[(count * BARS.len() as u64).div_ceil(most) as usize - 1];
            colored(Color::Orange, bar.to_string())
        }
    });
    bars.collect()
}

/// The color of a status of HTTP.
fn status_color(status: u16) -> Color {
    match status {
        ..300 => Color::Good,
        300..400 => Color::Muted,
        400..500 => Color::Warning,
        _ => Color::Bad,
    }
}

/// Whether a request ended in an error, or a part of its page did.
fn has_failed(status: u16, problem: &Option<String>) -> bool {
    status >= 500 || status < 400 && problem.is_some()
}

/// An event as lines of a certain width, `None` if it is not for the list.
fn event_lines(record: &Record, width: u16) -> Option<Vec<Line<'static>>> {
    let clock = || colored(Color::Muted, format!("{}  ", record.clock()));
    let line = |symbol: &str, color: Color, text: String| {
        vec![Line::from(vec![
            clock(),
            colored(color, format!("{symbol} ")),
            Span::raw(text),
        ])]
    };
    // Below the text, not below the time
    let more = |text: &str, look: fn(&str) -> Style| {
        let room = usize::from(width).saturating_sub(12).max(10);
        let lines = text.lines().flat_map(move |line| ui::wrapped(line, room));
        let lines = lines.map(move |line| {
            let style = look(&line);
            Line::from(vec![Span::raw(" ".repeat(12)), Span::styled(line, style)])
        });
        lines.collect::<Vec<_>>()
    };
    Some(match &record.event {
        Event::Request {
            method,
            path,
            status,
            millis,
            problem,
        } => {
            // Time, method, status and duration
            let room = usize::from(width).saturating_sub(10 + 6 + 4 + 10).max(8);
            let path = ui::clipped(path, room);
            let mut lines = vec![Line::from(vec![
                clock(),
                Span::styled(
                    format!("{method:<5} "),
                    Style::new().add_modifier(Modifier::BOLD),
                ),
                Span::raw(format!("{path:<room$} ")),
                Span::styled(format!("{status}"), bold(status_color(*status))),
                colored(
                    if *millis > 1000 {
                        Color::Warning
                    } else {
                        Color::Muted
                    },
                    format!("{:>9}", ui::duration(Duration::from_millis(*millis))),
                ),
            ])];
            if let Some(problem) = problem.as_ref().filter(|_| has_failed(*status, problem)) {
                let text = match status {
                    501 => format!("Not ported yet: {problem}"),
                    _ => problem.clone(),
                };
                lines.extend(more(&text, |_| style(Color::Bad)));
            }
            lines
        }
        Event::Changed { file, .. } => {
            let name = file.rsplit('/').next().unwrap_or_default();
            line("✎", Color::Highlight, format!("{name} changed"))
        }
        Event::Reloaded { millis } => {
            let time = ui::duration(Duration::from_millis(*millis));
            line("↻", Color::Good, format!("Reloaded in {time}"))
        }
        Event::Built { millis } => {
            let time = ui::duration(Duration::from_millis(*millis));
            line("⚙", Color::Good, format!("Built in {time}"))
        }
        Event::BuildFailed { output } => {
            let mut lines = line(
                ui::FAILED,
                Color::Bad,
                "The Rust code does not compile".into(),
            );
            lines.extend(more(output, compiler_style));
            lines
        }
        Event::Failed { message } => {
            let mut parts = message.lines();
            let first = parts.next().unwrap_or_default();
            let room = usize::from(width).saturating_sub(12).max(10);
            let mut texts = ui::wrapped(first, room).into_iter();
            let mut lines = line(ui::FAILED, Color::Bad, texts.next().unwrap_or_default());
            for text in texts.chain(parts.map(str::to_string)) {
                lines.extend(more(&text, |_| Style::new()));
            }
            lines
        }
        Event::Note { text } => {
            let mut lines = more(text, |_| style(Color::Muted));
            if let Some(first) = lines.first_mut() {
                first.spans[0] = clock();
                first.spans.insert(1, colored(Color::Muted, "· "));
            }
            lines
        }
        Event::State { .. } | Event::Compiling { .. } => return None,
    })
}

/// The look of a line of the compiler.
fn compiler_style(line: &str) -> Style {
    let text = line.trim_start();
    if text.starts_with("error") {
        bold(Color::Bad)
    } else if text.starts_with("warning") {
        bold(Color::Warning)
    } else if text.starts_with("-->") {
        style(Color::Highlight)
    } else if text.starts_with("= ") || text.starts_with('|') && !text.contains('^') {
        style(Color::Muted)
    } else if text.contains("^^^") || text.starts_with("| ") && text.contains('^') {
        style(Color::Orange)
    } else {
        Style::new()
    }
}

/// Which events a list shows.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Filter {
    All,
    Requests,
    Problems,
}

impl Filter {
    fn next(self) -> Self {
        match self {
            Self::All => Self::Requests,
            Self::Requests => Self::Problems,
            Self::Problems => Self::All,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::All => "everything",
            Self::Requests => "requests",
            Self::Problems => "problems",
        }
    }

    fn has(self, event: &Event) -> bool {
        match self {
            Self::All => true,
            Self::Requests => matches!(event, Event::Request { .. }),
            Self::Problems => match event {
                Event::Request {
                    status, problem, ..
                } => has_failed(*status, problem),
                Event::BuildFailed { .. } | Event::Failed { .. } => true,
                _ => false,
            },
        }
    }
}

/// The events of a project with a position to read older ones.
struct Feed {
    records: Vec<Record>,
    /// Lines from the end, 0 follows the last event.
    back: usize,
}

impl Feed {
    const MOST: usize = 2000;

    fn new() -> Self {
        Self {
            records: Vec::new(),
            back: 0,
        }
    }

    fn add(&mut self, record: Record) {
        if self.records.len() >= Self::MOST {
            self.records.drain(..Self::MOST / 4);
        }
        self.records.push(record);
    }

    fn scroll(&mut self, lines: isize) {
        self.back = self.back.saturating_add_signed(lines);
    }

    fn render(&mut self, frame: &mut Frame, area: Rect, filter: Filter, empty: &str) {
        let height = usize::from(area.height);
        let mut lines: Vec<Line> = Vec::new();
        let wanted = height + self.back;
        let records = self.records.iter().rev();
        for record in records.filter(|record| filter.has(&record.event)) {
            let of_event = event_lines(record, area.width).unwrap_or_default();
            lines.extend(of_event.into_iter().rev());
            if lines.len() >= wanted {
                break;
            }
        }
        if lines.is_empty() {
            let text = Paragraph::new(empty.to_string()).style(style(Color::Muted));
            frame.render_widget(text.wrap(Wrap { trim: true }), area);
            return;
        }
        // Not beyond the first one
        self.back = self.back.min(lines.len().saturating_sub(height));
        let mut shown: Vec<Line> = lines.into_iter().skip(self.back).take(height).collect();
        shown.reverse();
        frame.render_widget(Paragraph::new(shown), area);
    }
}

fn panel(title: &str, is_active: bool) -> Block<'static> {
    let (border, name) = match is_active {
        true => (style(Color::Orange), bold(Color::Orange)),
        false => (
            style(Color::Muted),
            Style::new().add_modifier(Modifier::BOLD),
        ),
    };
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(border)
        .title(Span::styled(format!(" {title} "), name))
        .padding(ratatui::widgets::Padding::horizontal(1))
}

/// A window in the middle, as large as its text.
fn dialog(frame: &mut Frame, title: &str, lines: Vec<Line<'static>>) {
    let area = frame.area();
    let width = lines.iter().map(Line::width).max().unwrap_or(0) as u16 + 4;
    let width = width.max(title.chars().count() as u16 + 6).min(area.width);
    let inner = usize::from(width.saturating_sub(4)).max(1);
    let height: usize = lines
        .iter()
        .map(|line| line.width().div_ceil(inner).max(1))
        .sum();
    // Words wrap earlier than letters
    let height = (height as u16 + 2 + u16::from(height > lines.len())).min(area.height);
    let [row] = Layout::vertical([Constraint::Length(height)])
        .flex(ratatui::layout::Flex::Center)
        .areas(area);
    let [area] = Layout::horizontal([Constraint::Length(width)])
        .flex(ratatui::layout::Flex::Center)
        .areas(row);
    frame.render_widget(Clear, area);
    let text = Paragraph::new(lines).wrap(Wrap { trim: false });
    frame.render_widget(text.block(panel(title, true)), area);
}

/// Lines of a text with commands in backticks, all with the same indentation but the first.
fn paragraph(first: Vec<Span<'static>>, text: &str, width: u16) -> Vec<Line<'static>> {
    let indent: usize = first.iter().map(Span::width).sum();
    let room = usize::from(width).saturating_sub(indent).max(12);
    let mut start = Some(first);
    // A command that is broken keeps its color
    let mut is_marked = false;
    let texts = ui::wrapped(text, room).into_iter().map(|line| {
        let open = is_marked;
        is_marked ^= line.matches('`').count() % 2 == 1;
        if open { format!("`{line}") } else { line }
    });
    texts
        .map(|text| {
            let start = start
                .take()
                .unwrap_or_else(|| vec![Span::raw(" ".repeat(indent))]);
            Line::from([start, marked(&text)].concat())
        })
        .collect()
}

/// A key and its meaning, as a line of the help.
fn help_line(key: &str, meaning: &str) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!("{key:<12}"), bold(Color::Orange)),
        Span::raw(meaning.to_string()),
    ])
}

/// What a finished action says at the bottom.
#[derive(Debug, Clone, PartialEq)]
struct Notice {
    text: String,
    color: Color,
}

impl Notice {
    fn done(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            color: Color::Good,
        }
    }

    fn error(error: &Error) -> Self {
        Self {
            text: error.to_string(),
            color: Color::Bad,
        }
    }

    fn line(&self) -> Line<'static> {
        let symbol = match self.color {
            Color::Bad => ui::FAILED,
            _ => ui::DONE,
        };
        let mut spans = vec![Span::raw("  "), colored(self.color, format!("{symbol} "))];
        spans.extend(marked(&self.text.replace('\n', " ")));
        Line::from(spans)
    }
}

fn spinner(start: Instant) -> &'static str {
    match ui().animate {
        true => ui::FRAMES[(start.elapsed().as_millis() / 80) as usize % ui::FRAMES.len()],
        false => "…",
    }
}

#[cfg(test)]
fn screen(width: u16, height: u16, draw: impl FnOnce(&mut Frame)) -> String {
    let backend = ratatui::backend::TestBackend::new(width, height);
    let mut terminal = ratatui::Terminal::new(backend).unwrap();
    terminal.draw(draw).unwrap();
    let buffer = terminal.backend().buffer().clone();
    let rows = buffer.content().chunks(usize::from(width));
    let rows = rows.map(|row| {
        let row: String = row.iter().map(|cell| cell.symbol()).collect();
        row.trim_end().to_string()
    });
    rows.collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_of_the_last_minute() {
        let counts = [(900, 5), (990, 7), (1000, 7 + 16)];
        let bars = Line::from(bars::<20>(&counts, 1000)).to_string();
        assert_eq!(bars, format!("{}▁▁█", "▁".repeat(17)));
    }

    #[test]
    fn a_broken_paragraph_keeps_its_indentation_and_colors() {
        let lines = paragraph(
            vec![Span::raw("- ")],
            "Run `typo3-rust snapshot list` now",
            18,
        );
        let texts: Vec<String> = lines.iter().map(ToString::to_string).collect();
        assert_eq!(texts, ["- Run typo3-rust", "  snapshot list", "  now"]);
        assert_eq!(lines[1].spans[2].style, style(Color::Highlight));
    }

    #[test]
    fn a_feed_follows_the_end_until_somebody_scrolls() {
        let mut feed = Feed::new();
        for number in 0..20 {
            feed.add(Record::now(Event::Note {
                text: format!("note {number}"),
            }));
        }
        let draw = |feed: &mut Feed| {
            screen(40, 5, |frame| {
                feed.render(frame, frame.area(), Filter::All, "nothing");
            })
        };
        assert!(draw(&mut feed).ends_with("note 19"));
        feed.scroll(3);
        assert!(draw(&mut feed).ends_with("note 16"));
        feed.scroll(1000);
        let first = draw(&mut feed);
        assert!(first.lines().next().unwrap().ends_with("note 0"), "{first}");
        feed.scroll(-1000);
        assert!(draw(&mut feed).ends_with("note 19"));
        let none = screen(40, 5, |frame| {
            feed.render(frame, frame.area(), Filter::Problems, "nothing");
        });
        assert_eq!(none.trim(), "nothing");
    }
}
