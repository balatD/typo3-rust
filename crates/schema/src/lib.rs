//! The database schema of an instance, ported from `typo3/sysext/core/Classes/Database/Schema`
//! for SQLite: the `CREATE TABLE` statements of the active packages ([`reader`]), their parser
//! ([`parser`]), the fields the TCA adds ([`expected_tables`]), and the creation and update of a
//! database ([`update`]), which never removes or changes what is there.

mod expected;
mod lexer;
mod migrator;
pub mod parser;
pub mod reader;
mod table;
mod tca;

pub use expected::expected_tables;
pub use migrator::{Change, Pending, Plan, plan, stored_schema, update};
pub use table::{Column, Index, Table, Type};
pub use typo3_database::Error;

/// An error for SQL or a database this port does not support.
pub(crate) fn unsupported(what: impl std::fmt::Display) -> Error {
    Error::new(0, format!("Unsupported: {what}"))
}
