//! `ConnectionMigrator` and `Comparator` for SQLite: creates the tables of a new database, and adds
//! tables, fields and indexes to an existing one.
//!
//! The original recreates a table to add an index: it copies the records to a temporary table,
//! drops the table and ignores errors on the way. Here all statements only add something and run
//! in one transaction, so an error leaves the database as it was.

use std::collections::HashSet;

use typo3_database::{Connection, Row, Value};
use typo3_php::pcre::{preg_match, preg_quote, preg_replace};

use crate::table::{Column, Index, Table, Type, quote};
use crate::{Error, unsupported};

/// Something [`update`] adds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Table { table: String },
    Field { table: String, field: String },
    Index { table: String, index: String },
}

/// A difference that [`update`] only reports, because it could change or remove content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pending {
    UnusedTable {
        table: String,
    },
    UnusedField {
        table: String,
        field: String,
    },
    UnusedIndex {
        table: String,
        index: String,
    },
    ChangedField {
        table: String,
        field: String,
        current: String,
        expected: String,
    },
    ChangedIndex {
        table: String,
        index: String,
    },
    /// The database has the index with another name.
    RenamedIndex {
        table: String,
        index: String,
        expected: String,
    },
    /// A new index of a changed field.
    BlockedIndex {
        table: String,
        index: String,
    },
}

impl std::fmt::Display for Change {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Change::Table { table } => write!(f, "new table {table}"),
            Change::Field { table, field } => write!(f, "new field {table}.{field}"),
            Change::Index { table, index } => write!(f, "new index {index} of {table}"),
        }
    }
}

impl std::fmt::Display for Pending {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Pending::UnusedTable { table } => write!(f, "unused table {table}"),
            Pending::UnusedField { table, field } => write!(f, "unused field {table}.{field}"),
            Pending::UnusedIndex { table, index } => write!(f, "unused index {index} of {table}"),
            Pending::ChangedField {
                table,
                field,
                current,
                expected,
            } => {
                write!(
                    f,
                    "field {table}.{field} is {current} instead of {expected}"
                )
            }
            Pending::ChangedIndex { table, index } => write!(f, "changed index {index} of {table}"),
            Pending::RenamedIndex {
                table,
                index,
                expected,
            } => {
                write!(f, "index {index} of {table} is now named {expected}")
            }
            Pending::BlockedIndex { table, index } => {
                write!(f, "new index {index} of {table} needs a changed field")
            }
        }
    }
}

/// The difference between a database and the expected tables.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    /// What is new, with its statement.
    pub changes: Vec<(Change, String)>,
    pub pending: Vec<Pending>,
}

/// Creates the tables of an empty database, or adds what is missing. Content stays as it is, and
/// an error undoes everything.
pub fn update(connection: &Connection, expected: &[Table]) -> Result<Plan, Error> {
    connection.transactional(|connection| {
        let plan = plan(connection, expected)?;
        for (change, statement) in &plan.changes {
            connection.execute_batch(statement).map_err(|error| {
                Error::new(
                    error.code,
                    format!("{change}: {} in: {statement}", error.message),
                )
            })?;
        }
        Ok(plan)
    })
}

/// The statements of `sqlite_master`, the `schema` of an instance snapshot.
pub fn stored_schema(connection: &Connection) -> Result<Vec<String>, Error> {
    let sql = "SELECT sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%'";
    strings(connection, sql, "sql")
}

fn strings(connection: &Connection, sql: &str, column: &str) -> Result<Vec<String>, Error> {
    let rows = connection.fetch_all(sql, &[])?;
    Ok(rows.iter().map(|row| row[column].as_string()).collect())
}

/// `buildSchemaDiff()` with the reductions of `install($createOnly = true)`.
pub fn plan(connection: &Connection, expected: &[Table]) -> Result<Plan, Error> {
    let mut plan = Plan::default();
    let views = strings(
        connection,
        "SELECT name FROM sqlite_master WHERE type = 'view'",
        "name",
    )?;
    let is_view = |table: &Table| views.iter().any(|v| v.eq_ignore_ascii_case(&table.name));
    let tables = connection.fetch_all(
        "SELECT name, sql FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
        &[],
    )?;
    let mut altered = Vec::new();
    for table in expected.iter().filter(|table| !is_view(table)) {
        let current = tables
            .iter()
            .find(|row| row["name"].as_string().eq_ignore_ascii_case(&table.name));
        if let Some(current) = current {
            altered.push((introspect(connection, current)?, table));
            continue;
        }
        let mut statements = table.create_sql()?.into_iter();
        let change = Change::Table {
            table: table.name.clone(),
        };
        plan.changes
            .extend(statements.next().map(|sql| (change, sql)));
        let indexes = table.indexes().filter(|index| !index.primary);
        plan.changes
            .extend(indexes.zip(statements).map(|(index, sql)| {
                let (table, index) = (table.name.clone(), index.name.clone());
                (Change::Index { table, index }, sql)
            }));
    }
    for (current, table) in altered {
        compare(&current, table, &mut plan)?;
    }
    for row in &tables {
        let table = row["name"].as_string();
        if !expected
            .iter()
            .any(|expected| expected.name.eq_ignore_ascii_case(&table))
        {
            plan.pending.push(Pending::UnusedTable { table });
        }
    }
    Ok(plan)
}

/// A table of the database.
struct CurrentTable {
    name: String,
    /// `None` for a column whose type Doctrine does not know, with the declared type.
    columns: Vec<(String, Result<Column, String>)>,
    indexes: Vec<Index>,
}

impl CurrentTable {
    fn has_column(&self, name: &str) -> bool {
        self.columns
            .iter()
            .any(|(column, _)| column.eq_ignore_ascii_case(name))
    }

    fn index(&self, name: &str) -> Option<&Index> {
        self.indexes
            .iter()
            .find(|index| index.name.eq_ignore_ascii_case(name))
    }
}

/// The column with its comment, as Doctrine compares it.
fn declaration(column: &Column) -> Result<String, Error> {
    let declaration = column.declaration()?;
    Ok(if column.comment.is_empty() {
        declaration
    } else {
        format!("{declaration} --{}", column.comment)
    })
}

/// `Comparator::compareTables()`.
fn compare(current: &CurrentTable, expected: &Table, plan: &mut Plan) -> Result<(), Error> {
    let table = || current.name.clone();
    let mut changed = HashSet::new();
    let mut unused = Vec::new();
    for (field, column) in &current.columns {
        let Some(new) = expected.column(field) else {
            unused.push((field, column));
            plan.pending.push(Pending::UnusedField {
                table: table(),
                field: field.clone(),
            });
            continue;
        };
        let old = match column {
            Ok(column) => declaration(column)?,
            Err(declared) => declared.clone(),
        };
        let new = declaration(new)?;
        if old != new {
            changed.insert(field.to_ascii_lowercase());
            plan.pending.push(Pending::ChangedField {
                table: table(),
                field: field.clone(),
                current: old,
                expected: new,
            });
        }
    }

    let mut added = Vec::new();
    // Doctrine takes a new field for a renamed one, if exactly one unused field equals it. TYPO3
    // then adds it after the others.
    let mut renamed: Vec<(&String, &Column)> = Vec::new();
    for column in expected
        .columns()
        .filter(|column| !current.has_column(&column.name))
    {
        let new = declaration(column)?;
        let mut equal = Vec::new();
        for (field, old) in &unused {
            if let Ok(old) = old
                && declaration(old)? == new
            {
                equal.push(*field);
            }
        }
        match equal[..] {
            [field] if !renamed.iter().any(|(name, _)| *name == field) => {
                renamed.push((field, column))
            }
            _ => added.push(column),
        }
    }
    added.extend(renamed.into_iter().map(|(_, column)| column));
    for column in added {
        if column.auto_increment {
            return Err(unsupported(format!(
                "new AUTO_INCREMENT field {}.{} of an existing table",
                current.name, column.name
            )));
        }
        let change = Change::Field {
            table: table(),
            field: column.name.clone(),
        };
        plan.changes.push((change, column.add_sql(&current.name)?));
    }

    let current_primary = current.indexes.iter().find(|index| index.primary);
    let mut added: Vec<&Index> = expected
        .indexes()
        .filter(|index| {
            (!index.primary || current_primary.is_none()) && current.index(&index.name).is_none()
        })
        .collect();
    let mut unused = Vec::new();
    for index in &current.indexes {
        let new = if index.primary {
            expected.primary_key()
        } else {
            expected.index(&index.name)
        };
        match new {
            None => unused.push(index),
            Some(new) if !index.equals(new) => {
                let index = new.name.clone();
                plan.pending.push(Pending::ChangedIndex {
                    table: table(),
                    index,
                });
            }
            Some(_) => {}
        }
    }
    let equal_pairs = |new: &Index, unused: &[&Index], added: &[&Index]| {
        let old: Vec<String> = (unused.iter().filter(|old| old.equals(new)))
            .map(|old| old.name.clone())
            .collect();
        let count = added.iter().filter(|other| other.equals(new)).count();
        (old.len() == 1 && count == 1).then(|| old[0].clone())
    };
    let renamed: Vec<(String, String)> = added
        .iter()
        .filter_map(|new| Some((equal_pairs(new, &unused, &added)?, new.name.clone())))
        .collect();
    added.retain(|index| !renamed.iter().any(|(_, new)| *new == index.name));
    unused.retain(|index| !renamed.iter().any(|(old, _)| *old == index.name));
    for index in unused {
        plan.pending.push(Pending::UnusedIndex {
            table: table(),
            index: index.name.clone(),
        });
    }
    for (index, expected) in renamed {
        plan.pending.push(Pending::RenamedIndex {
            table: table(),
            index,
            expected,
        });
    }
    for index in added {
        let name = index.name.clone();
        if index
            .columns
            .iter()
            .any(|column| changed.contains(&column.to_ascii_lowercase()))
        {
            plan.pending.push(Pending::BlockedIndex {
                table: table(),
                index: name,
            });
        } else if index.primary {
            return Err(unsupported(format!(
                "new primary key of the existing table {}",
                current.name
            )));
        } else {
            let change = Change::Index {
                table: table(),
                index: name,
            };
            plan.changes.push((change, index.create_sql(&current.name)));
        }
    }
    Ok(())
}

/// `SQLiteSchemaManager`: the columns and indexes of a table, without collations.
fn introspect(connection: &Connection, row: &Row) -> Result<CurrentTable, Error> {
    let name = row["name"].as_string();
    let sql = row["sql"].as_string();
    let table = quote(&name);
    let rows = connection.fetch_all(&format!("PRAGMA table_info({table})"), &[])?;
    let integer_keys: Vec<String> = rows
        .iter()
        .filter(|row| row["pk"].as_int() != 0 && row["type"].as_string() == "INTEGER")
        .map(|row| row["name"].as_string())
        .collect();
    let mut columns = Vec::new();
    for row in &rows {
        let field = row["name"].as_string();
        let column = column(row).map(|mut column| {
            column.auto_increment = integer_keys == [field.as_str()];
            column.comment = comment(&field, &sql);
            column
        });
        columns.push((field, column.ok_or_else(|| row["type"].as_string())));
    }

    let mut indexes = Vec::new();
    let mut primary: Vec<&Row> = rows.iter().filter(|row| row["pk"].as_int() > 0).collect();
    primary.sort_by_key(|row| row["pk"].as_int());
    if !primary.is_empty() {
        indexes.push(Index {
            name: "primary".into(),
            columns: primary.iter().map(|row| row["name"].as_string()).collect(),
            unique: true,
            primary: true,
        });
    }
    for row in connection.fetch_all(&format!("PRAGMA index_list({table})"), &[])? {
        let index = row["name"].as_string();
        if index.starts_with("sqlite_") {
            continue;
        }
        let pragma = format!("PRAGMA index_info({})", quote(&index));
        indexes.push(Index {
            name: index,
            columns: strings(connection, &pragma, "name")?,
            unique: row["unique"].as_int() == 1,
            primary: false,
        });
    }
    Ok(CurrentTable {
        name,
        columns,
        indexes,
    })
}

/// `_getPortableTableColumnDefinition()`, `None` for unknown types.
fn column(row: &Row) -> Option<Column> {
    let declared = row["type"].as_string().to_ascii_lowercase();
    let (name, numbers) = match declared.split_once('(') {
        Some((name, rest)) => {
            let numbers: Result<Vec<i64>, _> = rest
                .strip_suffix(')')?
                .split(',')
                .map(|number| number.trim().parse())
                .collect();
            (name.trim(), numbers.ok()?)
        }
        None => (declared.as_str(), Vec::new()),
    };
    let type_name = name.replace(" unsigned", "");
    let column_type = match type_name.as_str() {
        "bigint" | "bigserial" => Type::BigInt,
        "blob" => Type::Blob,
        "boolean" | "tinyint" => Type::Boolean,
        "char" | "image" | "longvarchar" | "ntext" | "nvarchar" | "string" | "varchar"
        | "varchar2" => Type::String,
        "clob" | "longtext" | "mediumtext" | "text" | "tinytext" => Type::Text,
        "date" => Type::Date,
        "datetime" | "timestamp" => Type::DateTime,
        "decimal" | "numeric" => Type::Decimal,
        "double" | "double precision" | "float" => Type::Float,
        "int" | "integer" | "mediumint" | "serial" => Type::Integer,
        "json" => Type::Json,
        "real" => Type::SmallFloat,
        "smallint" => Type::SmallInt,
        "time" => Type::Time,
        "uuid" => Type::Guid,
        _ => return None,
    };
    let mut column = Column::new(row["name"].as_string(), column_type);
    match numbers[..] {
        [] => {}
        [length] => column.length = Some(length),
        [precision, scale] => (column.precision, column.scale) = (Some(precision), scale),
        _ => return None,
    }
    if column_type == Type::Decimal && column.precision.is_none() {
        return None;
    }
    column.unsigned = type_name != name;
    column.fixed = type_name == "char";
    column.not_null = row["notnull"].as_int() == 1;
    let default = row["dflt_value"].as_string();
    if row["dflt_value"] != Value::Null && default != "NULL" {
        let text = default
            .strip_prefix('\'')
            .and_then(|text| text.strip_suffix('\''));
        column.default = text
            .map_or(default.clone(), |text| text.replace("''", "'"))
            .into();
    }
    Some(column)
}

/// `parseColumnCommentFromSQL()`.
fn comment(column: &str, sql: &str) -> String {
    if !sql.contains("--") {
        return String::new();
    }
    let quoted =
        |name: &str| String::from_utf8_lossy(&preg_quote(name.as_bytes(), Some(b'/'))).into_owned();
    let pattern = format!(
        r"{{[\s(,](?:\W{}\W|\W{}\W)(?:\([^)]*?\)|[^,(])*?,?((?:(?!\n))(?:\s*--[^\n]*\n?)+)}}i",
        quoted(column),
        quoted(&quote(column))
    );
    let Ok(Some(found)) = preg_match(pattern.as_bytes(), sql.as_bytes()) else {
        return String::new();
    };
    let comment = String::from_utf8_lossy(found.get(1).unwrap_or_default()).into_owned();
    preg_replace(
        br"{^\s*--}m",
        b"",
        comment.trim_end_matches('\n').as_bytes(),
        -1,
    )
    .map(|comment| String::from_utf8_lossy(&comment).into_owned())
    .unwrap_or(comment)
}
