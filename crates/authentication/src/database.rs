//! Writes and plain reads the backend needs on top of `typo3-database`: `Connection::insert()`,
//! `update()`, `delete()` and unrestricted SELECTs by column values.

use typo3_core::Tca;
use typo3_database::{Connection, QueryBuilder, Restrictions, Row, Value};

use crate::Error;

/// The default connection with the TCA its query builders need.
#[derive(Clone, Copy)]
pub struct Database<'a> {
    pub connection: &'a Connection,
    pub tca: &'a Tca,
}

pub fn database_error(error: typo3_database::Error) -> Error {
    Error::exception("Doctrine\\DBAL\\Exception", 0, format!("{error:?}"))
}

impl<'a> Database<'a> {
    /// A query builder with the given restrictions.
    pub fn query_builder(&self, restrictions: Restrictions) -> QueryBuilder<'a> {
        QueryBuilder::new(self.connection, self.tca, restrictions)
    }

    /// Runs a statement with named parameters (`:name`).
    pub fn execute(&self, sql: &str, parameters: &[(&str, Value)]) -> Result<(), Error> {
        let parameters: Vec<(String, Value)> = parameters
            .iter()
            .map(|(name, value)| (format!(":{name}"), value.clone()))
            .collect();
        self.connection
            .fetch_all(sql, &parameters)
            .map(|_| ())
            .map_err(database_error)
    }

    /// `SELECT * FROM table WHERE a = ? AND ...` without restrictions, in table order.
    pub fn select_all(&self, table: &str, conditions: &[(&str, Value)]) -> Result<Vec<Row>, Error> {
        let mut sql = format!("SELECT * FROM {}", self.connection.quote_identifier(table));
        let mut parameters = Vec::new();
        for (index, (column, value)) in conditions.iter().enumerate() {
            sql.push_str(if index == 0 { " WHERE " } else { " AND " });
            sql.push_str(&format!(
                "{} = :p{index}",
                self.connection.quote_identifier(column)
            ));
            parameters.push((format!(":p{index}"), value.clone()));
        }
        self.connection
            .fetch_all(&sql, &parameters)
            .map_err(database_error)
    }

    /// `Connection::insert()`.
    pub fn insert(&self, table: &str, row: &Row) -> Result<(), Error> {
        self.connection.insert(table, row).map_err(database_error)
    }

    /// `Connection::update()`.
    pub fn update(
        &self,
        table: &str,
        values: &Row,
        identifiers: &[(&str, Value)],
    ) -> Result<(), Error> {
        if values.is_empty() {
            return Ok(());
        }
        let mut parameters = Vec::new();
        let assignments: Vec<String> = values
            .iter()
            .enumerate()
            .map(|(index, (column, value))| {
                parameters.push((format!(":v{index}"), value.clone()));
                format!("{} = :v{index}", self.connection.quote_identifier(column))
            })
            .collect();
        let conditions: Vec<String> = identifiers
            .iter()
            .enumerate()
            .map(|(index, (column, value))| {
                parameters.push((format!(":w{index}"), value.clone()));
                format!("{} = :w{index}", self.connection.quote_identifier(column))
            })
            .collect();
        let sql = format!(
            "UPDATE {} SET {} WHERE {}",
            self.connection.quote_identifier(table),
            assignments.join(", "),
            conditions.join(" AND ")
        );
        self.connection
            .fetch_all(&sql, &parameters)
            .map(|_| ())
            .map_err(database_error)
    }

    /// `Connection::delete()`.
    pub fn delete(&self, table: &str, identifiers: &[(&str, Value)]) -> Result<(), Error> {
        let mut parameters = Vec::new();
        let conditions: Vec<String> = identifiers
            .iter()
            .enumerate()
            .map(|(index, (column, value))| {
                parameters.push((format!(":w{index}"), value.clone()));
                format!("{} = :w{index}", self.connection.quote_identifier(column))
            })
            .collect();
        let sql = format!(
            "DELETE FROM {} WHERE {}",
            self.connection.quote_identifier(table),
            conditions.join(" AND ")
        );
        self.connection
            .fetch_all(&sql, &parameters)
            .map(|_| ())
            .map_err(database_error)
    }
}
