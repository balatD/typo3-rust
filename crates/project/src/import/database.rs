//! Copies the content of a database into a new one, also of another system. A row is read, changed
//! where the new system needs it, and written: nothing holds a table in memory.

use std::collections::{BTreeMap, HashMap};

use typo3_database::{Connection, ConnectionParameters, Driver, Error as DatabaseError};
use typo3_database::{ErrorKind, Platform, Row, Value};
use typo3_schema::{Column, StoredTable, Table, Target, create_table, measure, stored_tables};

use super::values::{Problem, convert};
use super::{Area, Finding, Findings, Severity};

/// Rows in one `INSERT`, and the bytes of one where rows are large.
const CHUNK: usize = 200;
const CHUNK_BYTES: usize = 4 << 20;

/// Rows kept of a table the other parts of the import look at.
const KEPT_ROWS: usize = 10_000;
/// The storages of files, the tasks of the scheduler, and what decides about the login.
const KEPT: [&str; 4] = [
    "sys_file_storage",
    "tx_scheduler_task",
    "be_users",
    "be_groups",
];

/// Ids named for a value that is different afterwards.
const EXAMPLES: usize = 5;

/// Tables whose rows TYPO3 makes again: caches, sessions, locks and processed files.
pub fn is_temporary(table: &str) -> bool {
    let table = table.to_ascii_lowercase();
    ["cache_", "cf_", "cachingframework_"]
        .iter()
        .any(|prefix| table.starts_with(prefix))
        || [
            "be_sessions",
            "fe_sessions",
            "fe_session_data",
            "sys_lockedrecords",
            "sys_file_processedfile",
        ]
        .contains(&table.as_str())
}

/// Takes the tables of a database one after another.
pub trait Sink {
    /// The next table with the names of its columns and the next id it gives. Returns whether the
    /// rows are wanted.
    fn table(
        &mut self,
        table: &StoredTable,
        columns: &[String],
        next: Option<i64>,
    ) -> Result<bool, String>;
    fn row(&mut self, row: Vec<Value>) -> Result<(), String>;
    /// The table is complete.
    fn end(&mut self) -> Result<(), String>;
}

pub fn message(error: DatabaseError) -> String {
    format!("database: {}", error.message)
}

/// Hands over all tables as they are at one moment. The connection cannot write. Returns the
/// names of the views.
pub fn read(parameters: &ConnectionParameters, sink: &mut dyn Sink) -> Result<Vec<String>, String> {
    let mut parameters = parameters.clone();
    if parameters.driver == Driver::Mysql {
        // `utf8` of the settings has three bytes, and an emoji would arrive as a question mark.
        parameters.charset = "utf8mb4".into();
        parameters
            .init_commands
            .push("SET SESSION time_zone = '+00:00'".into());
    }
    let connection = Connection::connect_read_only(&parameters).map_err(message)?;
    let next: HashMap<String, i64> = (connection.next_identities().map_err(message)?)
        .into_iter()
        .collect();
    let (tables, views) = stored_tables(&connection).map_err(message)?;
    for mut stored in tables {
        let name = stored.table.name.clone();
        if !is_temporary(&name) {
            measure(&connection, &mut stored).map_err(message)?;
        }
        let columns: Vec<String> = stored.table.columns().map(|c| c.name.clone()).collect();
        if columns.is_empty() || !sink.table(&stored, &columns, next.get(&name).copied())? {
            continue;
        }
        let names: Vec<String> = (columns.iter())
            .map(|column| connection.quote_identifier(column))
            .collect();
        let table = connection.quote_identifier(&name);
        let sql = format!("SELECT {} FROM {table}", names.join(", "));
        let mut result = Ok(());
        connection
            .fetch_each(&sql, &[], &mut |row: Row| {
                if result.is_ok() {
                    result = sink.row(row.values().cloned().collect());
                }
            })
            .map_err(|error| format!("{name}: {}", message(error)))?;
        result?;
        sink.end()?;
    }
    Ok(views)
}

/// A table that was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Copied {
    pub table: String,
    pub rows: u64,
    /// Whether TYPO3 Rust knows it.
    pub is_known: bool,
    pub is_temporary: bool,
}

struct Current {
    name: String,
    columns: Vec<String>,
    definitions: Vec<Column>,
    uid: Option<usize>,
    is_kept: bool,
    chunk: Vec<Vec<Value>>,
    bytes: usize,
}

/// The end of the note about a table nobody needs, which waits for the extensions.
pub const UNUSED: &str = ", but no extension here uses the table";

/// Writes what is read into a new database, or only looks at it (`--check`).
pub struct Load<'a> {
    connection: Option<&'a Connection>,
    target: Target,
    /// The tables the instance needs, by lower-case name.
    expected: HashMap<String, Table>,
    /// Hears the name of a table before it is created.
    creates: &'a mut dyn FnMut(&str) -> Result<(), String>,
    largest: usize,
    current: Option<Current>,
    counters: Vec<(String, String, i64)>,
    different: BTreeMap<(String, String, Problem), (u64, Vec<i64>)>,
    unknown_columns: Vec<(String, String, String)>,
    pub copied: Vec<Copied>,
    pub kept: HashMap<String, Vec<Row>>,
}

impl<'a> Load<'a> {
    /// Without a connection nothing is written, and `target` is the database it would be.
    pub fn new(
        connection: Option<&'a Connection>,
        target: Target,
        expected: Vec<Table>,
        creates: &'a mut dyn FnMut(&str) -> Result<(), String>,
    ) -> Result<Self, String> {
        let largest = match connection {
            Some(connection) => connection.statement_limit().map_err(message)?,
            None => usize::MAX,
        };
        Ok(Self {
            connection,
            target,
            expected: expected
                .into_iter()
                .map(|table| (table.name.to_ascii_lowercase(), table))
                .collect(),
            creates,
            largest,
            current: None,
            counters: Vec::new(),
            different: BTreeMap::new(),
            unknown_columns: Vec::new(),
            copied: Vec::new(),
            kept: HashMap::new(),
        })
    }

    fn write(&mut self) -> Result<(), String> {
        let Some(current) = &mut self.current else {
            return Ok(());
        };
        let rows = std::mem::take(&mut current.chunk);
        current.bytes = 0;
        let Some(connection) = self.connection.filter(|_| !rows.is_empty()) else {
            return Ok(());
        };
        let columns: Vec<&str> = current.columns.iter().map(String::as_str).collect();
        connection
            .bulk_insert_raw(&current.name, &rows, &columns)
            .map_err(|error| {
                let hint = match error.kind {
                    ErrorKind::UniqueConstraintViolation => {
                        ". The new database takes two texts for equal that the old one does not, such as \"a\" and \"A\": choose the system the project has now"
                    }
                    _ => "",
                };
                format!("{}: {}{hint}", current.name, message(error))
            })?;
        Ok(())
    }

    /// Creates the tables the old database does not have, and sets the counters.
    pub fn finish(&mut self) -> Result<(), String> {
        let Some(connection) = self.connection else {
            return Ok(());
        };
        let expected: Vec<Table> = self.expected.values().cloned().collect();
        // Those with rows nobody needs were not created yet
        let present: Vec<String> = (self.copied.iter())
            .filter(|copied| !copied.is_temporary)
            .map(|copied| copied.table.to_ascii_lowercase())
            .collect();
        for table in &expected {
            if !present.contains(&table.name.to_ascii_lowercase()) {
                (self.creates)(&table.name)?;
            }
        }
        typo3_schema::update(connection, &expected).map_err(message)?;
        connection.advance_identities().map_err(message)?;
        for (table, column, next) in &self.counters {
            connection
                .set_next_identity(table, column, *next)
                .map_err(|error| format!("{table}: {}", message(error)))?;
        }
        Ok(())
    }

    /// What the user has to know about the content.
    pub fn report(&self, views: &[String], findings: &mut Findings) {
        let mut push = |severity, subject: &str, detail: String| {
            findings.push(Finding::new(Area::Database, severity, subject, detail));
        };
        let taken = || self.copied.iter().filter(|copied| !copied.is_temporary);
        let rows: u64 = taken().map(|copied| copied.rows).sum();
        push(
            Severity::Taken,
            "Content",
            format!("{} tables with {rows} rows", taken().count()),
        );
        for copied in taken().filter(|copied| !copied.is_known) {
            push(
                Severity::Note,
                &copied.table,
                format!("{} rows were taken over{UNUSED}", copied.rows),
            );
        }
        let temporary: Vec<&str> = (self.copied.iter())
            .filter(|copied| copied.is_temporary)
            .map(|copied| copied.table.as_str())
            .collect();
        if !temporary.is_empty() {
            push(
                Severity::Note,
                "Caches and sessions",
                format!("left out, TYPO3 makes them again: {}", temporary.join(", ")),
            );
        }
        for ((table, column, problem), (count, ids)) in &self.different {
            let ids: Vec<String> = ids.iter().map(i64::to_string).collect();
            let place = match ids.is_empty() {
                true => String::new(),
                false => {
                    let more = if *count > ids.len() as u64 {
                        ", …"
                    } else {
                        ""
                    };
                    format!(" (uid {}{more})", ids.join(", "))
                }
            };
            push(
                Severity::Decision,
                &format!("{table}.{column}"),
                format!("{count} values {}{place}", problem.text()),
            );
        }
        for (table, column, declared) in &self.unknown_columns {
            push(
                Severity::Unsupported,
                &format!("{table}.{column}"),
                format!("columns of the type {declared} are left out"),
            );
        }
        for view in views {
            push(
                Severity::Unsupported,
                view,
                "is a view, which is left out".into(),
            );
        }
    }
}

impl Sink for Load<'_> {
    fn table(
        &mut self,
        stored: &StoredTable,
        columns: &[String],
        next: Option<i64>,
    ) -> Result<bool, String> {
        let name = stored.table.name.clone();
        let known = self.expected.get(&name.to_ascii_lowercase());
        let is_temporary = is_temporary(&name);
        self.copied.push(Copied {
            table: name.clone(),
            rows: 0,
            is_known: known.is_some(),
            is_temporary,
        });
        for (column, declared) in &stored.unknown {
            let entry = (name.clone(), column.clone(), declared.clone());
            self.unknown_columns.push(entry);
        }
        if is_temporary {
            return Ok(false);
        }
        let table = stored
            .for_target(known, &self.target)
            .map_err(|error| format!("{name}: {}", message(error)))?;
        if let Some(connection) = self.connection {
            (self.creates)(&table.name)?;
            create_table(connection, &table)
                .map_err(|error| format!("{name}: {}", message(error)))?;
            if self.target.platform.is_mysql_like() {
                connection.begin_transaction().map_err(message)?;
            }
        }
        if let Some(next) = next
            && let Some(column) = table.columns().find(|column| column.auto_increment)
        {
            self.counters
                .push((table.name.clone(), column.name.clone(), next));
        }
        let definitions = columns
            .iter()
            .map(|column| table.column(column).cloned())
            .collect::<Option<Vec<Column>>>()
            .ok_or_else(|| format!("{name}: a column is missing in the new table"))?;
        self.current = Some(Current {
            uid: columns.iter().position(|column| column == "uid"),
            is_kept: KEPT.contains(&name.as_str()),
            name: table.name.clone(),
            columns: definitions
                .iter()
                .map(|column| column.name.clone())
                .collect(),
            definitions,
            chunk: Vec::new(),
            bytes: 0,
        });
        Ok(true)
    }

    fn row(&mut self, row: Vec<Value>) -> Result<(), String> {
        let platform = self.target.platform;
        let current = self.current.as_mut().ok_or("a row without a table")?;
        if row.len() != current.definitions.len() {
            return Err(format!(
                "{}: a row with {} values for {} columns",
                current.name,
                row.len(),
                current.definitions.len()
            ));
        }
        if let Some(copied) = self.copied.last_mut() {
            copied.rows += 1;
        }
        let uid = current.uid.map(|index| row[index].as_int());
        if current.is_kept {
            let kept = self.kept.entry(current.name.clone()).or_default();
            if kept.len() < KEPT_ROWS {
                let columns = current.columns.iter().cloned();
                kept.push(columns.zip(row.iter().cloned()).collect());
            }
        }
        let mut values = Vec::with_capacity(row.len());
        for (value, column) in row.into_iter().zip(&current.definitions) {
            let (value, problem) = convert(value, column, platform);
            if let Some(problem) = problem {
                let key = (current.name.clone(), column.name.clone(), problem);
                let (count, ids) = self.different.entry(key).or_default();
                *count += 1;
                if let Some(uid) = uid.filter(|_| ids.len() < EXAMPLES) {
                    ids.push(uid);
                }
            }
            values.push(value);
        }
        if self.connection.is_none() {
            return Ok(());
        }
        let size: usize = values.iter().map(size_of).sum();
        if size > self.largest {
            return Err(format!(
                "A row of {} has {size} bytes, and the new server takes {} in one statement (max_allowed_packet). Raise it there and try again.",
                current.name, self.largest
            ));
        }
        if current.bytes + size > self.largest.min(CHUNK_BYTES) {
            self.write()?;
        }
        let current = self.current.as_mut().ok_or("a row without a table")?;
        current.bytes += size;
        current.chunk.push(values);
        if current.chunk.len() >= CHUNK {
            self.write()?;
        }
        Ok(())
    }

    fn end(&mut self) -> Result<(), String> {
        self.write()?;
        self.current = None;
        if let Some(connection) = self.connection
            && self.target.platform.is_mysql_like()
        {
            connection.commit().map_err(message)?;
        }
        Ok(())
    }
}

fn size_of(value: &Value) -> usize {
    match value {
        Value::Text(text) => text.len(),
        Value::Blob(bytes) => bytes.len(),
        _ => 16,
    }
}

/// The parameters for writing: MariaDB and MySQL take dates like 0000-00-00 and rows with the
/// id 0 as they are, and still refuse what does not fit.
pub fn for_writing(parameters: &ConnectionParameters) -> ConnectionParameters {
    let mut parameters = parameters.clone();
    if parameters.driver == Driver::Mysql {
        parameters.init_commands.extend([
            "SET SESSION sql_mode = 'STRICT_ALL_TABLES,NO_AUTO_VALUE_ON_ZERO'".into(),
            "SET SESSION time_zone = '+00:00'".into(),
            "SET SESSION foreign_key_checks = 0".into(),
        ]);
    }
    parameters
}

/// The database a `--check` compares with.
pub fn assumed_target(platform: Platform) -> Target {
    let version = match platform {
        Platform::MariaDb => "11.8.0",
        Platform::MySql => "8.4.0",
        Platform::PostgreSql => "18.0",
        Platform::Sqlite => return Target::sqlite(),
    };
    let options = [("charset", "utf8mb4"), ("collation", "utf8mb4_unicode_ci")];
    Target::new(platform, version, &options)
}
