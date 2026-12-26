//! The drivers: what `Doctrine\DBAL\Driver\Connection` is for the connection above.

use crate::{Error, Row, Value};

pub(crate) mod mysql;
pub(crate) mod postgres;
pub(crate) mod sqlite;

pub(crate) trait Backend {
    /// Runs one statement with a value for each placeholder (`?`, on PostgreSQL `$1`) and
    /// returns its rows.
    fn query(&mut self, sql: &str, parameters: &[Value]) -> Result<Vec<Row>, Error>;

    /// Runs one statement and returns the number of affected rows.
    fn execute(&mut self, sql: &str, parameters: &[Value]) -> Result<u64, Error>;

    /// Runs statements separated by `;` without placeholders.
    fn batch(&mut self, sql: &str) -> Result<(), Error>;

    fn last_insert_id(&mut self) -> Result<i64, Error>;

    /// Whether a backslash escapes the next character in string literals.
    fn backslash_escapes(&self) -> bool;
}
