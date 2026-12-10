//! Exceptions of the ported classes, identified like upstream by class and code.

use std::fmt;

/// An exception thrown by the PHP code; `code` is the upstream exception code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    /// Short class name, e.g. `CanNotResolveSystemResourceException`.
    pub class: &'static str,
    pub code: i64,
    pub message: String,
}

impl Error {
    pub fn new(class: &'static str, code: i64, message: impl Into<String>) -> Self {
        Self {
            class,
            code,
            message: message.into(),
        }
    }

    pub(crate) fn invalid_identifier(code: i64, message: impl Into<String>) -> Self {
        Self::new("InvalidSystemResourceIdentifierException", code, message)
    }

    pub(crate) fn cannot_resolve(code: i64, message: impl Into<String>) -> Self {
        Self::new("CanNotResolveSystemResourceException", code, message)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({}): {}", self.class, self.code, self.message)
    }
}

impl std::error::Error for Error {}

impl From<typo3_site::Error> for Error {
    /// `new Uri()` failures, which are `InvalidArgumentException`s upstream.
    fn from(error: typo3_site::Error) -> Self {
        Self::new(error.class, error.code, error.message)
    }
}

pub type Result<T> = std::result::Result<T, Error>;
