//! `ConnectionMigrator` and `Comparator`: creates the tables of a new database, and adds tables,
//! fields and indexes to an existing one.
//!
//! Only statements that add something are run. Everything that changes or removes what exists is
//! reported with the statements the database analyzer of the original offers for it.
//!
//! SQLite and PostgreSQL run an update in one transaction, so an error leaves the database as it
//! was. MariaDB and MySQL end a transaction with every statement of this kind: there each
//! statement is complete or did not happen, an error leaves the statements before it done, and
//! the next update starts from what the database has then.

use std::collections::HashSet;

use indexmap::IndexMap;
use typo3_database::{Connection, Platform};

use crate::expected::column_name;
use crate::platform::Target;
use crate::table::{Column, Index, Table, Type};
use crate::{Error, mysql, postgres, sqlite, unsupported};

/// Something [`update`] adds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Table {
        table: String,
    },
    Field {
        table: String,
        field: String,
    },
    Index {
        table: String,
        index: String,
    },
    /// PostgreSQL keeps comments apart from the table.
    Comment {
        table: String,
    },
}

/// A difference that [`update`] only reports, because it could change or remove content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Difference {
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
    /// Storage engine, row format, character set or collation of a table on MariaDB and MySQL.
    ChangedTableOptions {
        table: String,
    },
}

/// A difference with the statements the original would run for it. They are never run here. An
/// unused table or field is renamed first and dropped when it has the prefix `zzz_deleted_`.
/// SQLite has no statements: the original recreates the table there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    pub difference: Difference,
    pub statements: Vec<String>,
}

impl std::fmt::Display for Change {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Change::Table { table } => write!(f, "new table {table}"),
            Change::Field { table, field } => write!(f, "new field {table}.{field}"),
            Change::Index { table, index } => write!(f, "new index {index} of {table}"),
            Change::Comment { table } => write!(f, "comment of {table}"),
        }
    }
}

impl std::fmt::Display for Difference {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Difference::UnusedTable { table } => write!(f, "unused table {table}"),
            Difference::UnusedField { table, field } => write!(f, "unused field {table}.{field}"),
            Difference::UnusedIndex { table, index } => {
                write!(f, "unused index {index} of {table}")
            }
            Difference::ChangedField {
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
            Difference::ChangedIndex { table, index } => {
                write!(f, "changed index {index} of {table}")
            }
            Difference::RenamedIndex {
                table,
                index,
                expected,
            } => {
                write!(f, "index {index} of {table} is now named {expected}")
            }
            Difference::BlockedIndex { table, index } => {
                write!(f, "new index {index} of {table} needs a changed field")
            }
            Difference::ChangedTableOptions { table } => {
                write!(f, "changed options of table {table}")
            }
        }
    }
}

impl std::fmt::Display for Pending {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.difference.fmt(f)
    }
}

/// The difference between a database and the expected tables.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    /// What is new, with its statement.
    pub changes: Vec<(Change, String)>,
    pub pending: Vec<Pending>,
}

/// Creates the tables of an empty database, or adds what is missing. Content stays as it is.
///
/// On SQLite and PostgreSQL an error undoes everything. On MariaDB and MySQL the statements
/// before the failed one stay, which the message says; running the update again continues there.
pub fn update(connection: &Connection, expected: &[Table]) -> Result<Plan, Error> {
    if connection.platform().is_mysql_like() {
        let plan = plan(connection, expected)?;
        run(connection, &plan).map_err(|(done, mut error)| {
            if done > 0 {
                error.message += &format!(
                    " ({done} of {} changes are done and stay)",
                    plan.changes.len()
                );
            }
            error
        })?;
        return Ok(plan);
    }
    connection.transactional(|connection| {
        let plan = plan(connection, expected)?;
        run(connection, &plan).map_err(|(_, error)| error)?;
        Ok(plan)
    })
}

/// Runs the changes; an error comes with the number of changes done before it.
fn run(connection: &Connection, plan: &Plan) -> Result<(), (usize, Error)> {
    for (done, (change, statement)) in plan.changes.iter().enumerate() {
        connection.execute_batch(statement).map_err(|mut error| {
            error.message = format!("{change}: {} in: {statement}", error.message);
            (done, error)
        })?;
    }
    Ok(())
}

/// What recreates the tables of the database, the `schema` of an instance snapshot: statements
/// in the order to run them.
pub fn stored_schema(connection: &Connection) -> Result<Vec<String>, Error> {
    match connection.platform() {
        Platform::Sqlite => {
            let sql =
                "SELECT sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%'";
            strings(connection, sql, "sql")
        }
        Platform::MariaDb | Platform::MySql => mysql::stored_schema(connection),
        Platform::PostgreSql => postgres::stored_schema(connection),
    }
}

pub(crate) fn strings(
    connection: &Connection,
    sql: &str,
    column: &str,
) -> Result<Vec<String>, Error> {
    let rows = connection.fetch_all(sql, &[])?;
    Ok(rows.iter().map(|row| row[column].as_string()).collect())
}

/// What a database has, as the schema manager of Doctrine DBAL reads it.
#[derive(Default)]
pub(crate) struct Current {
    pub tables: Vec<CurrentTable>,
    pub views: Vec<String>,
    /// MariaDB and MySQL: character set and collation of the database, and how the server maps
    /// one to the other.
    pub charsets: mysql::Charsets,
}

/// A table of the database.
#[derive(Default)]
pub(crate) struct CurrentTable {
    pub name: String,
    /// `Err` for a column whose type Doctrine does not know, with the declared type.
    pub columns: Vec<(String, Result<Column, String>)>,
    pub indexes: Vec<Index>,
    /// MariaDB and MySQL: `engine`, `row_format`, `charset`, `collation`, `collate`, `comment`.
    pub options: IndexMap<String, String>,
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

/// `buildSchemaDiff()` with the reductions of `install($createOnly = true)`.
pub fn plan(connection: &Connection, expected: &[Table]) -> Result<Plan, Error> {
    let target = Target::of(connection)?;
    let current = match target.platform {
        Platform::Sqlite => sqlite::introspect(connection)?,
        Platform::MariaDb | Platform::MySql => mysql::introspect(connection, &target)?,
        Platform::PostgreSql => postgres::introspect(connection, &target)?,
    };
    let mut plan = Plan::default();
    let is_view = |table: &Table| {
        let mut views = current.views.iter();
        views.any(|view| view.eq_ignore_ascii_case(&table.name))
    };
    let mut altered = Vec::new();
    for table in expected.iter().filter(|table| !is_view(table)) {
        let mut tables = current.tables.iter();
        if let Some(current) = tables.find(|current| current.name.eq_ignore_ascii_case(&table.name))
        {
            altered.push((current, table));
            continue;
        }
        plan.changes.extend(create_changes(table, &target)?);
    }
    for (table, expected) in altered {
        Comparison {
            target: &target,
            charsets: &current.charsets,
            current: table,
            expected,
        }
        .compare(&mut plan)?;
    }
    for table in &current.tables {
        if !expected
            .iter()
            .any(|expected| expected.name.eq_ignore_ascii_case(&table.name))
        {
            plan.pending.push(Pending {
                difference: Difference::UnusedTable {
                    table: table.name.clone(),
                },
                statements: target.unused_table_sql(&table.name),
            });
        }
    }
    Ok(plan)
}

/// The statements of a new table, each with what it adds.
fn create_changes(table: &Table, target: &Target) -> Result<Vec<(Change, String)>, Error> {
    let name = || table.name.clone();
    let mut statements = target.create_sql(table)?.into_iter();
    let mut changes = Vec::new();
    changes.extend(
        statements
            .next()
            .map(|sql| (Change::Table { table: name() }, sql)),
    );
    // MariaDB and MySQL create the indexes with the table
    if !target.platform.is_mysql_like() {
        let indexes = table.indexes().filter(|index| !index.primary);
        for (index, sql) in indexes.zip(&mut statements) {
            let index = index.name.clone();
            let change = Change::Index {
                table: name(),
                index,
            };
            changes.push((change, sql));
        }
    }
    changes.extend(statements.map(|sql| (Change::Comment { table: name() }, sql)));
    Ok(changes)
}

/// `Comparator::compareTables()` for one table.
struct Comparison<'a> {
    target: &'a Target,
    charsets: &'a mysql::Charsets,
    current: &'a CurrentTable,
    expected: &'a Table,
}

impl Comparison<'_> {
    /// The column as the messages show it: `getColumnDeclarationSQL()`.
    fn declaration(&self, column: &Column) -> Result<String, Error> {
        let declaration = self.target.declaration(column)?;
        Ok(match self.target.platform {
            Platform::Sqlite if !column.comment.is_empty() => {
                format!("{declaration} --{}", column.comment)
            }
            _ => declaration,
        })
    }

    /// `columnsEqual()` of the platform: what has to be equal.
    fn comparable(&self, column: &Column) -> Result<String, Error> {
        let declaration = self.declaration(column)?;
        Ok(match self.target.platform {
            Platform::PostgreSql => format!("{declaration} {:?}", column.comment),
            _ => declaration,
        })
    }

    /// `MySQL\Comparator::normalizeTable()`: on MariaDB and MySQL a column is compared and
    /// shown without the character set and the collation of its table.
    fn normalized(&self, column: &Column, options: &IndexMap<String, String>) -> Column {
        if self.target.platform.is_mysql_like() {
            self.charsets.normalized(column, options)
        } else {
            column.clone()
        }
    }

    fn pending(&self, plan: &mut Plan, difference: Difference, statements: Vec<String>) {
        plan.pending.push(Pending {
            difference,
            statements,
        });
    }

    fn compare(&self, plan: &mut Plan) -> Result<(), Error> {
        let (target, current, expected) = (self.target, self.current, self.expected);
        let table = || current.name.clone();
        let old = |column: &Column| self.normalized(column, &current.options);
        let new = |column: &Column| self.normalized(column, &expected.options);

        if let Some(statement) = mysql::table_options_sql(current, expected, target) {
            let difference = Difference::ChangedTableOptions { table: table() };
            self.pending(plan, difference, vec![statement]);
        }

        let mut changed = HashSet::new();
        let mut unused = Vec::new();
        for (field, column) in &current.columns {
            let column = column.as_ref().map(old);
            let Some(new_column) = expected.column(field).map(new) else {
                let difference = Difference::UnusedField {
                    table: table(),
                    field: field.clone(),
                };
                let statements =
                    target.unused_field_sql(&current.name, field, column.as_ref().ok())?;
                self.pending(plan, difference, statements);
                unused.push((field, column));
                continue;
            };
            let equal = match &column {
                Ok(column) => self.comparable(column)? == self.comparable(&new_column)?,
                Err(_) => false,
            };
            if !equal {
                changed.insert(field.to_ascii_lowercase());
                let difference = Difference::ChangedField {
                    table: table(),
                    field: field.clone(),
                    current: match &column {
                        Ok(column) => self.declaration(column)?,
                        Err(declared) => declared.to_string(),
                    },
                    expected: self.declaration(&new_column)?,
                };
                let mut statements = match &column {
                    Ok(column) => target.changed_field_sql(&current.name, column, &new_column)?,
                    Err(_) => Vec::new(),
                };
                if let Ok(column) = &column
                    && empties_index(&current.name, column, &new_column)
                    && target.platform != Platform::Sqlite
                {
                    let table = target.soft_quote(&current.name);
                    statements.insert(0, format!("TRUNCATE {table}"));
                }
                self.pending(plan, difference, statements);
            }
        }

        let mut added = Vec::new();
        // Doctrine takes a new field for a renamed one, if exactly one unused field equals it.
        // TYPO3 then adds it after the others.
        let mut renamed: Vec<(&String, Column)> = Vec::new();
        for column in expected
            .columns()
            .filter(|column| !current.has_column(&column.name))
        {
            let column = new(column);
            let comparable = self.comparable(&column)?;
            let mut equal = Vec::new();
            for (field, unused) in &unused {
                if let Ok(unused) = unused
                    && self.comparable(unused)? == comparable
                {
                    equal.push(*field);
                }
            }
            match equal[..] {
                [field] if !renamed.iter().any(|(name, _)| *name == field) => {
                    renamed.push((field, column))
                }
                _ => added.push((column, false)),
            }
        }
        added.extend(renamed.into_iter().map(|(_, column)| (column, true)));
        // MariaDB and MySQL need the key of a counting field in the same statement
        let mut primary_added = false;
        for (column, soft) in added {
            let mut statements = target
                .add_column_sql(&current.name, &column, soft)?
                .into_iter();
            if column.auto_increment && target.platform != Platform::PostgreSql {
                let primary = expected.primary_key().filter(|primary| {
                    target.platform.is_mysql_like()
                        && !current.indexes.iter().any(|index| index.primary)
                        && primary.columns.contains(&column.name)
                });
                let Some(primary) = primary else {
                    return Err(unsupported(format!(
                        "new AUTO_INCREMENT field {}.{} of an existing table",
                        current.name, column.name
                    )));
                };
                let key = mysql::add_index_on("", primary, target);
                let key = key.trim_start_matches("ALTER TABLE  ");
                statements =
                    vec![format!("{}, {key}", statements.next().unwrap_or_default())].into_iter();
                primary_added = true;
            }
            let change = Change::Field {
                table: table(),
                field: column.name.clone(),
            };
            plan.changes
                .extend(statements.next().map(|sql| (change, sql)));
            plan.changes
                .extend(statements.map(|sql| (Change::Comment { table: table() }, sql)));
        }

        let current_primary = current.indexes.iter().find(|index| index.primary);
        let mut added: Vec<&Index> = expected
            .indexes()
            .filter(|index| {
                (!index.primary || (current_primary.is_none() && !primary_added))
                    && current.index(&index.name).is_none()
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
                    let difference = Difference::ChangedIndex {
                        table: table(),
                        index: new.name.clone(),
                    };
                    let statements = target.changed_index_sql(current, new)?;
                    self.pending(plan, difference, statements);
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
        let renamed: Vec<(String, &Index)> = added
            .iter()
            .filter_map(|new| Some((equal_pairs(new, &unused, &added)?, *new)))
            .collect();
        added.retain(|index| !renamed.iter().any(|(_, new)| new.name == index.name));
        unused.retain(|index| !renamed.iter().any(|(old, _)| *old == index.name));
        for index in unused {
            let difference = Difference::UnusedIndex {
                table: table(),
                index: index.name.clone(),
            };
            let statements = target.drop_index_sql(current, index)?;
            self.pending(plan, difference, statements);
        }
        for (index, new) in renamed {
            let statements = target.renamed_index_sql(&current.name, &index, new);
            let difference = Difference::RenamedIndex {
                table: table(),
                index,
                expected: new.name.clone(),
            };
            self.pending(plan, difference, statements);
        }
        for index in added {
            let name = index.name.clone();
            let statement = target.add_index_sql(&current.name, index);
            if index
                .columns
                .iter()
                .any(|column| changed.contains(&column_name(column).to_ascii_lowercase()))
            {
                let difference = Difference::BlockedIndex {
                    table: table(),
                    index: name,
                };
                self.pending(plan, difference, vec![statement]);
            } else if index.primary && target.platform == Platform::Sqlite {
                return Err(unsupported(format!(
                    "new primary key of the existing table {}",
                    current.name
                )));
            } else {
                let change = Change::Index {
                    table: table(),
                    index: name,
                };
                plan.changes.push((change, statement));
            }
        }
        Ok(())
    }
}

/// `getIndexedSearchTruncateTablePrerequisiteStatements()`: the original empties a table of
/// indexed_search before a hash in it changes from a number to a text.
fn empties_index(table: &str, old: &Column, new: &Column) -> bool {
    let fields: &[&str] = match table {
        "index_phash" => &["phash", "phash_grouping", "contentHash"],
        "index_fulltext" => &["phash"],
        "index_rel" => &["phash", "wid"],
        "index_words" => &["wid"],
        "index_section" => &["phash", "phash_t3"],
        "index_grlist" => &["phash", "phash_x", "hash_gr_list"],
        _ => &[],
    };
    old.column_type == Type::Integer
        && matches!(new.column_type, Type::String | Type::Guid)
        && fields.contains(&old.name.as_str())
}
