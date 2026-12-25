//! How the console looks: colors, symbols, messages, steps with a spinner. All commands use it.
//!
//! Results go to standard output, everything about the way there to standard error.

use std::io::{IsTerminal, Write};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::{Value as Json, json};
use typo3_project::Error;

/// The colors of the banner, and green, yellow and red for states.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Color {
    Orange,
    Rust,
    Highlight,
    Muted,
    Good,
    Warning,
    Bad,
}

impl Color {
    pub const fn rgb(self) -> (u8, u8, u8) {
        match self {
            Color::Orange => (0xff, 0x8a, 0x4c),
            Color::Rust => (0xe4, 0x57, 0x2e),
            Color::Highlight => (0xff, 0xb0, 0x66),
            Color::Muted => (0x8c, 0x85, 0x80),
            Color::Good => (0x5f, 0xb8, 0x7a),
            Color::Warning => (0xe0, 0xaf, 0x2f),
            Color::Bad => (0xf0, 0x4f, 0x6b),
        }
    }

    /// The nearest color of a terminal with 256 colors.
    pub const fn indexed(self) -> u8 {
        match self {
            Color::Orange => 209,
            Color::Rust => 166,
            Color::Highlight => 215,
            Color::Muted => 245,
            Color::Good => 71,
            Color::Warning => 178,
            Color::Bad => 204,
        }
    }
}

pub const DONE: &str = "✔";
pub const FAILED: &str = "✖";
pub const ATTENTION: &str = "▲";
pub const RUNNING: &str = "●";
pub const STOPPED: &str = "○";
pub const NEXT: &str = "→";
pub const FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

/// The name as two lines of half blocks.
pub const LOGOTYPE: [&str; 2] = [
    "▀█▀ █▄█ █▀█ █▀█ ▀██   █▀█ █ █ █▀▀ ▀█▀",
    " █   █  █▀▀ █▄█ ▄▄█   █▀▄ █▄█ ▄▄█  █ ",
];

/// How many colors a terminal shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Depth {
    None,
    Indexed,
    True,
}

impl Depth {
    fn detect(is_terminal: bool) -> Self {
        let variable = |name: &str| std::env::var(name).unwrap_or_default();
        if !is_terminal || !variable("NO_COLOR").is_empty() || variable("TERM") == "dumb" {
            return Self::None;
        }
        match variable("COLORTERM").as_str() {
            "truecolor" | "24bit" => Self::True,
            _ => Self::Indexed,
        }
    }

    pub fn paint(self, color: Color, text: &str) -> String {
        match self {
            Self::None => text.to_string(),
            Self::Indexed => format!("\x1b[38;5;{}m{text}\x1b[39m", color.indexed()),
            Self::True => {
                let (r, g, b) = color.rgb();
                format!("\x1b[38;2;{r};{g};{b}m{text}\x1b[39m")
            }
        }
    }

    pub fn bold(self, text: &str) -> String {
        match self {
            Self::None => text.to_string(),
            _ => format!("\x1b[1m{text}\x1b[22m"),
        }
    }

    /// A text with commands and names in backticks, which become a color.
    pub fn text(self, text: &str) -> String {
        if self == Self::None {
            return text.to_string();
        }
        let parts = text.split('`').enumerate().map(|(index, part)| {
            if index % 2 == 1 {
                self.paint(Color::Highlight, part)
            } else {
                part.to_string()
            }
        });
        parts.collect()
    }

    /// The logotype with the gradient of the banner.
    pub fn logotype(self) -> String {
        let lines = LOGOTYPE.map(|line| {
            let width = line.chars().count();
            let letters = line.chars().enumerate().map(|(column, letter)| {
                let position = column as f32 / width as f32;
                match self {
                    Self::None => letter.to_string(),
                    Self::Indexed if position < 0.35 => {
                        self.paint(Color::Highlight, &letter.to_string())
                    }
                    Self::Indexed if position < 0.7 => {
                        self.paint(Color::Orange, &letter.to_string())
                    }
                    Self::Indexed => self.paint(Color::Rust, &letter.to_string()),
                    Self::True => {
                        let (r, g, b) = gradient(position);
                        format!("\x1b[38;2;{r};{g};{b}m{letter}\x1b[39m")
                    }
                }
            });
            format!("  {}", letters.collect::<String>())
        });
        lines.join("\n")
    }
}

/// The gradient of the banner, from 0 to 1.
pub fn gradient(position: f32) -> (u8, u8, u8) {
    let (from, to) = (Color::Highlight.rgb(), Color::Rust.rgb());
    let mix = |from: u8, to: u8| {
        (f32::from(from) + (f32::from(to) - f32::from(from)) * position.clamp(0.0, 1.0)) as u8
    };
    (mix(from.0, to.0), mix(from.1, to.1), mix(from.2, to.2))
}

/// What the options and the environment say about the output.
#[derive(Debug, Clone, Copy)]
pub struct Ui {
    pub json: bool,
    /// Answers questions with yes.
    pub yes: bool,
    pub animate: bool,
    /// Whether somebody can answer questions.
    pub interactive: bool,
    pub out: Depth,
    pub err: Depth,
}

static UI: OnceLock<Ui> = OnceLock::new();

/// Called once, with the global options.
pub fn setup(json: bool, yes: bool, no_animation: bool) {
    let (input, output, error) = (
        std::io::stdin().is_terminal(),
        std::io::stdout().is_terminal(),
        std::io::stderr().is_terminal(),
    );
    let err = Depth::detect(error);
    let is_off = std::env::var("TYPO3_RUST_ANIMATION").is_ok_and(|value| value == "0");
    let _ = UI.set(Ui {
        json,
        yes,
        animate: error && err != Depth::None && !no_animation && !is_off && !json,
        interactive: input && error && !json,
        out: Depth::detect(output),
        err,
    });
}

pub fn ui() -> &'static Ui {
    UI.get_or_init(|| Ui {
        json: false,
        yes: false,
        animate: false,
        interactive: false,
        out: Depth::None,
        err: Depth::None,
    })
}

/// Whether there is a line of a spinner, which other messages have to replace.
static SPINNER: Mutex<bool> = Mutex::new(false);

fn terminal() -> MutexGuard<'static, bool> {
    SPINNER.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Writes a line to standard error, above a running spinner.
fn line(text: &str) {
    let mut has_spinner = terminal();
    let clear = if *has_spinner { "\r\x1b[K" } else { "" };
    *has_spinner = false;
    let _ = writeln!(std::io::stderr(), "{clear}{text}");
}

fn message(color: Color, symbol: &str, text: &str) {
    let ui = ui();
    if ui.json {
        return;
    }
    if ui.err == Depth::None {
        return line(text);
    }
    let mut lines = Vec::new();
    for line in text.lines() {
        lines.extend(wrapped(line, terminal_width().saturating_sub(5)));
    }
    let text = ui.err.text(&lines.join("\n    "));
    line(&format!("  {} {text}", ui.err.paint(color, symbol)));
}

/// Something is finished.
pub fn done(text: &str) {
    message(Color::Good, DONE, text);
}

/// Something worth knowing.
pub fn note(text: &str) {
    message(Color::Muted, "·", text);
}

pub fn warning(text: &str) {
    if ui().err == Depth::None {
        message(Color::Warning, "", &format!("WARNING: {text}"));
    } else {
        message(Color::Warning, ATTENTION, text);
    }
}

/// What to do now.
pub fn next(text: &str) {
    message(Color::Orange, NEXT, text);
}

/// The result of a command: `json` with `--json`, else `text`, if it is not empty.
pub fn result(json: Json, text: &str) {
    if ui().json {
        println!("{json:#}");
    } else if !text.is_empty() {
        println!("{text}");
    }
}

/// The error a command ends with.
pub fn error(error: &Error) {
    let ui = ui();
    if ui.json {
        println!(
            "{:#}",
            json!({"error": error.message, "next": error.next.as_ref()})
        );
        return;
    }
    if ui.err == Depth::None {
        line(&error.message);
        if let Some(next) = &error.next {
            line(next);
        }
        return;
    }
    line("");
    message(Color::Bad, FAILED, &error.message);
    if let Some(next) = &error.next {
        message(Color::Orange, NEXT, next);
    }
}

/// "0.4 s", or "12 ms" for something short.
pub fn duration(duration: Duration) -> String {
    match duration.as_millis() {
        0..1000 => format!("{} ms", duration.as_millis()),
        1000..60_000 => format!("{:.1} s", duration.as_secs_f32()),
        _ => format!(
            "{} min {} s",
            duration.as_secs() / 60,
            duration.as_secs() % 60
        ),
    }
}

/// A bar such as "━━━━──── 12/340".
pub fn bar(done: u32, total: u32) -> String {
    const WIDTH: u32 = 16;
    let filled = (done * WIDTH).checked_div(total).unwrap_or(0).min(WIDTH);
    let part = |symbol: &str, length: u32| symbol.repeat(length as usize);
    format!(
        "{}{} {done}/{total}",
        part("━", filled),
        part("─", WIDTH - filled)
    )
}

/// Something that takes a while, with a spinner on a terminal.
pub struct Step {
    start: Instant,
    spinner: Option<(mpsc::Sender<String>, JoinHandle<()>)>,
}

impl Step {
    pub fn start(label: &str) -> Self {
        let ui = ui();
        let spinner = ui.animate.then(|| {
            let (sender, labels) = mpsc::channel::<String>();
            let mut label = label.to_string();
            let thread = std::thread::spawn(move || {
                // What is done at once needs no spinner
                let mut wait = Duration::from_millis(150);
                for frame in FRAMES.iter().cycle() {
                    let deadline = Instant::now() + wait;
                    loop {
                        match labels
                            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                        {
                            Ok(new) => label = new,
                            Err(RecvTimeoutError::Timeout) => break,
                            Err(RecvTimeoutError::Disconnected) => return,
                        }
                    }
                    wait = Duration::from_millis(80);
                    let mut has_spinner = terminal();
                    *has_spinner = true;
                    let mut stderr = std::io::stderr();
                    let line = clipped(&label, terminal_width().saturating_sub(5));
                    let _ = write!(
                        stderr,
                        "\r\x1b[K  {} {}",
                        ui.err.paint(Color::Orange, frame),
                        ui.err.text(&line)
                    );
                    let _ = stderr.flush();
                }
            });
            (sender, thread)
        });
        Self {
            start: Instant::now(),
            spinner,
        }
    }

    /// Shows another text next to the spinner.
    pub fn update(&self, label: &str) {
        if let Some((sender, _)) = &self.spinner {
            let _ = sender.send(label.to_string());
        }
    }

    /// Ends the spinner and says what was done and how long it took.
    pub fn done(mut self, text: &str) {
        let elapsed = self.start.elapsed();
        self.stop();
        let ui = ui();
        if ui.err == Depth::None || elapsed < Duration::from_millis(100) {
            return done(text);
        }
        done(&format!(
            "{text}  {}",
            ui.err.paint(Color::Muted, &duration(elapsed))
        ));
    }

    fn stop(&mut self) {
        if let Some((sender, thread)) = self.spinner.take() {
            drop(sender);
            let _ = thread.join();
            let mut has_spinner = terminal();
            if std::mem::take(&mut *has_spinner) {
                let _ = write!(std::io::stderr(), "\r\x1b[K");
            }
        }
    }
}

impl Drop for Step {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn terminal_width() -> usize {
    crossterm::terminal::size().map_or(80, |(columns, _)| columns.into())
}

/// A line broken at words where it is too long, or within a word that is longer than a line.
pub fn wrapped(line: &str, width: usize) -> Vec<String> {
    let mut rest: Vec<char> = line.replace('\t', "    ").chars().collect();
    let mut lines = Vec::new();
    // Colors take no room
    let length = |text: &[char]| visible(&text.iter().collect::<String>());
    while length(&rest) > width.max(1) {
        let mut end = (0..=rest.len())
            .take_while(|end| length(&rest[..*end]) <= width.max(1))
            .last()
            .unwrap_or(1);
        let next_is_space = rest.get(end) == Some(&' ');
        let space = rest[..end].iter().rposition(|c| *c == ' ');
        if let Some(space) = space.filter(|space| !next_is_space && *space > end / 3) {
            end = space;
        }
        let next = rest.split_off(end.max(1));
        lines.push(rest.iter().collect::<String>().trim_end().to_string());
        rest = next.into_iter().skip_while(|c| *c == ' ').collect();
    }
    lines.push(rest.into_iter().collect());
    lines
}

/// The number of characters a terminal shows of a text with colors and backticks.
fn visible(text: &str) -> usize {
    let mut is_code = false;
    let shown = text.chars().filter(|c| match c {
        '\x1b' => {
            is_code = true;
            false
        }
        _ if is_code => {
            is_code = !c.is_ascii_alphabetic();
            false
        }
        c => *c != '`',
    });
    shown.count()
}

/// A path that is too long loses its middle: its beginning and its end say more.
pub fn shortened(path: &str, width: usize) -> String {
    let length = path.chars().count();
    if length <= width {
        return path.to_string();
    }
    let end = (width * 2 / 3).min(width.saturating_sub(1));
    let start = width.saturating_sub(end + 1);
    let characters: Vec<char> = path.chars().collect();
    let (start, end) = (&characters[..start], &characters[length - end..]);
    format!("{}…{}", String::from_iter(start), String::from_iter(end))
}

/// The first characters of a text, with "…" if there are more.
pub fn clipped(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_string();
    }
    let start: String = text.chars().take(width.saturating_sub(1)).collect();
    start + "…"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_without_color_stay_as_they_are() {
        let text = "Run `typo3-rust new`.";
        assert_eq!(Depth::None.text(text), text);
        assert_eq!(
            Depth::Indexed.text(text),
            "Run \x1b[38;5;215mtypo3-rust new\x1b[39m."
        );
        assert_eq!(
            Depth::None.logotype(),
            format!("  {}\n  {}", LOGOTYPE[0], LOGOTYPE[1])
        );
    }

    #[test]
    fn the_lines_of_the_logotype_have_the_same_width() {
        assert_eq!(LOGOTYPE[0].chars().count(), LOGOTYPE[1].chars().count());
    }

    #[test]
    fn durations_are_short() {
        for (millis, text) in [
            (12, "12 ms"),
            (999, "999 ms"),
            (1500, "1.5 s"),
            (75_000, "1 min 15 s"),
        ] {
            assert_eq!(duration(Duration::from_millis(millis)), text);
        }
    }

    #[test]
    fn long_lines_break_at_words() {
        assert_eq!(wrapped("one two three", 9), ["one two", "three"]);
        assert_eq!(wrapped("one two", 3), ["one", "two"]);
        assert_eq!(wrapped("abcdefghij", 4), ["abcd", "efgh", "ij"]);
        assert_eq!(wrapped("    indented", 20), ["    indented"]);
        assert_eq!(wrapped("a `typo3-rust` b", 14), ["a `typo3-rust` b"]);
        assert_eq!(
            wrapped("\x1b[1mone\x1b[0m two", 7),
            ["\x1b[1mone\x1b[0m two"]
        );
        assert_eq!(wrapped("", 20), [""]);
    }

    #[test]
    fn paths_lose_their_middle() {
        assert_eq!(shortened("/a/b", 4), "/a/b");
        assert_eq!(shortened("/users/me/projects/shop", 13), "/use…cts/shop");
    }

    #[test]
    fn long_texts_are_clipped() {
        assert_eq!(clipped("abc", 3), "abc");
        assert_eq!(clipped("abcd", 3), "ab…");
    }
}
