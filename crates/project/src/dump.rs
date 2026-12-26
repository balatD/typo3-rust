//! The database of a server as a file, and back: tables as the server describes them and rows
//! as typed values, read and written through the connection, so that no program of the
//! database is needed. Rows pass one after another; nothing holds a table in memory.
//!
//! Bringing a dump back is complete or undone. PostgreSQL does it in one transaction. MariaDB
//! and MySQL, which commit every change of a table at once, get the dump in tables with other
//! names that one statement then swaps with the present ones.

use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::Path;

use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use serde_json::{Value as Json, json};
use typo3_database::{Connection, ConnectionParameters, Platform, Row, Value};

/// The file of a dump in a snapshot.
pub const DUMP: &str = "database.dump.gz";

const FORMAT: &str = "typo3-rust database dump";

/// Tables of a restoration that is under way, and the mark that it counts.
const NEW: &str = "typo3_restore_";
const OLD: &str = "typo3_old_";
const DONE: &str = "typo3_restore_done";
const MARK: &str = "typo3_restore_mark";

/// Rows in one `INSERT`.
const CHUNK: usize = 200;
/// And the bytes of one, where rows are large.
const CHUNK_BYTES: usize = 4 << 20;

fn database(error: typo3_database::Error) -> String {
    format!("database: {}", error.message)
}

fn platform_name(platform: Platform) -> &'static str {
    match platform {
        Platform::Sqlite => "sqlite",
        Platform::MariaDb => "mariadb",
        Platform::MySql => "mysql",
        Platform::PostgreSql => "postgresql",
    }
}

fn to_json(value: &Value) -> Json {
    match value {
        Value::Null => Json::Null,
        Value::Bool(value) => json!(value),
        Value::Int(value) => json!(value),
        Value::Float(value) => json!({"f": value}),
        Value::Text(value) => json!(value),
        Value::Blob(bytes) => {
            let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
            json!({"b": hex})
        }
    }
}

/// The bytes a value takes in a statement, about.
fn size_of(value: &Value) -> usize {
    match value {
        Value::Text(text) => text.len(),
        Value::Blob(bytes) => bytes.len(),
        _ => 16,
    }
}

fn from_json(value: &Json) -> Result<Value, String> {
    Ok(match value {
        Json::Null => Value::Null,
        Json::Bool(value) => Value::Bool(*value),
        Json::Number(number) => Value::Int(number.as_i64().ok_or("a number that is no integer")?),
        Json::String(text) => Value::Text(text.clone()),
        Json::Object(map) => match (map.get("f"), map.get("b").and_then(Json::as_str)) {
            (Some(float), _) => Value::Float(float.as_f64().ok_or("no number")?),
            (None, Some(hex)) if hex.len() % 2 == 0 && hex.is_ascii() => {
                let byte = |index: usize| u8::from_str_radix(&hex[index..index + 2], 16);
                let bytes: Result<Vec<u8>, _> = (0..hex.len()).step_by(2).map(byte).collect();
                Value::Blob(bytes.map_err(|_| "bytes that are no hexadecimal digits")?)
            }
            _ => return Err("an unknown value".into()),
        },
        Json::Array(_) => return Err("a list as a value".into()),
    })
}

/// Writes all tables of the database into the file, as they are at one moment, also while
/// others write. `without_rows` names tables whose rows nobody needs again. Returns the
/// number of rows.
pub fn dump(
    parameters: &ConnectionParameters,
    file: &Path,
    without_rows: &[&str],
) -> Result<u64, String> {
    let connection = Connection::connect_read_only(parameters).map_err(database)?;
    let io = |error: std::io::Error| format!("{}: {error}", file.display());
    let created = File::options()
        .write(true)
        .create_new(true)
        .open(file)
        .map_err(io)?;
    let mut output = GzEncoder::new(BufWriter::new(created), Compression::fast());
    let mut line = |value: Json| writeln!(output, "{value}").map_err(io);
    line(json!({
        "format": FORMAT,
        "version": 1,
        "platform": platform_name(connection.platform()),
        "server": connection.server_version(),
    }))?;
    let schema = typo3_schema::stored_schema(&connection).map_err(database)?;
    line(json!({"schema": schema}))?;
    let mut total = 0;
    for table in connection.table_names().map_err(database)? {
        let columns = connection.table_column_names(&table).map_err(database)?;
        line(json!({"table": table, "columns": columns}))?;
        let mut rows = 0;
        if !without_rows.contains(&table.as_str()) {
            let sql = format!("SELECT * FROM {}", connection.quote_identifier(&table));
            let mut failure = None;
            connection
                .fetch_each(&sql, &[], &mut |row: Row| {
                    let values: Vec<Json> = row.values().map(to_json).collect();
                    if failure.is_none() {
                        failure = line(Json::Array(values)).err();
                    }
                    rows += 1;
                })
                .map_err(database)?;
            if let Some(failure) = failure {
                return Err(failure);
            }
        }
        line(json!({"end": table, "rows": rows}))?;
        total += rows;
    }
    line(json!({"done": true, "rows": total}))?;
    let mut inner = output.finish().map_err(io)?;
    inner.flush().map_err(io)?;
    inner.get_ref().sync_all().map_err(io)?;
    Ok(total)
}

/// A dump that is being read: its lines, one after another.
struct Lines {
    lines: std::io::Lines<BufReader<GzDecoder<File>>>,
    file: String,
}

impl Lines {
    fn open(file: &Path) -> Result<Self, String> {
        let opened = File::open(file).map_err(|error| format!("{}: {error}", file.display()))?;
        Ok(Self {
            lines: BufReader::new(GzDecoder::new(opened)).lines(),
            file: file.display().to_string(),
        })
    }

    fn next(&mut self) -> Result<Json, String> {
        let broken = |reason: &str| format!("{} is no complete dump: {reason}", self.file);
        let line = self.lines.next().ok_or_else(|| broken("it ends early"))?;
        let line = line.map_err(|error| broken(&error.to_string()))?;
        serde_json::from_str(&line).map_err(|error| broken(&error.to_string()))
    }
}

/// Where a restoration is, for tests that stop it there.
pub type Step<'a> = &'a mut dyn FnMut(&str) -> Result<(), String>;

/// A restoration that waits for the word to count.
pub struct Pending {
    connection: Connection,
    /// MariaDB and MySQL: the names that are swapped at once.
    swap: Option<Vec<(String, String)>>,
}

/// Loads a dump so far that only one statement is missing for it to replace the database.
/// Until `Pending::commit()` nobody sees a difference; when it is dropped, or anything fails,
/// nothing has changed but tables named `typo3_restore_…`, which `clean()` removes.
pub fn prepare(
    parameters: &ConnectionParameters,
    file: &Path,
    step: Step<'_>,
) -> Result<Pending, String> {
    let connection = Connection::connect(parameters).map_err(database)?;
    let mut lines = Lines::open(file)?;
    let header = lines.next()?;
    if header["format"] != FORMAT || header["version"] != 1 {
        return Err(format!("{} is no dump this version reads.", file.display()));
    }
    let platform = platform_name(connection.platform());
    if header["platform"] != platform {
        return Err(format!(
            "The dump is one of {}, and the database is {platform}. A dump goes back to the system it came from.",
            header["platform"].as_str().unwrap_or("another system")
        ));
    }
    let schema = lines.next()?;
    let schema: Vec<&str> = schema["schema"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Json::as_str)
        .collect();
    if let Some(view) = schema.iter().find(|statement| statement.contains(" VIEW ")) {
        let name: String = view.chars().take(60).collect();
        return Err(format!("Unsupported: views in a dump ({name}…)"));
    }
    remove(&connection, &[NEW, OLD])?;
    let quote = |name: &str| connection.quote_identifier(name);
    let live = connection.table_names().map_err(database)?;
    // The name a table of the dump is loaded under.
    let mut loaded: Vec<(String, String)> = Vec::new();
    if connection.platform() == Platform::PostgreSql {
        connection.begin_transaction().map_err(database)?;
        for table in &live {
            step(&format!("drop {table}"))?;
            let sql = format!("DROP TABLE {} CASCADE", quote(table));
            connection.execute_batch(&sql).map_err(database)?;
        }
        for statement in &schema {
            step("create")?;
            connection.execute_batch(statement).map_err(database)?;
        }
    } else {
        for statement in &schema {
            let name = format!("{NEW}{}", loaded.len());
            step("create")?;
            let table = connection
                .create_table_like_statement(statement, &name)
                .map_err(database)?;
            loaded.push((table, name));
        }
    }
    loop {
        let start = lines.next()?;
        if start["done"] == true {
            break;
        }
        let table = start["table"]
            .as_str()
            .ok_or("a table is missing in the dump")?
            .to_string();
        let target = match connection.platform() {
            Platform::PostgreSql => table.clone(),
            _ => {
                let found = loaded.iter().find(|(name, _)| *name == table);
                found
                    .ok_or_else(|| format!("The dump has rows of {table} and no such table."))?
                    .1
                    .clone()
            }
        };
        let columns: Vec<String> = start["columns"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Json::as_str)
            .map(str::to_string)
            .collect();
        let columns: Vec<&str> = columns.iter().map(String::as_str).collect();
        let largest = connection.statement_limit().map_err(database)?;
        let mut chunk: Vec<Vec<Value>> = Vec::new();
        let mut bytes = 0;
        let mut count = 0;
        loop {
            let line = lines.next()?;
            let rows = line.as_array();
            if let Some(values) = rows {
                let row: Result<Vec<Value>, String> = values.iter().map(from_json).collect();
                let row =
                    row.map_err(|reason| format!("{}: {reason} in {table}", file.display()))?;
                let size: usize = row.iter().map(size_of).sum();
                if size > largest {
                    return Err(format!(
                        "A row of {table} has {size} bytes, and the server takes {largest} in one statement (max_allowed_packet). Raise it on the server and restore again."
                    ));
                }
                // One statement stays below what the server takes.
                if !chunk.is_empty() && bytes + size > largest.min(CHUNK_BYTES) {
                    step(&format!("rows {table}"))?;
                    connection
                        .bulk_insert_raw(&target, &chunk, &columns)
                        .map_err(database)?;
                    chunk.clear();
                    bytes = 0;
                }
                bytes += size;
                chunk.push(row);
                count += 1;
            }
            if chunk.len() == CHUNK || (rows.is_none() && !chunk.is_empty()) {
                bytes = 0;
                step(&format!("rows {table}"))?;
                connection
                    .bulk_insert_raw(&target, &chunk, &columns)
                    .map_err(database)?;
                chunk.clear();
            }
            if rows.is_none() {
                if line["end"] != table.as_str() || line["rows"] != count {
                    return Err(format!(
                        "{} is no complete dump: {table} ends early",
                        file.display()
                    ));
                }
                break;
            }
        }
    }
    // The counters of PostgreSQL are in the dump as they were; rows with higher ids move them.
    connection.advance_identities().map_err(database)?;
    step("before it counts")?;
    let swap = match connection.platform() {
        Platform::PostgreSql => {
            connection
                .execute_batch(&format!("CREATE TABLE {DONE} (id INT)"))
                .map_err(database)?;
            None
        }
        _ => {
            connection
                .execute_batch(&format!("CREATE TABLE {MARK} (id INT)"))
                .map_err(database)?;
            let mut renames = vec![(MARK.to_string(), DONE.to_string())];
            for (number, table) in live.iter().enumerate() {
                renames.push((table.clone(), format!("{OLD}{number}")));
            }
            for (table, name) in &loaded {
                renames.push((name.clone(), table.clone()));
            }
            Some(renames)
        }
    };
    Ok(Pending { connection, swap })
}

impl Pending {
    /// The moment the database becomes the one of the dump, at once and as a whole.
    pub fn commit(self, step: Step<'_>) -> Result<(), String> {
        step("it counts")?;
        match &self.swap {
            Some(swap) => self.connection.rename_tables(swap).map_err(database)?,
            None => self.connection.commit().map_err(database)?,
        }
        Ok(())
    }
}

fn remove(connection: &Connection, prefixes: &[&str]) -> Result<(), String> {
    for table in connection.table_names().map_err(database)? {
        if prefixes.iter().any(|prefix| table.starts_with(prefix)) {
            let sql = format!("DROP TABLE {}", connection.quote_identifier(&table));
            connection.execute_batch(&sql).map_err(database)?;
        }
    }
    Ok(())
}

/// Whether a restoration counted, which a stop right after it leaves unsaid.
pub fn has_counted(parameters: &ConnectionParameters) -> Result<bool, String> {
    let connection = Connection::connect(parameters).map_err(database)?;
    Ok(connection
        .table_names()
        .map_err(database)?
        .iter()
        .any(|table| table == DONE))
}

/// Removes what a restoration left: the tables it replaced, or the ones it did not get to
/// use, and its mark.
pub fn clean(parameters: &ConnectionParameters, step: Step<'_>) -> Result<(), String> {
    let connection = Connection::connect(parameters).map_err(database)?;
    step("clean")?;
    remove(&connection, &[OLD, NEW])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_survive() {
        for value in [
            Value::Null,
            Value::Bool(true),
            Value::Int(i64::MIN),
            Value::Float(0.1),
            Value::Float(1e300),
            Value::Text("ä \"\n\u{0} 🎉".into()),
            Value::Text("18446744073709551615".into()),
            Value::Blob(vec![0, 255, 16]),
            Value::Blob(Vec::new()),
        ] {
            let line = to_json(&value).to_string();
            assert_eq!(
                from_json(&serde_json::from_str(&line).unwrap()),
                Ok(value),
                "{line}"
            );
        }
        for broken in [
            "[1]",
            "1.5",
            "{\"b\": \"0\"}",
            "{\"b\": \"zz\"}",
            "{\"x\": 1}",
        ] {
            assert!(
                from_json(&serde_json::from_str(broken).unwrap()).is_err(),
                "{broken}"
            );
        }
    }
}
