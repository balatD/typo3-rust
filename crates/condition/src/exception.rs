//! Exceptions thrown while resolving an expression.

use typo3_php::Error;

/// A PHP exception or error: class, code and message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exception {
    pub class: String,
    pub code: i64,
    pub message: String,
}

/// `\RuntimeException` and the SPL and TYPO3 subclasses that can occur in conditions.
const RUNTIME_EXCEPTIONS: &[&str] = &[
    "RuntimeException",
    "UnexpectedValueException",
    "OutOfBoundsException",
    "OverflowException",
    "RangeException",
    "UnderflowException",
    "TYPO3\\CMS\\Core\\Utility\\Exception\\MissingArrayPathException",
];

impl Exception {
    pub fn new(class: impl Into<String>, code: i64, message: impl Into<String>) -> Self {
        Self {
            class: class.into(),
            code,
            message: message.into(),
        }
    }

    /// Symfony's `SyntaxError`.
    pub fn is_syntax_error(&self) -> bool {
        self.class == Error::SYNTAX_ERROR
    }

    /// `$e instanceof \RuntimeException`.
    pub fn is_runtime_exception(&self) -> bool {
        RUNTIME_EXCEPTIONS.contains(&self.class.as_str())
    }
}

impl std::fmt::Display for Exception {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({}): {}", self.class, self.code, self.message)
    }
}

impl std::error::Error for Exception {}

impl From<Error> for Exception {
    fn from(error: Error) -> Self {
        match error.class.split_once('#') {
            Some((class, code)) => Self::new(class, code.parse().unwrap_or(0), error.message),
            None => Self::new(error.class.into_owned(), 0, error.message),
        }
    }
}

/// `throw new $class($message, $code)` from inside an evaluation. [`Error`] has no code, so it
/// travels in the class name ("Class#code") until [`Exception::from`] splits it off.
pub(crate) fn throw(class: &str, code: i64, message: impl Into<String>) -> Error {
    Error::new(format!("{class}#{code}"), message)
}
