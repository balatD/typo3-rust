//! `ConsoleOutput`, `NullOutput` and `BufferedOutput`.

use std::cell::{Cell, RefCell};
use std::io::{IsTerminal, Write};
use std::rc::Rc;

use crate::{Error, ErrorKind, Formatter, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Verbosity {
    Silent,
    Quiet,
    Normal,
    /// `-v`
    Verbose,
    /// `-vv`
    VeryVerbose,
    /// `-vvv`
    Debug,
}

enum Sink {
    Stdout,
    Stderr,
    Buffer(RefCell<String>),
}

pub struct Output {
    sink: Sink,
    verbosity: Cell<Verbosity>,
    formatter: Formatter,
    /// Where errors go, when it is another place.
    error: Option<Rc<Output>>,
}

impl Output {
    fn new(sink: Sink, verbosity: Verbosity, is_decorated: bool) -> Self {
        Self {
            sink,
            verbosity: Cell::new(verbosity),
            formatter: Formatter::new(is_decorated),
            error: None,
        }
    }

    /// `new ConsoleOutput()`: the standard output, and the standard error for errors. Without a
    /// decision colors are used on a terminal.
    pub fn console(verbosity: Verbosity, is_decorated: Option<bool>) -> Self {
        let has_colors =
            |is_terminal| is_decorated.unwrap_or_else(|| has_color_support(is_terminal));
        let error = has_colors(std::io::stderr().is_terminal());
        let output = has_colors(std::io::stdout().is_terminal());
        Self {
            error: Some(Rc::new(Self::new(Sink::Stderr, verbosity, error))),
            ..Self::new(Sink::Stdout, verbosity, output)
        }
    }

    /// `new NullOutput()`.
    pub fn null() -> Self {
        Self::buffer(Verbosity::Silent, false)
    }

    /// `new BufferedOutput()`.
    pub fn buffer(verbosity: Verbosity, is_decorated: bool) -> Self {
        Self::new(Sink::Buffer(RefCell::default()), verbosity, is_decorated)
    }

    /// Two buffers, the second one for errors.
    pub fn buffers(verbosity: Verbosity, is_decorated: bool) -> Self {
        Self {
            error: Some(Rc::new(Self::buffer(verbosity, is_decorated))),
            ..Self::buffer(verbosity, is_decorated)
        }
    }

    /// The content of a buffer, which is empty afterwards.
    pub fn fetch(&self) -> String {
        match &self.sink {
            Sink::Buffer(buffer) => buffer.take(),
            _ => String::new(),
        }
    }

    /// `getErrorOutput()`.
    pub fn error(&self) -> &Output {
        self.error.as_deref().unwrap_or(self)
    }

    pub fn verbosity(&self) -> Verbosity {
        self.verbosity.get()
    }

    pub fn is_verbose(&self) -> bool {
        self.verbosity() >= Verbosity::Verbose
    }

    pub fn is_very_verbose(&self) -> bool {
        self.verbosity() >= Verbosity::VeryVerbose
    }

    pub fn is_debug(&self) -> bool {
        self.verbosity() >= Verbosity::Debug
    }

    pub fn is_decorated(&self) -> bool {
        self.formatter.is_decorated()
    }

    pub fn formatter(&self) -> &Formatter {
        &self.formatter
    }

    pub fn write(&self, message: &str) -> Result<()> {
        self.write_at(message, Verbosity::Normal)
    }

    pub fn writeln(&self, message: &str) -> Result<()> {
        self.writeln_at(message, Verbosity::Normal)
    }

    pub fn writeln_at(&self, message: &str, verbosity: Verbosity) -> Result<()> {
        if verbosity > self.verbosity() {
            return Ok(());
        }
        self.write_raw(&(self.formatter.format(message)? + "\n"))
    }

    fn write_at(&self, message: &str, verbosity: Verbosity) -> Result<()> {
        if verbosity > self.verbosity() {
            return Ok(());
        }
        self.write_raw(&self.formatter.format(message)?)
    }

    /// `OUTPUT_RAW`, at any verbosity.
    pub fn write_raw(&self, text: &str) -> Result<()> {
        let result = match &self.sink {
            Sink::Stdout => {
                let mut stdout = std::io::stdout();
                stdout
                    .write_all(text.as_bytes())
                    .and_then(|()| stdout.flush())
            }
            Sink::Stderr => std::io::stderr().write_all(text.as_bytes()),
            Sink::Buffer(buffer) => {
                buffer.borrow_mut().push_str(text);
                Ok(())
            }
        };
        result.map_err(|_| Error::new(ErrorKind::Runtime, "Unable to write output."))
    }
}

/// `StreamOutput::hasColorSupport()`.
fn has_color_support(is_terminal: bool) -> bool {
    let is_set = |name| std::env::var_os(name).is_some_and(|value| !value.is_empty());
    if is_set("NO_COLOR") {
        return false;
    }
    if is_set("FORCE_COLOR") {
        return true;
    }
    is_terminal && std::env::var("TERM").is_ok_and(|term| term != "dumb")
}
