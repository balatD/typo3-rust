//! Reads the PHP configuration of extensions and instances without PHP. Nothing is executed: what
//! is not understood is an [`Unsupported`] with its place, never a guess. The rules are those of the
//! converter in `converter/Translator.php`.

use std::fmt;

use crate::Value;

pub mod classes;
mod function;
mod lexer;
mod method;
pub mod parser;
pub mod scan;
mod translator;
mod value;
mod writer;

pub use classes::Classes;
pub use translator::{Kind, Translation, Unfinished, added, constant_expression, translate};
pub use writer::write;

/// The largest file that is read.
const SIZE: usize = 4 * 1024 * 1024;

/// A part of a file: bytes, and the line of the first one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub line: usize,
}

/// Something that is not understood. The reason has no values of the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unsupported {
    pub line: usize,
    pub reason: String,
    /// The code it is about, if that is known already.
    quote: String,
    span: Span,
}

impl Unsupported {
    fn new(span: Span, reason: impl Into<String>) -> Self {
        Self {
            line: span.line,
            reason: reason.into(),
            quote: String::new(),
            span,
        }
    }
}

impl fmt::Display for Unsupported {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.reason)
    }
}

impl std::error::Error for Unsupported {}

/// The source, if it can be read at all.
fn source(bytes: &[u8]) -> Result<&str, Unsupported> {
    let start = Span {
        start: 0,
        end: 0,
        line: 1,
    };
    if bytes.len() > SIZE {
        return Err(Unsupported::new(start, "the file has more than 4 MiB"));
    }
    std::str::from_utf8(bytes).map_err(|error| {
        let line = 1 + bytes[..error.valid_up_to()]
            .iter()
            .filter(|byte| **byte == b'\n')
            .count();
        Unsupported::new(Span { line, ..start }, "the file is not UTF-8")
    })
}

/// The value of a file that only returns literal data.
pub fn read_array(bytes: &[u8]) -> Result<Value, Unsupported> {
    translator::read(bytes, Kind::Data)
}

/// The value of `settings.php`. Variables of the environment are references for `settings.yaml`,
/// such as `{$get: {env: NAME, default: false}}`.
pub fn read_settings(bytes: &[u8]) -> Result<Value, Unsupported> {
    translator::read(bytes, Kind::Settings)
}

/// The classes, interfaces, traits and enums of a file.
pub fn declarations(bytes: &[u8]) -> Result<Vec<parser::ClassDeclaration>, Unsupported> {
    let statements = parser::parse(source(bytes)?)?;
    let classes = statements.into_iter().filter_map(|statement| {
        let parser::StatementKind::Class(class) = statement.kind else {
            return None;
        };
        Some(class)
    });
    Ok(classes.collect())
}
