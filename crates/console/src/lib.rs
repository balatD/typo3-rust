//! What commands need of `symfony/console`: the definition of arguments and options, their
//! values, formatted output, `SymfonyStyle` and tables.

mod definition;
mod formatter;
mod input;
mod output;
mod question;
mod style;
mod table;
mod text;

pub use definition::{Argument, Definition, Opt};
pub use formatter::{Formatter, escape};
pub use input::{Input, Options, parameters_to_string};
pub use output::{Output, Verbosity};
pub use question::{choose, confirm};
pub use style::Style;
pub use table::{Cell, Row, Table};
pub use text::{terminal_width, width};

/// The exceptions of `symfony/console` that commands and their callers tell apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    Runtime,
    InvalidArgument,
    /// A subclass of the invalid argument
    InvalidOption,
    CommandNotFound,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub kind: ErrorKind,
    pub message: String,
}

impl Error {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }

    pub fn class(&self) -> &'static str {
        match self.kind {
            ErrorKind::Runtime => "Symfony\\Component\\Console\\Exception\\RuntimeException",
            ErrorKind::InvalidArgument => {
                "Symfony\\Component\\Console\\Exception\\InvalidArgumentException"
            }
            ErrorKind::InvalidOption => {
                "Symfony\\Component\\Console\\Exception\\InvalidOptionException"
            }
            ErrorKind::CommandNotFound => {
                "Symfony\\Component\\Console\\Exception\\CommandNotFoundException"
            }
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;
