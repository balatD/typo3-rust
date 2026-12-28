//! `SymfonyStyle`.

use std::cell::RefCell;

use crate::formatter::escape_trailing_backslash;
use crate::text::{terminal_width, width, wrap};
use crate::{Error, ErrorKind, Output, Result, escape};

const MAX_LINE_LENGTH: usize = 120;

pub struct Style<'o> {
    output: &'o Output,
    line_length: usize,
    /// The last two characters that were written.
    history: RefCell<String>,
}

struct Block<'b> {
    kind: Option<&'b str>,
    style: Option<&'b str>,
    prefix: &'b str,
    has_padding: bool,
    escapes: bool,
}

impl<'o> Style<'o> {
    pub fn new(output: &'o Output) -> Self {
        Self::with_columns(output, terminal_width())
    }

    /// For a terminal with so many columns.
    pub fn with_columns(output: &'o Output, columns: usize) -> Self {
        let columns = match columns {
            0 => MAX_LINE_LENGTH,
            columns => columns.min(MAX_LINE_LENGTH),
        };
        Self {
            output,
            line_length: columns,
            history: RefCell::default(),
        }
    }

    /// `getErrorStyle()`.
    pub fn error_style(&self) -> Self {
        Self {
            output: self.output.error(),
            line_length: self.line_length,
            history: RefCell::default(),
        }
    }

    fn remember(&self, text: &str) {
        let mut history = self.history.borrow_mut();
        history.push_str(text);
        let start = history
            .char_indices()
            .rev()
            .nth(1)
            .map_or(0, |(index, _)| index);
        history.drain(..start);
    }

    pub fn writeln(&self, message: &str) -> Result<()> {
        self.output.writeln(message)?;
        if self.output.verbosity() >= crate::Verbosity::Normal {
            self.remember(&(self.output.formatter().plain(message)? + "\n"));
        }
        Ok(())
    }

    pub fn write(&self, message: &str) -> Result<()> {
        self.output.write(message)?;
        if self.output.verbosity() >= crate::Verbosity::Normal {
            self.remember(&self.output.formatter().plain(message)?);
        }
        Ok(())
    }

    pub fn new_line(&self, count: usize) -> Result<()> {
        self.output.write(&"\n".repeat(count))?;
        if self.output.verbosity() >= crate::Verbosity::Normal {
            self.remember(&"\n".repeat(count));
        }
        Ok(())
    }

    fn prepend_block(&self) -> Result<()> {
        let history = self.history.take();
        match history.is_empty() {
            true => self.new_line(1),
            false => self.new_line(2 - history.matches('\n').count()),
        }
    }

    fn prepend_text(&self) -> Result<()> {
        let history = self.history.take();
        match history.is_empty() || history == "0" || history.ends_with('\n') {
            true => Ok(()),
            false => self.new_line(1),
        }
    }

    fn headline(&self, message: &str, line: &str) -> Result<()> {
        self.prepend_block()?;
        let columns = self.output.formatter().width(message)?;
        self.writeln(&format!(
            "<comment>{}</>",
            escape_trailing_backslash(message)
        ))?;
        self.writeln(&format!("<comment>{}</>", line.repeat(columns)))?;
        self.new_line(1)
    }

    pub fn title(&self, message: &str) -> Result<()> {
        self.headline(message, "=")
    }

    pub fn section(&self, message: &str) -> Result<()> {
        self.headline(message, "-")
    }

    pub fn listing(&self, elements: &[String]) -> Result<()> {
        self.prepend_text()?;
        for element in elements {
            self.writeln(&format!(" * {element}"))?;
        }
        self.new_line(1)
    }

    pub fn text(&self, message: &str) -> Result<()> {
        self.prepend_text()?;
        self.writeln(&format!(" {message}"))
    }

    pub fn success(&self, message: &str) -> Result<()> {
        self.colored_block(&[message.to_string()], "OK", "fg=black;bg=green")
    }

    pub fn error(&self, message: &str) -> Result<()> {
        self.errors(&[message.to_string()])
    }

    /// `error()` with several paragraphs.
    pub fn errors(&self, messages: &[String]) -> Result<()> {
        self.colored_block(messages, "ERROR", "fg=white;bg=red")
    }

    pub fn warning(&self, message: &str) -> Result<()> {
        self.colored_block(&[message.to_string()], "WARNING", "fg=black;bg=yellow")
    }

    pub fn note(&self, message: &str) -> Result<()> {
        let block = Block {
            kind: Some("NOTE"),
            style: Some("fg=yellow"),
            prefix: " ! ",
            has_padding: false,
            escapes: true,
        };
        self.block(&[message.to_string()], &block)
    }

    pub fn info(&self, message: &str) -> Result<()> {
        self.colored_block(&[message.to_string()], "INFO", "fg=green")
    }

    pub fn comment(&self, message: &str) -> Result<()> {
        let block = Block {
            kind: None,
            style: None,
            prefix: "<fg=default;bg=default> // </>",
            has_padding: false,
            escapes: false,
        };
        self.block(&[message.to_string()], &block)
    }

    fn colored_block(&self, messages: &[String], kind: &str, style: &str) -> Result<()> {
        let block = Block {
            kind: Some(kind),
            style: Some(style),
            prefix: " ",
            has_padding: true,
            escapes: true,
        };
        self.block(messages, &block)
    }

    fn block(&self, messages: &[String], block: &Block<'_>) -> Result<()> {
        self.prepend_block()?;
        for line in self.lines(messages, block)? {
            self.writeln(&line)?;
        }
        self.new_line(1)
    }

    /// `createBlock()`.
    fn lines(&self, messages: &[String], block: &Block<'_>) -> Result<Vec<String>> {
        let formatter = self.output.formatter();
        let kind = block.kind.map(|kind| format!("[{kind}] "));
        let indent = kind.as_deref().map_or(0, width);
        let columns = self
            .line_length
            .checked_sub(formatter.width(block.prefix)? + indent)
            .ok_or_else(|| Error::new(ErrorKind::Runtime, "The terminal is too narrow."))?;
        let mut lines = Vec::new();
        for (index, message) in messages.iter().enumerate() {
            let message = match block.escapes {
                true => escape(message),
                false => message.clone(),
            };
            let wrapped = wrap(&message.replace("\r\n", "\n"), columns)?;
            lines.extend(wrapped.split('\n').map(str::to_string));
            if index + 1 < messages.len() {
                lines.push(String::new());
            }
        }
        let mut first = 0;
        if block.has_padding && self.output.is_decorated() {
            first = 1;
            lines.insert(0, String::new());
            lines.push(String::new());
        }
        let lines = lines.iter().enumerate().map(|(index, line)| {
            let kind = match &kind {
                Some(kind) if index == first => kind.clone(),
                _ => " ".repeat(indent),
            };
            let line = format!("{}{kind}{line}", block.prefix);
            let missing = self.line_length.saturating_sub(formatter.width(&line)?);
            let line = line + &" ".repeat(missing);
            Ok(match block.style {
                Some(style) => format!("<{style}>{}</>", escape_trailing_backslash(&line)),
                None => line,
            })
        });
        lines.collect()
    }
}
