//! `OutputFormatter`: tags such as `<info>` and `<fg=red>` as colors, or without them.

use std::cell::{Cell, RefCell};

use typo3_php::pcre::preg_match_all;
use unicode_width::UnicodeWidthChar;

use crate::text::{regex_error, width};
use crate::{Error, ErrorKind, Result};

const COLORS: [&str; 10] = [
    "black", "red", "green", "yellow", "blue", "magenta", "cyan", "white", "", "default",
];
const BRIGHT_COLORS: [&str; 8] = [
    "gray",
    "bright-red",
    "bright-green",
    "bright-yellow",
    "bright-blue",
    "bright-magenta",
    "bright-cyan",
    "bright-white",
];
const OPTIONS: [(&str, u8, u8); 5] = [
    ("bold", 1, 22),
    ("underscore", 4, 24),
    ("blink", 5, 25),
    ("reverse", 7, 27),
    ("conceal", 8, 28),
];

/// `OutputFormatterStyle`: the codes in front of a text and after it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Color {
    set: Vec<String>,
    unset: Vec<String>,
    link: Option<String>,
}

fn invalid<T>(message: String) -> Result<T> {
    Err(Error::new(ErrorKind::InvalidArgument, message))
}

fn color_code(color: &str, is_background: bool) -> Result<String> {
    let normal = if is_background { "4" } else { "3" };
    if let Some(hex) = color.strip_prefix('#') {
        let hex = match hex.len() {
            3 => hex.chars().flat_map(|c| [c, c]).collect(),
            _ => hex.to_string(),
        };
        let part = |start: usize| u8::from_str_radix(hex.get(start..start + 2)?, 16).ok();
        return match (hex.len(), part(0), part(2), part(4)) {
            (6, Some(red), Some(green), Some(blue)) => {
                Ok(format!("{normal}8;2;{red};{green};{blue}"))
            }
            _ => invalid(format!("Invalid \"#{hex}\" color.")),
        };
    }
    let position = |names: &[&str]| names.iter().position(|name| *name == color);
    if let Some(position) = position(&COLORS) {
        return Ok(format!("{normal}{position}"));
    }
    if let Some(position) = position(&BRIGHT_COLORS) {
        return Ok(format!(
            "{}{position}",
            if is_background { "10" } else { "9" }
        ));
    }
    let names = COLORS.iter().filter(|name| !name.is_empty());
    let names: Vec<&str> = names.chain(&BRIGHT_COLORS).copied().collect();
    invalid(format!(
        "Invalid \"{color}\" color; expected one of ({}).",
        names.join(", ")
    ))
}

impl Color {
    fn new(foreground: &str, background: &str, options: &[&str]) -> Result<Self> {
        let mut style = Self::default();
        for (color, is_background, unset) in [(foreground, false, "39"), (background, true, "49")] {
            if !color.is_empty() {
                style.set.push(color_code(color, is_background)?);
                style.unset.push(unset.into());
            }
        }
        let mut chosen: Vec<&str> = Vec::new();
        for option in options {
            let Some((_, set, unset)) = OPTIONS.iter().find(|(name, ..)| name == option) else {
                let names: Vec<&str> = OPTIONS.iter().map(|(name, ..)| *name).collect();
                return invalid(format!(
                    "Invalid option specified: \"{option}\". Expected one of ({}).",
                    names.join(", ")
                ));
            };
            if !chosen.contains(option) {
                chosen.push(option);
                style.set.push(set.to_string());
                style.unset.push(unset.to_string());
            }
        }
        Ok(style)
    }

    fn apply(&self, text: &str) -> String {
        let text = match &self.link {
            Some(link) => format!("\x1b]8;;{link}\x1b\\{text}\x1b]8;;\x1b\\"),
            None => text.to_string(),
        };
        match self.set.is_empty() {
            true => text,
            false => format!(
                "\x1b[{}m{text}\x1b[{}m",
                self.set.join(";"),
                self.unset.join(";")
            ),
        }
    }

    /// `createStyleFromString()`, `None` for what is no style.
    pub fn of_tag(tag: &str) -> Result<Option<Self>> {
        let lower = tag.to_lowercase();
        let named = match lower.as_str() {
            "error" => Some(("white", "red")),
            "info" => Some(("green", "")),
            "comment" => Some(("yellow", "")),
            "question" => Some(("black", "cyan")),
            _ => None,
        };
        if let Some((foreground, background)) = named {
            return Self::new(foreground, background, &[]).map(Some);
        }
        let parts = preg_match_all(b"/([^=]+)=([^;]+)(;|$)/", tag.as_bytes());
        let parts = parts.map_err(regex_error)?;
        if parts.is_empty() {
            return Ok(None);
        }
        let (mut foreground, mut background) = (String::new(), String::new());
        let (mut options, mut link) = (Vec::new(), None);
        for part in &parts {
            let group =
                |index| String::from_utf8_lossy(part.get(index).unwrap_or(b"")).into_owned();
            let (name, value) = (group(1).to_lowercase(), group(2));
            match name.as_str() {
                "fg" => foreground = value.to_lowercase(),
                "bg" => background = value.to_lowercase(),
                "href" => link = Some(value.replace("\\<", "<").replace("\\>", ">")),
                "options" => {
                    let value = value.to_lowercase();
                    let names = value.split([',', ';']).filter(|name| !name.is_empty());
                    options.extend(names.map(str::to_string));
                }
                _ => return Ok(None),
            }
        }
        let options: Vec<&str> = options.iter().map(String::as_str).collect();
        let mut style = Self::new(&foreground, &background, &options)?;
        style.link = link;
        Ok(Some(style))
    }
}

/// A tag of a message: its place, whether it opens, and its content.
pub(crate) struct Tag<'m> {
    pub start: usize,
    pub text: &'m str,
    pub is_open: bool,
    pub content: &'m str,
}

pub(crate) fn tags(message: &str) -> Result<Vec<Tag<'_>>> {
    let pattern = b"#(?<!\\\\)<(([a-z](?:[^\\\\<>]++ | \\\\.)*+) | /([a-z][^<>]*+)?)>#ix";
    let found = preg_match_all(pattern, message.as_bytes()).map_err(regex_error)?;
    let tags = found.iter().filter_map(|found| {
        let (start, end) = found.span(0)?;
        let is_open = message.as_bytes().get(start + 1) != Some(&b'/');
        let content = found.span(if is_open { 1 } else { 3 });
        Some(Tag {
            start,
            text: message.get(start..end)?,
            is_open,
            content: content
                .and_then(|(start, end)| message.get(start..end))
                .unwrap_or(""),
        })
    });
    Ok(tags.collect())
}

/// `OutputFormatter::escape()`.
pub fn escape(text: &str) -> String {
    escape_trailing_backslash(&text.replace('<', "\\<").replace('>', "\\>"))
}

pub(crate) fn escape_trailing_backslash(text: &str) -> String {
    let trimmed = text.trim_end_matches('\\');
    if trimmed.len() == text.len() {
        return text.to_string();
    }
    trimmed.replace('\0', "") + &"\0".repeat(text.len() - trimmed.len())
}

#[derive(Debug, Default)]
pub struct Formatter {
    is_decorated: Cell<bool>,
    /// The open tags, which stay open for the next message.
    stack: RefCell<Vec<Color>>,
}

impl Formatter {
    pub fn new(is_decorated: bool) -> Self {
        Self {
            is_decorated: Cell::new(is_decorated),
            stack: RefCell::default(),
        }
    }

    pub fn is_decorated(&self) -> bool {
        self.is_decorated.get()
    }

    pub fn set_decorated(&self, is_decorated: bool) {
        self.is_decorated.set(is_decorated);
    }

    pub fn format(&self, message: &str) -> Result<String> {
        self.format_and_wrap(message, 0)
    }

    /// `Helper::removeDecoration()`.
    pub fn plain(&self, text: &str) -> Result<String> {
        let was_decorated = self.is_decorated.replace(false);
        let plain = self.format(text);
        self.is_decorated.set(was_decorated);
        let mut plain = plain?;
        while let Some(start) = plain.find("\x1b[") {
            let Some(end) = plain[start..].find('m') else {
                break;
            };
            plain.replace_range(start..=start + end, "");
        }
        Ok(plain)
    }

    /// The columns of a text without its tags.
    pub fn width(&self, text: &str) -> Result<usize> {
        Ok(width(&self.plain(text)?))
    }

    pub(crate) fn format_and_wrap(&self, message: &str, width: usize) -> Result<String> {
        let mut output = String::new();
        let mut line = Line::default();
        let mut offset = 0;
        for tag in tags(message)? {
            output += &self.apply(&message[offset..tag.start], width, &mut line);
            offset = tag.start + tag.text.len();
            if !tag.is_open && tag.content.is_empty() {
                self.stack.borrow_mut().pop();
                continue;
            }
            match Color::of_tag(tag.content)? {
                None => output += &self.apply(tag.text, width, &mut line),
                Some(style) if tag.is_open => self.stack.borrow_mut().push(style),
                Some(style) => self.close(&style)?,
            }
        }
        output += &self.apply(&message[offset..], width, &mut line);
        if line.breaks {
            output.push('\n');
        }
        Ok(output.replace('\0', "\\"))
    }

    /// Closes the last tag of this style, and those opened after it.
    fn close(&self, style: &Color) -> Result<()> {
        let mut stack = self.stack.borrow_mut();
        if stack.is_empty() {
            return Ok(());
        }
        match stack.iter().rposition(|open| open == style) {
            Some(index) => {
                stack.truncate(index);
                Ok(())
            }
            None => invalid("Incorrectly nested style tag found.".into()),
        }
    }

    fn colored(&self, text: &str) -> String {
        match self.stack.borrow().last().filter(|_| self.is_decorated()) {
            Some(style) => style.apply(text),
            None => text.to_string(),
        }
    }

    fn apply(&self, text: &str, width: usize, current: &mut Line) -> String {
        if text.is_empty() {
            return String::new();
        }
        let mut text = text.replace("\\<", "<").replace("\\>", ">");
        if width == 0 {
            return self.colored(&text);
        }
        let mut prefix = String::new();
        if current.length >= width {
            text = text
                .trim_start_matches([' ', '\t', '\r', '\0', '\x0B'])
                .to_string();
            current.breaks = text.is_empty();
            if current.breaks {
                return String::new();
            }
            if !text.starts_with('\n') {
                prefix = "\n".into();
            }
            current.length = 0;
        }
        let trailing = text[text.trim_end_matches(['\r', '\n']).len()..].to_string();
        if current.length > 0 {
            let (first, rest) = match text.split_once('\n') {
                Some((first, rest)) => (first.to_string(), Some(rest.to_string())),
                None => (text.clone(), None),
            };
            let room = fitting(&first, width - current.length);
            prefix = match room {
                0 => "\n".into(),
                room => format!("{}\n", &first[..room]),
            };
            text = first[room..].to_string();
            if let Some(rest) = rest {
                if !text.is_empty() {
                    text.push('\n');
                }
                text += &rest;
            }
        }
        let wrapped = prefix + &word_wrap(&text, width);
        let text = wrapped.trim_end_matches(['\r', '\n']).to_string() + &trailing;
        let lines: Vec<&str> = text.split('\n').collect();
        for (index, line) in lines.iter().enumerate() {
            let length = crate::text::width(line);
            current.length = if index == 0 {
                current.length + length
            } else {
                length
            };
        }
        let lines: Vec<String> = lines.iter().map(|line| self.colored(line)).collect();
        lines.join("\n")
    }
}

#[derive(Default)]
struct Line {
    length: usize,
    breaks: bool,
}

/// How many bytes of the text fit into the columns.
fn fitting(text: &str, columns: usize) -> usize {
    let mut used = 0;
    for (index, c) in text.char_indices() {
        used += c.width().unwrap_or(1);
        if used > columns {
            return index;
        }
    }
    text.len()
}

/// `wordwrap($text, $width, "\n", true)` with the columns of the characters.
fn word_wrap(text: &str, width: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    let columns = |index: usize| chars[index].width().unwrap_or(1);
    let mut result = String::new();
    let (mut start, mut last_space, mut line_width) = (0, 0, 0);
    let piece = |from: usize, to: usize| chars[from..to].iter().collect::<String>();
    for (index, c) in chars.iter().enumerate() {
        match c {
            '\n' => {
                result += &piece(start, index + 1);
                start = index + 1;
                last_space = start;
                line_width = 0;
                continue;
            }
            ' ' => {
                if line_width >= width {
                    result += &piece(start, index);
                    result.push('\n');
                    start = index + 1;
                    line_width = 0;
                } else {
                    line_width += 1;
                }
                last_space = index;
                continue;
            }
            _ => {}
        }
        if line_width + columns(index) > width && start < last_space {
            result += &piece(start, last_space);
            result.push('\n');
            start = last_space + 1;
            last_space = start;
            line_width = (start..index).map(columns).sum();
        }
        if line_width > 0 && line_width + columns(index) > width {
            result += &piece(start, index);
            result.push('\n');
            start = index;
            last_space = index;
            line_width = 0;
        }
        line_width += columns(index);
    }
    result + &piece(start, chars.len())
}
