//! Questions in the terminal, in the colors of the console.
//!
//! The terminal stays in raw mode from the first question to the last, so that nothing somebody
//! types or pastes meanwhile is lost.

use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering};

use clap::ValueEnum;
use crossterm::event::{
    self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEvent, KeyEventKind,
    KeyModifiers,
};
use crossterm::{cursor, execute, terminal};
use ratatui::text::Span;
use typo3_project::Error;

use crate::ui::{Color, terminal_width, ui, wrapped};

/// The error after Ctrl+C or Escape at a question.
pub const CANCELLED: &str = "Cancelled, nothing was changed.";

/// How many sessions there are, as one can be within another.
static SESSIONS: AtomicUsize = AtomicUsize::new(0);

/// Several questions after each other. Keys that are pressed early wait for their question.
pub struct Session;

impl Session {
    pub fn start() -> Result<Self, Error> {
        if SESSIONS.fetch_add(1, Ordering::SeqCst) == 0 {
            // Dropped if something fails, which takes everything back
            let session = Self;
            terminal::enable_raw_mode().map_err(failed)?;
            execute!(std::io::stderr(), EnableBracketedPaste, cursor::Hide).map_err(failed)?;
            return Ok(session);
        }
        Ok(Self)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if SESSIONS.fetch_sub(1, Ordering::SeqCst) == 1 {
            let _ = execute!(std::io::stderr(), cursor::Show, DisableBracketedPaste);
            let _ = terminal::disable_raw_mode();
        }
    }
}

fn failed(error: std::io::Error) -> Error {
    Error::new(format!("terminal: {error}"))
}

/// Writes lines, which need a carriage return in raw mode.
fn write(lines: &[String]) -> Result<(), Error> {
    let text: String = lines.iter().map(|line| format!("{line}\r\n")).collect();
    let mut stderr = std::io::stderr();
    let written = stderr.write_all(text.as_bytes());
    written.and_then(|()| stderr.flush()).map_err(failed)
}

/// Where a question is.
#[derive(Debug, Clone, PartialEq)]
enum State {
    Active,
    /// What is wrong with the answer.
    Wrong(String),
    Done,
    Cancelled,
}

impl State {
    fn color(&self) -> Color {
        match self {
            Self::Active => Color::Orange,
            Self::Wrong(_) => Color::Warning,
            Self::Done => Color::Muted,
            Self::Cancelled => Color::Bad,
        }
    }
}

/// What a key did to an answer.
enum Reaction {
    Nothing,
    Submit,
}

/// The part of a question that takes the answer.
trait Field {
    /// The lines below the question.
    fn lines(&self, is_active: bool, width: usize) -> Vec<String>;
    fn key(&mut self, key: KeyEvent) -> Reaction;
    fn paste(&mut self, _text: &str) {}
    fn check(&self) -> Result<(), Error> {
        Ok(())
    }
}

/// The question, the answer and the line below it, each not wider than the terminal.
fn frame(question: &str, field: &dyn Field, state: &State, width: usize) -> Vec<String> {
    let paint = |text: &str| ui().err.paint(state.color(), text);
    let symbol = match state {
        State::Active => paint("◆"),
        State::Wrong(_) => paint("▲"),
        State::Done => ui().err.paint(Color::Good, "◇"),
        State::Cancelled => paint("■"),
    };
    let room = width.saturating_sub(4).max(8);
    let break_lines = |text: &str| {
        let lines = text.lines().flat_map(|line| wrapped(line, room));
        lines.collect::<Vec<_>>()
    };
    let mut lines = Vec::new();
    for (index, line) in break_lines(question).into_iter().enumerate() {
        let start = if index == 0 {
            symbol.clone()
        } else {
            paint("│")
        };
        lines.push(format!("{start}  {line}"));
    }
    let is_active = matches!(state, State::Active | State::Wrong(_));
    for line in field.lines(is_active, room) {
        lines.push(format!("{}  {line}", paint("│")));
    }
    match state {
        State::Active => lines.push(paint("└")),
        State::Done => lines.push(paint("│")),
        State::Cancelled => lines.push(format!("{}  {}", paint("└"), paint("Cancelled"))),
        State::Wrong(message) => {
            for (index, line) in break_lines(message).into_iter().enumerate() {
                let start = if index == 0 { "└" } else { " " };
                lines.push(format!("{}  {}", paint(start), paint(&line)));
            }
        }
    }
    lines
}

/// Shows a question until it is answered.
fn ask(question: &str, field: &mut dyn Field) -> Result<(), Error> {
    let _session = Session::start()?;
    let mut state = State::Active;
    let mut shown: Vec<String> = Vec::new();
    loop {
        let width = terminal_width();
        let lines = frame(question, field, &state, width);
        if lines != shown {
            // A smaller terminal has broken the lines
            let rows = shown
                .iter()
                .map(|line| visible_width(line).div_ceil(width.max(1)).max(1));
            let rows: usize = rows.sum();
            if rows > 0 {
                let up = u16::try_from(rows).unwrap_or(u16::MAX);
                let clear = terminal::Clear(terminal::ClearType::FromCursorDown);
                execute!(std::io::stderr(), cursor::MoveToPreviousLine(up), clear)
                    .map_err(failed)?;
            }
            write(&lines)?;
            shown = lines;
        }
        match state {
            State::Done => return Ok(()),
            State::Cancelled => return Err(Error::new(CANCELLED)),
            _ => {}
        }
        match event::read().map_err(failed)? {
            Event::Paste(text) => {
                field.paste(&text);
                state = State::Active;
            }
            Event::Key(key) if key.kind != KeyEventKind::Release => {
                let is_control = key.modifiers.contains(KeyModifiers::CONTROL);
                state = match (key.code, is_control) {
                    (KeyCode::Esc, _) | (KeyCode::Char('c' | 'd'), true) => State::Cancelled,
                    _ => match field.key(as_enter(key)) {
                        Reaction::Nothing => State::Active,
                        Reaction::Submit => match field.check() {
                            Ok(()) => State::Done,
                            Err(error) => State::Wrong(error.to_string()),
                        },
                    },
                };
            }
            _ => {}
        }
    }
}

/// Enter that was pressed before the terminal was in raw mode comes as a line feed, which is
/// Ctrl+J.
fn as_enter(key: KeyEvent) -> KeyEvent {
    match key.code == KeyCode::Char('j') && key.modifiers == KeyModifiers::CONTROL {
        true => KeyEvent::from(KeyCode::Enter),
        false => key,
    }
}

/// The columns a text needs, without its colors.
fn visible_width(text: &str) -> usize {
    let mut plain = String::new();
    let mut characters = text.chars();
    while let Some(c) = characters.next() {
        if c == '\x1b' {
            characters.by_ref().find(char::is_ascii_alphabetic);
        } else {
            plain.push(c);
        }
    }
    Span::raw(plain).width()
}

type Check<'a> = &'a dyn Fn(&str) -> Result<(), Error>;

struct Text<'a> {
    value: Vec<char>,
    cursor: usize,
    /// The answer if nothing is typed.
    default: &'a str,
    is_hidden: bool,
    check: Check<'a>,
}

impl Text<'_> {
    fn answer(&self) -> String {
        match self.value.is_empty() {
            true => self.default.to_string(),
            false => self.value.iter().collect(),
        }
    }

    fn insert(&mut self, c: char) {
        self.value.insert(self.cursor, c);
        self.cursor += 1;
    }

    /// Where the word before the cursor begins.
    fn word(&self) -> usize {
        let before = &self.value[..self.cursor];
        let end = before
            .iter()
            .rposition(|c| *c != ' ')
            .map_or(0, |end| end + 1);
        before[..end]
            .iter()
            .rposition(|c| *c == ' ')
            .map_or(0, |space| space + 1)
    }
}

impl Field for Text<'_> {
    fn lines(&self, is_active: bool, width: usize) -> Vec<String> {
        let depth = ui().err;
        let muted = |text: &str| depth.paint(Color::Muted, text);
        if !is_active {
            return vec![match (self.is_hidden, self.value.is_empty()) {
                // Not even its length
                (true, false) => muted("▪▪▪▪▪▪▪▪"),
                _ => muted(&self.answer()),
            }];
        }
        let marked = |c: char| match depth {
            crate::ui::Depth::None => format!("{c}▏"),
            _ => format!("\x1b[7m{c}\x1b[27m"),
        };
        if self.value.is_empty() {
            let default = match self.default {
                "" => String::new(),
                default => format!("{default} (default)"),
            };
            let mut characters = default.chars();
            let first = marked(characters.next().unwrap_or(' '));
            return vec![format!("{first}{}", muted(characters.as_str()))];
        }
        let mut lines = vec![String::new()];
        let mut used = 0;
        let characters = self.value.iter().chain([&' ']).enumerate();
        for (index, c) in characters {
            let c = if self.is_hidden && index < self.value.len() {
                '▪'
            } else {
                *c
            };
            let columns = Span::raw(c.to_string()).width();
            if used + columns > width {
                lines.push(String::new());
                used = 0;
            }
            used += columns;
            if let Some(line) = lines.last_mut() {
                match index == self.cursor {
                    true => line.push_str(&marked(c)),
                    false => line.push(c),
                }
            }
        }
        lines
    }

    fn key(&mut self, key: KeyEvent) -> Reaction {
        let is_control = key.modifiers.contains(KeyModifiers::CONTROL);
        let is_word = is_control || key.modifiers.contains(KeyModifiers::ALT);
        match key.code {
            KeyCode::Enter => return Reaction::Submit,
            KeyCode::Char('a') if is_control => self.cursor = 0,
            KeyCode::Char('e') if is_control => self.cursor = self.value.len(),
            KeyCode::Char('u') if is_control => {
                self.value.drain(..self.cursor);
                self.cursor = 0;
            }
            KeyCode::Char('w') if is_control => {
                let start = self.word();
                self.value.drain(start..self.cursor);
                self.cursor = start;
            }
            KeyCode::Backspace if is_word => {
                let start = self.word();
                self.value.drain(start..self.cursor);
                self.cursor = start;
            }
            KeyCode::Char(c) if !is_word => self.insert(c),
            KeyCode::Backspace if self.cursor > 0 => {
                self.cursor -= 1;
                self.value.remove(self.cursor);
            }
            KeyCode::Delete if self.cursor < self.value.len() => {
                self.value.remove(self.cursor);
            }
            KeyCode::Left => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Right => self.cursor = (self.cursor + 1).min(self.value.len()),
            KeyCode::Home => self.cursor = 0,
            KeyCode::End => self.cursor = self.value.len(),
            _ => {}
        }
        Reaction::Nothing
    }

    /// A line break at the end of a pasted text is not an answer yet.
    fn paste(&mut self, text: &str) {
        for c in text.trim_end_matches(['\r', '\n']).chars() {
            self.insert(if c.is_control() { ' ' } else { c });
        }
    }

    fn check(&self) -> Result<(), Error> {
        (self.check)(&self.answer())
    }
}

struct Select {
    /// Name and explanation.
    options: Vec<(String, String)>,
    chosen: usize,
}

impl Field for Select {
    fn lines(&self, is_active: bool, width: usize) -> Vec<String> {
        let depth = ui().err;
        if !is_active {
            let name = self.options.get(self.chosen).map(|(name, _)| name.as_str());
            return vec![depth.paint(Color::Muted, name.unwrap_or_default())];
        }
        let mut lines = Vec::new();
        for (index, (name, hint)) in self.options.iter().enumerate() {
            let (symbol, name) = match index == self.chosen {
                true => (
                    depth.paint(Color::Orange, "●"),
                    depth.bold(&depth.paint(Color::Highlight, name)),
                ),
                false => (depth.paint(Color::Muted, "○"), name.clone()),
            };
            // Below the name if there is no room next to it
            let start = format!("{symbol} {name}");
            let taken = visible_width(&start) + 2;
            if hint.is_empty() {
                lines.push(start);
            } else if taken + hint.chars().count() <= width {
                lines.push(format!("{start}  {}", depth.paint(Color::Muted, hint)));
            } else {
                lines.push(start);
                for line in wrapped(hint, width.saturating_sub(2)) {
                    lines.push(format!("  {}", depth.paint(Color::Muted, &line)));
                }
            }
        }
        lines
    }

    fn key(&mut self, key: KeyEvent) -> Reaction {
        let last = self.options.len().saturating_sub(1);
        match key.code {
            KeyCode::Enter => return Reaction::Submit,
            KeyCode::Up | KeyCode::Char('k') => self.chosen = self.chosen.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => self.chosen = (self.chosen + 1).min(last),
            KeyCode::Home => self.chosen = 0,
            KeyCode::End => self.chosen = last,
            _ => {}
        }
        Reaction::Nothing
    }
}

struct Confirm {
    is_yes: bool,
}

impl Field for Confirm {
    fn lines(&self, is_active: bool, _: usize) -> Vec<String> {
        let depth = ui().err;
        if !is_active {
            let answer = if self.is_yes { "Yes" } else { "No" };
            return vec![depth.paint(Color::Muted, answer)];
        }
        let option = |name: &str, is_chosen: bool| match is_chosen {
            true => format!(
                "{} {}",
                depth.paint(Color::Orange, "●"),
                depth.bold(&depth.paint(Color::Highlight, name))
            ),
            false => format!("{} {name}", depth.paint(Color::Muted, "○")),
        };
        vec![format!(
            "{}   {}",
            option("Yes", self.is_yes),
            option("No", !self.is_yes)
        )]
    }

    fn key(&mut self, key: KeyEvent) -> Reaction {
        match key.code {
            KeyCode::Enter => return Reaction::Submit,
            KeyCode::Char('y' | 'Y') => {
                self.is_yes = true;
                return Reaction::Submit;
            }
            KeyCode::Char('n' | 'N') => {
                self.is_yes = false;
                return Reaction::Submit;
            }
            KeyCode::Left | KeyCode::Right | KeyCode::Up | KeyCode::Down | KeyCode::Tab => {
                self.is_yes = !self.is_yes;
            }
            _ => {}
        }
        Reaction::Nothing
    }
}

/// The first line above some questions.
pub fn intro(title: &str) -> Result<(), Error> {
    let paint = |text: &str| ui().err.paint(Color::Muted, text);
    let title = format!("{}  {}", paint("┌"), ui().err.bold(title));
    write(&[title, paint("│")])
}

pub fn outro(text: &str) -> Result<(), Error> {
    let start = ui().err.paint(Color::Muted, "└");
    write(&[format!("{start}  {}", ui().err.text(text)), String::new()])
}

/// Asks for a text; `check` says what is wrong with it.
pub fn text(
    question: &str,
    default: &str,
    check: impl Fn(&str) -> Result<(), Error>,
) -> Result<String, Error> {
    let mut field = Text {
        value: Vec::new(),
        cursor: 0,
        default,
        is_hidden: false,
        check: &check,
    };
    ask(question, &mut field)?;
    Ok(field.answer())
}

/// Asks for one of the values of an option.
pub fn choice<T: ValueEnum>(question: &str) -> Result<T, Error> {
    let options = T::value_variants().iter().filter_map(|value| {
        let help = value.to_possible_value()?.get_help()?.to_string();
        let (label, hint) = help.split_once(": ").unwrap_or((&help, ""));
        Some((value.clone(), label.to_string(), hint.to_string()))
    });
    select(question, options.collect())
}

/// Asks for one of several values, each with a name and an explanation.
pub fn select<T>(question: &str, options: Vec<(T, String, String)>) -> Result<T, Error> {
    let (mut values, mut texts) = (Vec::new(), Vec::new());
    for (value, name, hint) in options {
        values.push(value);
        texts.push((name, hint));
    }
    if values.is_empty() {
        return Err("There is nothing to choose from.".into());
    }
    let mut field = Select {
        options: texts,
        chosen: 0,
    };
    ask(question, &mut field)?;
    Ok(values.swap_remove(field.chosen))
}

pub fn yes_or_no(question: &str, default: bool) -> Result<bool, Error> {
    let mut field = Confirm { is_yes: default };
    ask(question, &mut field)?;
    Ok(field.is_yes)
}

/// Asks twice for a password, which is not shown. It may be empty.
pub fn password(question: &str) -> Result<String, Error> {
    let _session = Session::start()?;
    let once = |question: &str, check: Check| {
        let mut field = Text {
            value: Vec::new(),
            cursor: 0,
            default: "",
            is_hidden: true,
            check,
        };
        ask(question, &mut field)?;
        Ok::<_, Error>(field.answer())
    };
    loop {
        let first = once(question, &|_| Ok(()))?;
        if first.is_empty() || first == once("Once more", &|_| Ok(()))? {
            return Ok(first);
        }
        let paint = |color, text: &str| ui().err.paint(color, text);
        write(&[
            format!("{}  The two passwords differ.", paint(Color::Warning, "▲")),
            paint(Color::Muted, "│"),
        ])?;
    }
}

/// Asks for permission. `--yes` is the answer without a question, and without a terminal the error
/// says so.
pub fn confirm(question: &str, default: bool) -> Result<bool, Error> {
    if ui().yes {
        return Ok(true);
    }
    if !ui().interactive {
        return Err(Error::new(format!("{question} There is nobody to ask."))
            .next("`--yes` answers with yes."));
    }
    yes_or_no(question, default)
}

/// Waits for Enter.
pub fn pause(text: &str) -> Result<(), Error> {
    crate::ui::next(text);
    let _session = Session::start()?;
    loop {
        if let Event::Key(key) = event::read().map_err(failed)?
            && matches!(
                as_enter(key).code,
                KeyCode::Enter | KeyCode::Esc | KeyCode::Char('c' | 'q')
            )
        {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text<'a>(default: &'a str, check: Check<'a>) -> Text<'a> {
        Text {
            value: Vec::new(),
            cursor: 0,
            default,
            is_hidden: false,
            check,
        }
    }

    #[test]
    fn editing_a_text() {
        let mut field = text("default", &|_| Ok(()));
        assert_eq!(field.answer(), "default");
        field.paste("one two\tthree\r\n");
        assert_eq!(field.answer(), "one two three");
        let mut press = |code, modifiers| {
            field.key(KeyEvent::new(code, modifiers));
            field.answer()
        };
        let (none, control) = (KeyModifiers::NONE, KeyModifiers::CONTROL);
        assert_eq!(press(KeyCode::Char('w'), control), "one two ");
        assert_eq!(press(KeyCode::Backspace, none), "one two");
        press(KeyCode::Left, none);
        assert_eq!(press(KeyCode::Char('ö'), none), "one twöo");
        press(KeyCode::Home, none);
        assert_eq!(press(KeyCode::Backspace, none), "one twöo");
        assert_eq!(press(KeyCode::Delete, none), "ne twöo");
        press(KeyCode::End, none);
        assert_eq!(press(KeyCode::Char('u'), control), "default");
    }

    #[test]
    fn no_line_is_wider_than_the_terminal() {
        let long = "a question with many words that does not fit into one line of a terminal";
        let mut field = text("", &|_| Ok(()));
        field.paste(&"日本 text ".repeat(20));
        let select = Select {
            options: vec![
                ("Name".into(), long.into()),
                ("Other".into(), String::new()),
            ],
            chosen: 0,
        };
        for width in [24, 40, 80] {
            for field in [&field as &dyn Field, &select] {
                for state in [State::Active, State::Wrong(long.into())] {
                    let lines = frame(long, field, &state, width);
                    for line in &lines {
                        assert!(visible_width(line) <= width, "{width}: {line}");
                    }
                    // Words stay whole
                    let words: Vec<&str> = lines.iter().flat_map(|line| line.split(' ')).collect();
                    assert!(
                        long.split(' ').all(|word| words.contains(&word)),
                        "{lines:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_password_is_not_shown() {
        let mut field = text("", &|_| Ok(()));
        field.is_hidden = true;
        field.paste("secret");
        for is_active in [true, false] {
            let lines = field.lines(is_active, 40).concat();
            assert!(
                !lines.contains(['s', 'e', 'c']) && lines.contains('▪'),
                "{lines}"
            );
        }
    }
}
