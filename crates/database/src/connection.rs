use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use indexmap::IndexMap;

use crate::schema::{ColumnInfo, ColumnType, ParameterType, TableInfo, declared_type_name};
use crate::{ConnectionParameters, Driver, Error, Platform, Value};

/// A fetched row: column name → value, in select order.
pub type Row = IndexMap<String, Value>;

/// A database connection. Only SQLite is supported so far.
pub struct Connection {
    platform: Platform,
    sqlite: rusqlite::Connection,
    table_info: RefCell<HashMap<String, Rc<TableInfo>>>,
    transaction_nesting: Cell<u32>,
}

impl Connection {
    /// Connects to the database of the parameters and runs their `initCommands`.
    pub fn connect(parameters: &ConnectionParameters) -> Result<Self, Error> {
        let connection = match (parameters.driver, &parameters.path) {
            (Driver::Sqlite, Some(path)) => Self::open(&path.to_string_lossy())?,
            (Driver::Sqlite, None) => Self::open_in_memory()?,
            (Driver::Mysql, _) => {
                return Err(Error::unsupported("connections to MariaDB and MySQL"));
            }
            (Driver::Postgres, _) => return Err(Error::unsupported("connections to PostgreSQL")),
        };
        for command in &parameters.init_commands {
            connection.execute_batch(command)?;
        }
        Ok(connection)
    }

    /// The system that answers.
    pub fn platform(&self) -> Platform {
        self.platform
    }

    /// `getPlatformServerVersion()`: the version as the server reports it.
    pub fn server_version(&self) -> Result<String, Error> {
        let rows = self.fetch_all("SELECT sqlite_version() AS version", &[])?;
        Ok(rows[0]["version"].as_string())
    }

    pub fn open(path: &str) -> Result<Self, Error> {
        Ok(Self::new(rusqlite::Connection::open(path)?))
    }

    pub fn open_in_memory() -> Result<Self, Error> {
        Ok(Self::new(rusqlite::Connection::open_in_memory()?))
    }

    fn new(sqlite: rusqlite::Connection) -> Self {
        Self {
            platform: Platform::Sqlite,
            sqlite,
            table_info: RefCell::new(HashMap::new()),
            transaction_nesting: Cell::new(0),
        }
    }

    pub fn execute_batch(&self, sql: &str) -> Result<(), Error> {
        self.table_info.borrow_mut().clear();
        Ok(self.sqlite.execute_batch(sql)?)
    }

    /// `quoteIdentifier()`: "a.b" becomes `"a"."b"`, "*" stays unquoted.
    pub fn quote_identifier(&self, identifier: &str) -> String {
        identifier
            .split('.')
            .map(|part| {
                if part == "*" {
                    part.to_string()
                } else {
                    format!("\"{}\"", part.replace('"', "\"\""))
                }
            })
            .collect::<Vec<_>>()
            .join(".")
    }

    /// `quote()` of a string literal.
    pub fn quote(&self, value: &str) -> String {
        format!("'{}'", value.replace('\'', "''"))
    }

    /// Runs a query with named parameters (`:name`).
    pub fn fetch_all(&self, sql: &str, parameters: &[(String, Value)]) -> Result<Vec<Row>, Error> {
        let mut statement = self.sqlite.prepare(sql)?;
        let names: Vec<String> = statement
            .column_names()
            .into_iter()
            .map(str::to_string)
            .collect();
        let parameters = bound_parameters(&statement, parameters)?;
        let mut rows = statement.query(parameters.as_slice())?;
        let mut result = Vec::new();
        while let Some(row) = rows.next()? {
            let mut fetched = Row::new();
            for (index, name) in names.iter().enumerate() {
                fetched.insert(name.clone(), Value::from(row.get_ref(index)?));
            }
            result.push(fetched);
        }
        Ok(result)
    }

    /// `executeStatement()`: runs a data manipulation statement with named parameters (`:name`)
    /// and returns the number of affected rows.
    pub fn execute_statement(
        &self,
        sql: &str,
        parameters: &[(String, Value)],
    ) -> Result<u64, Error> {
        let mut statement = self.sqlite.prepare(sql)?;
        let parameters = bound_parameters(&statement, parameters)?;
        Ok(statement.execute(parameters.as_slice())? as u64)
    }

    /// `SchemaInformation::listTableColumnNames()`: the columns in table order.
    pub fn table_column_names(&self, table: &str) -> Result<Vec<String>, Error> {
        let sql = format!("PRAGMA table_info({})", self.quote_identifier(table));
        Ok(self
            .fetch_all(&sql, &[])?
            .iter()
            .filter_map(|row| row.get("name").map(Value::as_string))
            .collect())
    }

    /// `SchemaInformation::getTableInfo()`: the columns of a table with their Doctrine types.
    /// The result is cached per connection; an unknown table has no columns.
    pub fn table_info(&self, table: &str) -> Result<Rc<TableInfo>, Error> {
        if let Some(info) = self.table_info.borrow().get(table) {
            return Ok(info.clone());
        }
        let sql = format!("PRAGMA table_info({})", self.quote_identifier(table));
        let mut columns = IndexMap::new();
        for row in self.fetch_all(&sql, &[])? {
            let name = row.get("name").map(Value::as_string).unwrap_or_default();
            let declared = row.get("type").map(Value::as_string).unwrap_or_default();
            let default = row
                .get("dflt_value")
                .filter(|value| !value.is_null())
                .map(Value::as_string);
            columns.insert(
                name.clone(),
                ColumnInfo {
                    name,
                    column_type: ColumnType::from_sqlite(&declared_type_name(&declared)),
                    not_null: row.get("notnull").map(Value::as_int) == Some(1),
                    default,
                },
            );
        }
        let info = Rc::new(TableInfo {
            name: table.to_string(),
            columns,
        });
        self.table_info
            .borrow_mut()
            .insert(table.to_string(), info.clone());
        Ok(info)
    }

    /// Raw `INSERT` of one row: values are bound as they are, without type conversion.
    pub fn insert(&self, table: &str, row: &Row) -> Result<(), Error> {
        self.insert_bound(table, row.iter().map(|(c, v)| (c.as_str(), v.clone())))
            .map(|_| ())
    }

    fn insert_bound<'v>(
        &self,
        table: &str,
        values: impl Iterator<Item = (&'v str, Value)>,
    ) -> Result<u64, Error> {
        let (columns, values): (Vec<String>, Vec<Value>) = values
            .map(|(column, value)| (self.quote_identifier(column), value))
            .unzip();
        let sql = if columns.is_empty() {
            format!(
                "INSERT INTO {} DEFAULT VALUES",
                self.quote_identifier(table)
            )
        } else {
            let placeholders: Vec<String> = (1..=columns.len()).map(|i| format!("?{i}")).collect();
            format!(
                "INSERT INTO {} ({}) VALUES ({})",
                self.quote_identifier(table),
                columns.join(", "),
                placeholders.join(", ")
            )
        };
        let values: Vec<&dyn rusqlite::ToSql> = values
            .iter()
            .map(|value| value as &dyn rusqlite::ToSql)
            .collect();
        Ok(self.sqlite.execute(&sql, values.as_slice())? as u64)
    }

    /// Converts a value for a column like `Connection::ensureDatabaseValueTypes()` with the
    /// Doctrine type of the column; columns not in the table are bound as strings.
    pub fn database_value(&self, table: &str, column: &str, value: &Value) -> Result<Value, Error> {
        let binding = self
            .table_info(table)?
            .column_type(column)
            .map_or(ParameterType::String, ColumnType::binding);
        Ok(binding.bind(value))
    }

    fn typed(&self, table: &str, data: &Row) -> Result<Vec<(String, Value)>, Error> {
        data.iter()
            .map(|(column, value)| Ok((column.clone(), self.database_value(table, column, value)?)))
            .collect()
    }

    /// `Connection::insert()`: inserts one row with the values converted to their column types,
    /// returns the number of affected rows.
    pub fn insert_typed(&self, table: &str, data: &Row) -> Result<u64, Error> {
        let values = self.typed(table, data)?;
        self.insert_bound(table, values.iter().map(|(c, v)| (c.as_str(), v.clone())))
    }

    /// `Connection::bulkInsert()`: inserts rows of values for the given columns.
    pub fn bulk_insert(
        &self,
        table: &str,
        rows: &[Vec<Value>],
        columns: &[&str],
    ) -> Result<u64, Error> {
        let mut affected = 0;
        for values in rows {
            let data: Row = columns
                .iter()
                .zip(values)
                .map(|(column, value)| (column.to_string(), value.clone()))
                .collect();
            affected += self.insert_typed(table, &data)?;
        }
        Ok(affected)
    }

    /// `Connection::update()`: `UPDATE table SET data WHERE identifiers`, with the values of
    /// both converted to their column types. Returns the number of affected rows.
    pub fn update(&self, table: &str, data: &Row, identifiers: &Row) -> Result<u64, Error> {
        if data.is_empty() {
            return Ok(0);
        }
        let mut parameters = Vec::new();
        let mut assignments = Vec::new();
        for (index, (column, value)) in self.typed(table, data)?.into_iter().enumerate() {
            assignments.push(format!("{} = :v{index}", self.quote_identifier(&column)));
            parameters.push((format!(":v{index}"), value));
        }
        let conditions = self.conditions(table, identifiers, &mut parameters)?;
        let mut sql = format!(
            "UPDATE {} SET {}",
            self.quote_identifier(table),
            assignments.join(", ")
        );
        if !conditions.is_empty() {
            sql.push_str(&format!(" WHERE {}", conditions.join(" AND ")));
        }
        self.execute_statement(&sql, &parameters)
    }

    /// `Connection::delete()`: `DELETE FROM table WHERE identifiers`. Returns the number of
    /// affected rows.
    pub fn delete(&self, table: &str, identifiers: &Row) -> Result<u64, Error> {
        let mut parameters = Vec::new();
        let conditions = self.conditions(table, identifiers, &mut parameters)?;
        let mut sql = format!("DELETE FROM {}", self.quote_identifier(table));
        if !conditions.is_empty() {
            sql.push_str(&format!(" WHERE {}", conditions.join(" AND ")));
        }
        self.execute_statement(&sql, &parameters)
    }

    fn conditions(
        &self,
        table: &str,
        identifiers: &Row,
        parameters: &mut Vec<(String, Value)>,
    ) -> Result<Vec<String>, Error> {
        let mut conditions = Vec::new();
        for (index, (column, value)) in self.typed(table, identifiers)?.into_iter().enumerate() {
            if value.is_null() {
                conditions.push(format!("{} IS NULL", self.quote_identifier(&column)));
            } else {
                conditions.push(format!("{} = :w{index}", self.quote_identifier(&column)));
                parameters.push((format!(":w{index}"), value));
            }
        }
        Ok(conditions)
    }

    /// `lastInsertId()`: the rowid of the last inserted row.
    pub fn last_insert_id(&self) -> i64 {
        self.sqlite.last_insert_rowid()
    }

    /// `beginTransaction()`; nested calls create savepoints like Doctrine does.
    pub fn begin_transaction(&self) -> Result<(), Error> {
        let level = self.transaction_nesting.get();
        if level == 0 {
            self.sqlite.execute_batch("BEGIN")?;
        } else {
            self.sqlite
                .execute_batch(&format!("SAVEPOINT DOCTRINE_{}", level + 1))?;
        }
        self.transaction_nesting.set(level + 1);
        Ok(())
    }

    /// `commit()` of the innermost transaction.
    pub fn commit(&self) -> Result<(), Error> {
        let level = self.transaction_nesting.get();
        match level {
            0 => return Err(Error::new(0, "There is no active transaction.")),
            1 => self.sqlite.execute_batch("COMMIT")?,
            _ => self
                .sqlite
                .execute_batch(&format!("RELEASE SAVEPOINT DOCTRINE_{level}"))?,
        }
        self.transaction_nesting.set(level - 1);
        Ok(())
    }

    /// `rollBack()` of the innermost transaction.
    pub fn roll_back(&self) -> Result<(), Error> {
        let level = self.transaction_nesting.get();
        match level {
            0 => return Err(Error::new(0, "There is no active transaction.")),
            1 => self.sqlite.execute_batch("ROLLBACK")?,
            _ => self
                .sqlite
                .execute_batch(&format!("ROLLBACK TO SAVEPOINT DOCTRINE_{level}"))?,
        }
        self.transaction_nesting.set(level - 1);
        Ok(())
    }

    pub fn is_transaction_active(&self) -> bool {
        self.transaction_nesting.get() > 0
    }

    /// `transactional()`: runs the function in a transaction that is committed when it returns
    /// `Ok` and rolled back when it returns `Err`.
    pub fn transactional<T, E: From<Error>>(
        &self,
        function: impl FnOnce(&Self) -> Result<T, E>,
    ) -> Result<T, E> {
        self.begin_transaction()?;
        match function(self) {
            Ok(value) => {
                self.commit()?;
                Ok(value)
            }
            Err(error) => {
                self.roll_back()?;
                Err(error)
            }
        }
    }
}

/// The parameters the statement uses: like Doctrine's parameter expansion, named parameters the
/// SQL does not reference are left out.
fn bound_parameters<'p>(
    statement: &rusqlite::Statement<'_>,
    parameters: &'p [(String, Value)],
) -> Result<Vec<(&'p str, &'p dyn rusqlite::ToSql)>, Error> {
    let mut bound = Vec::with_capacity(parameters.len());
    for (name, value) in parameters {
        if statement.parameter_index(name)?.is_some() {
            bound.push((name.as_str(), value as &dyn rusqlite::ToSql));
        }
    }
    Ok(bound)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn connection() -> Connection {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE \"t\" (\"uid\" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, \
                 \"pid\" INTEGER UNSIGNED DEFAULT 0 NOT NULL, \"title\" VARCHAR(255) DEFAULT '' NOT NULL, \
                 \"data\" BLOB DEFAULT NULL)",
            )
            .unwrap();
        connection
    }

    fn row(pairs: &[(&str, Value)]) -> Row {
        pairs
            .iter()
            .map(|(column, value)| (column.to_string(), value.clone()))
            .collect()
    }

    #[test]
    fn writes_with_column_types() {
        let connection = connection();
        let affected = connection
            .insert_typed(
                "t",
                &row(&[
                    ("pid", Value::from("3abc")),
                    ("title", Value::Int(5)),
                    ("data", Value::from("x")),
                ]),
            )
            .unwrap();
        assert_eq!(affected, 1);
        assert_eq!(connection.last_insert_id(), 1);
        let stored = connection
            .fetch_all("SELECT pid, title, typeof(data) AS kind FROM t", &[])
            .unwrap();
        assert_eq!(stored[0]["pid"], Value::Int(3));
        assert_eq!(stored[0]["title"], Value::from("5"));
        assert_eq!(stored[0]["kind"], Value::from("blob"));

        let updated = connection
            .update(
                "t",
                &row(&[("title", Value::from("new"))]),
                &row(&[("uid", Value::from("1"))]),
            )
            .unwrap();
        assert_eq!(updated, 1);
        assert_eq!(
            connection
                .update(
                    "t",
                    &row(&[("title", Value::from("x"))]),
                    &row(&[("uid", Value::Int(9))])
                )
                .unwrap(),
            0
        );
        assert_eq!(
            connection
                .delete("t", &row(&[("uid", Value::Int(1))]))
                .unwrap(),
            1
        );
    }

    #[test]
    fn ignores_unreferenced_parameters() {
        let connection = connection();
        let parameters = [
            (":dcValue1".to_string(), Value::Int(0)),
            (":dcValue2".to_string(), Value::from("a")),
        ];
        let rows = connection
            .fetch_all("SELECT :dcValue2 AS title", &parameters)
            .unwrap();
        assert_eq!(rows[0]["title"], Value::from("a"));
    }

    #[test]
    fn rolls_back_transactions() {
        let connection = connection();
        let result: Result<(), Error> = connection.transactional(|connection| {
            connection.insert_typed("t", &row(&[("title", Value::from("a"))]))?;
            connection.transactional(|connection| {
                connection.insert_typed("t", &row(&[("title", Value::from("b"))]))?;
                Err::<(), Error>(Error::new(1, "inner"))
            })?;
            Ok(())
        });
        assert!(result.is_err());
        assert!(!connection.is_transaction_active());
        let count = connection
            .fetch_all("SELECT COUNT(*) AS c FROM t", &[])
            .unwrap();
        assert_eq!(count[0]["c"], Value::Int(0));
    }
}
