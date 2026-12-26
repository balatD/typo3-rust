//! The drivers: what `Doctrine\DBAL\Driver\Connection` is for the connection above.

use crate::{Error, Row, Value};

pub(crate) mod mysql;
pub(crate) mod postgres;
pub(crate) mod sqlite;

/// Replaces what stands between `start` and the last `'` or `"` before `end` (or before the
/// end of the message) by a note: servers repeat values and pieces of statements in their
/// messages, and messages end up in logs and on pages.
pub(crate) fn hide(message: &str, start: &str, end: &str) -> String {
    let Some(from) = message.find(start).map(|index| index + start.len()) else {
        return message.to_string();
    };
    let rest = &message[from..];
    let to = match end {
        "" => rest.len(),
        end => rest.rfind(end).unwrap_or(rest.len()),
    };
    format!("{}(not shown){}", &message[..from], &rest[to..])
}

pub(crate) trait Backend {
    /// Runs one statement with a value for each placeholder (`?`, on PostgreSQL `$1`) and
    /// returns its rows.
    fn query(&mut self, sql: &str, parameters: &[Value]) -> Result<Vec<Row>, Error> {
        let mut rows = Vec::new();
        self.query_each(sql, parameters, &mut |row| rows.push(row))?;
        Ok(rows)
    }

    /// `query()` that hands the rows over one after another, as they arrive.
    fn query_each(
        &mut self,
        sql: &str,
        parameters: &[Value],
        each: &mut dyn FnMut(Row),
    ) -> Result<(), Error>;

    /// Runs one statement and returns the number of affected rows.
    fn execute(&mut self, sql: &str, parameters: &[Value]) -> Result<u64, Error>;

    /// Runs statements separated by `;` without placeholders.
    fn batch(&mut self, sql: &str) -> Result<(), Error>;

    fn last_insert_id(&mut self) -> Result<i64, Error>;

    /// Whether a backslash escapes the next character in string literals.
    fn backslash_escapes(&self) -> bool;
}
