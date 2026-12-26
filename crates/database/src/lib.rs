//! Database access ported from `typo3/sysext/core/Classes/Database`: a connection with
//! reads, typed writes and transactions, a query builder in the shape of TYPO3's
//! `QueryBuilder` (SELECT, UPDATE, DELETE), the column types of the schema, and the query
//! restrictions that hide deleted, disabled, scheduled and access-protected records.

mod connection;
pub mod expression;
mod parameters;
mod platform;
mod query;
pub mod restriction;
pub mod schema;
mod value;

pub use connection::{Connection, Row};
pub use parameters::{ConnectionParameters, Driver, Tls, TlsMode};
pub use platform::Platform;
pub use query::{Order, QueryBuilder};
pub use restriction::{Restriction, Restrictions, Visibility};
pub use schema::{ColumnInfo, ColumnType, ParameterType, TableInfo};
pub use value::Value;

/// What went wrong, after the exception classes of `Doctrine\DBAL\Exception`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    /// Everything without a class of its own, `DriverException` for errors of a server.
    Other,
    /// Not ported: the message names it.
    Unsupported,
    /// `ConnectionException`: the server is away or refuses the user.
    Connection,
    /// `ConnectionLost`
    ConnectionLost,
    /// `UniqueConstraintViolationException`
    UniqueConstraintViolation,
    /// `NotNullConstraintViolationException`
    NotNullConstraintViolation,
    /// `ForeignKeyConstraintViolationException`
    ForeignKeyConstraintViolation,
    /// `TableNotFoundException`
    TableNotFound,
    /// `TableExistsException`
    TableExists,
    /// `DatabaseDoesNotExist`
    DatabaseDoesNotExist,
    /// `InvalidFieldNameException`
    InvalidFieldName,
    /// `NonUniqueFieldNameException`
    NonUniqueFieldName,
    /// `SyntaxErrorException`
    SyntaxError,
    /// `DeadlockException`
    Deadlock,
    /// `LockWaitTimeoutException`
    LockWaitTimeout,
    /// `ReadOnlyException`
    ReadOnly,
}

/// An error of this crate or of the database. `code` is the code of the exception in PHP: the
/// one of TYPO3 or the one of the driver. Messages never contain the password.
#[derive(Debug)]
pub struct Error {
    pub code: u64,
    pub message: String,
    pub kind: ErrorKind,
    /// The SQLSTATE of a server.
    pub sqlstate: Option<String>,
}

impl Error {
    pub fn new(code: u64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            kind: ErrorKind::Other,
            sqlstate: None,
        }
    }

    pub fn unsupported(what: impl std::fmt::Display) -> Self {
        Self {
            kind: ErrorKind::Unsupported,
            ..Self::new(0, format!("Unsupported: {what}"))
        }
    }

    pub fn is_unsupported(&self) -> bool {
        self.kind == ErrorKind::Unsupported
    }
}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        Self::new(0, error.to_string())
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({})", self.message, self.code)
    }
}

impl std::error::Error for Error {}
