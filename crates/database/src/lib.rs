//! Database access ported from `typo3/sysext/core/Classes/Database`: a connection with
//! reads, typed writes and transactions, a query builder in the shape of TYPO3's
//! `QueryBuilder` (SELECT, UPDATE, DELETE), the column types of the schema, and the query
//! restrictions that hide deleted, disabled, scheduled and access-protected records.

mod connection;
pub mod expression;
mod query;
pub mod restriction;
pub mod schema;
mod value;

pub use connection::{Connection, Row};
pub use query::{Order, QueryBuilder};
pub use restriction::{Restriction, Restrictions, Visibility};
pub use schema::{ColumnInfo, ColumnType, ParameterType, TableInfo};
pub use value::Value;

#[derive(Debug)]
pub struct Error {
    pub code: u64,
    pub message: String,
}

impl Error {
    pub fn new(code: u64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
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
