//! The database schema of an instance, ported from `typo3/sysext/core/Classes/Database/Schema`
//! with the platform classes of Doctrine DBAL for SQLite, MariaDB, MySQL and PostgreSQL: the
//! `CREATE TABLE` statements of the active packages ([`reader`]), their parser ([`parser`]), the
//! fields the TCA adds ([`expected_tables_for`] a [`Target`]), and the creation and update of a
//! database ([`update`]), which never removes or changes what is there.

mod expected;
mod lexer;
mod migrator;
mod mysql;
pub mod parser;
mod platform;
mod postgres;
pub mod reader;
mod sqlite;
mod table;
mod tca;
mod transfer;

pub use expected::{expected_tables, expected_tables_for};
pub use migrator::{Change, Difference, Pending, Plan, plan, stored_schema, update};
pub use platform::{Target, create_statements};
pub use table::{Column, Index, Table, Type};
pub use transfer::{
    StoredTable, create_table, is_dump_housekeeping, measure, stored_tables, table_from_statement,
};
pub use typo3_database::Error;

/// An error for SQL or a database this port does not support.
pub(crate) fn unsupported(what: impl std::fmt::Display) -> Error {
    Error::new(0, format!("Unsupported: {what}"))
}
