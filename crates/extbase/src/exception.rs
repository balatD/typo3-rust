//! The error type of the crate: a thrown PHP exception or something the port does not do.

use std::borrow::Cow;
use std::fmt;

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// A thrown exception by class name, code and message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exception {
    pub class: Cow<'static, str>,
    pub code: i64,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Exception(Exception),
    /// The hosts answer it with status 501.
    Unsupported(String),
}

impl Error {
    pub fn new(class: impl Into<Cow<'static, str>>, code: i64, message: impl Into<String>) -> Self {
        Error::Exception(Exception {
            class: class.into(),
            code,
            message: message.into(),
        })
    }

    pub fn unsupported(what: impl Into<String>) -> Self {
        Error::Unsupported(what.into())
    }

    /// The code of the exception, 0 for unsupported things.
    pub fn code(&self) -> i64 {
        match self {
            Error::Exception(exception) => exception.code,
            Error::Unsupported(_) => 0,
        }
    }
}

/// Whether a class extends PHP's `Error`: `catch (\Exception)` does not catch it.
pub fn is_php_error(class: &str) -> bool {
    matches!(
        class,
        typo3_php::Error::ERROR
            | typo3_php::Error::TYPE_ERROR
            | typo3_php::Error::VALUE_ERROR
            | typo3_php::Error::ARGUMENT_COUNT_ERROR
            | typo3_php::Error::ARITHMETIC_ERROR
            | typo3_php::Error::DIVISION_BY_ZERO_ERROR
    )
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Exception(e) => write!(f, "{} (#{}): {}", e.class, e.code, e.message),
            Error::Unsupported(what) => write!(f, "not supported by the Rust port: {what}"),
        }
    }
}

impl std::error::Error for Error {}

fn from_parts(class: Cow<'static, str>, code: i64, message: String) -> Error {
    if class == typo3_fluid_typo3::UNSUPPORTED {
        Error::Unsupported(message)
    } else {
        Error::new(class, code, message)
    }
}

impl From<typo3_php::Error> for Error {
    fn from(error: typo3_php::Error) -> Self {
        from_parts(error.class, error.code, error.message)
    }
}

impl From<typo3_fluid::Exception> for Error {
    fn from(error: typo3_fluid::Exception) -> Self {
        from_parts(error.class, error.code, error.message)
    }
}

impl From<typo3_localization::Error> for Error {
    fn from(error: typo3_localization::Error) -> Self {
        match error {
            typo3_localization::Error::Exception {
                class,
                code,
                message,
            } => Error::new(class, code, message),
            typo3_localization::Error::Php(error) => error.into(),
            typo3_localization::Error::Unsupported(what) => Error::Unsupported(what),
        }
    }
}

impl From<typo3_database::Error> for Error {
    fn from(error: typo3_database::Error) -> Self {
        Error::new(
            "Doctrine\\DBAL\\Exception",
            error.code as i64,
            error.message,
        )
    }
}

impl From<Error> for typo3_core::EventError {
    fn from(error: Error) -> Self {
        match error {
            Error::Exception(exception) => Self::Exception {
                class: exception.class.into_owned(),
                code: exception.code,
                message: exception.message,
            },
            Error::Unsupported(what) => Self::Unsupported(what),
        }
    }
}

impl From<typo3_core::EventError> for Error {
    fn from(error: typo3_core::EventError) -> Self {
        match error.into_exception() {
            Ok((class, code, message)) => Error::new(class, code, message),
            Err(what) => Error::unsupported(what),
        }
    }
}

impl From<typo3_authentication::Error> for Error {
    fn from(error: typo3_authentication::Error) -> Self {
        match error {
            typo3_authentication::Error::Exception {
                class,
                code,
                message,
            }
            | typo3_authentication::Error::Status {
                class,
                code,
                message,
                ..
            } => Error::new(class, code, message),
            typo3_authentication::Error::Engine(message) => {
                Error::new(typo3_php::Error::TYPE_ERROR, 0, message)
            }
            typo3_authentication::Error::Unsupported(what) => Error::Unsupported(what),
        }
    }
}

impl From<typo3_resource::Error> for Error {
    fn from(error: typo3_resource::Error) -> Self {
        typo3_fluid_typo3::resource::fluid_error(error).into()
    }
}

impl From<Error> for typo3_php::Error {
    fn from(error: Error) -> Self {
        match error {
            Error::Exception(e) => typo3_php::Error::new(e.class, e.message).with_code(e.code),
            Error::Unsupported(what) => typo3_php::Error::new(typo3_fluid_typo3::UNSUPPORTED, what),
        }
    }
}

impl From<Error> for typo3_fluid::Exception {
    fn from(error: Error) -> Self {
        typo3_php::Error::from(error).into()
    }
}

impl From<typo3_html::Error> for Error {
    fn from(error: typo3_html::Error) -> Self {
        match error {
            typo3_html::Error::Exception {
                class,
                code,
                message,
            } => Error::new(class, code, message),
            typo3_html::Error::Unsupported(what) => Error::Unsupported(what),
        }
    }
}

impl From<typo3_page::Error> for Error {
    fn from(error: typo3_page::Error) -> Self {
        Error::new("RuntimeException", error.code as i64, error.message)
    }
}

impl From<typo3_routing::Error> for Error {
    fn from(error: typo3_routing::Error) -> Self {
        Error::new(error.class, error.code, error.message)
    }
}

impl From<typo3_site::Error> for Error {
    fn from(error: typo3_site::Error) -> Self {
        Error::new(error.class, error.code, error.message)
    }
}

impl From<typo3_datahandler::Error> for Error {
    fn from(error: typo3_datahandler::Error) -> Self {
        match error {
            typo3_datahandler::Error::Exception {
                class,
                code,
                message,
            } => Error::new(class, code, message),
            typo3_datahandler::Error::Database(message) => {
                Error::new("Doctrine\\DBAL\\Exception", 0, message)
            }
            typo3_datahandler::Error::Unsupported(what) => Error::Unsupported(what),
        }
    }
}

impl From<Error> for typo3_datahandler::Error {
    fn from(error: Error) -> Self {
        match error {
            Error::Exception(e) => Self::exception(&e.class, e.code, e.message),
            Error::Unsupported(what) => Self::Unsupported(what),
        }
    }
}

impl From<typo3_console::Error> for Error {
    fn from(error: typo3_console::Error) -> Self {
        Self::new(error.class(), 0, error.message)
    }
}
