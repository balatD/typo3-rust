//! Replays the DataHandler runs `oracle/DataHandlerOracleTest.php` recorded from the upstream
//! functional tests and compares the database and the results with the recorded ones.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use indexmap::IndexMap;
use serde_json::{Map, Value as Json};
use typo3_authentication::{BackendUser, GroupData};
use typo3_core::Tca;
use typo3_database::{Connection, Value as DbValue};
use typo3_datahandler::records::Db;
use typo3_datahandler::{
    Array, CorrelationId, DataHandler, Environment, Error, FileResolver, ItemsContext,
    ItemsProcessor, Key, LabelProvider, PageTsConfigProvider, Site, SiteLanguage, Value,
};

mod richtext;
#[path = "../../../database/tests/services/mod.rs"]
mod services;

use services::{Databases, Server, TestDatabase};
use typo3_database::Platform;

thread_local! {
    /// The server the replays of this thread run on; none for SQLite.
    static SERVER: std::cell::Cell<Option<&'static Server>> = const { std::cell::Cell::new(None) };
    /// Whether the group of this thread is the one the original runs with zero dates.
    static ZERO_DATES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The databases of a schema on the server of this thread.
    static DATABASES: RefCell<HashMap<String, Databases>> = RefCell::new(HashMap::new());
}

/// What is replayed on SQLite only: the group, the system (`""` for every server) and why.
const NOT_COMPARED_ON_SERVERS: [(&str, &str, &str); 1] = [(
    "DataHandler-DatetimeLegacy",
    "postgres",
    "the original does not run it there (group not-postgres)",
)];

/// The statements Doctrine creates the tables of a recorded SQLite schema with on a server:
/// `tests/fixtures/systems.json` names the file below `crates/schema/tests/fixtures/systems`.
/// `None` where the original was not recorded: MySQL, and the tables of SelectFlex-Modify.
fn recorded_schema(schema_hash: &str, server: &Server) -> Option<Vec<String>> {
    let index = std::fs::read_to_string(fixtures().join("systems.json")).ok()?;
    let index: Json = serde_json::from_str(&index).expect("systems.json is JSON");
    let file = index[schema_hash][server.name()].as_str()?;
    let path = repository()
        .join("crates/schema/tests/fixtures/systems")
        .join(server.name())
        .join(format!("{file}.json"));
    let schema =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let schema: Json = serde_json::from_str(&schema).expect("schema is JSON");
    let statements = schema["statements"].as_array()?.iter();
    Some(
        statements
            .map(|statement| statement.as_str().unwrap_or_default().to_string())
            .collect(),
    )
}

/// The mode of a session on MariaDB and MySQL as the functional tests of the original set it
/// (`initCommands` of `FunctionalTestCase`), which is stricter than that of the servers.
/// `DatetimeLegacyTest` leaves `NO_ZERO_DATE` out for its `0000-00-00` values.
fn session_mode(zero_dates: bool) -> String {
    let mut modes = vec![
        "STRICT_ALL_TABLES",
        "ERROR_FOR_DIVISION_BY_ZERO",
        "NO_AUTO_VALUE_ON_ZERO",
        "NO_ENGINE_SUBSTITUTION",
        "NO_ZERO_DATE",
        "NO_ZERO_IN_DATE",
        "ONLY_FULL_GROUP_BY",
    ];
    if zero_dates {
        modes.retain(|mode| *mode != "NO_ZERO_DATE");
    }
    format!("SET SESSION sql_mode = '{}'", modes.join(","))
}

/// All `ext_tables.sql` below `typo3/sysext`, those of the fixture extensions included.
fn table_definitions(directory: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(directory).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            table_definitions(&path, found);
        } else if path
            .file_name()
            .is_some_and(|name| name == "ext_tables.sql")
        {
            found.push(path);
        }
    }
}

/// The statements `typo3-schema` creates the tables of a recorded SQLite schema with on a
/// server, where the original was not recorded there. The extensions of a recording are not
/// part of it: a statement of an `ext_tables.sql` counts when the recorded table has all its
/// columns. What comes out has to have the recorded tables with the recorded columns.
fn generated_schema(schema_hash: &str, tca: &Json, server: &'static Server) -> Vec<String> {
    let recorded = shared(schema_hash);
    let recorded = recorded["columnTypes"].as_object().expect("column types");
    let mut files = Vec::new();
    table_definitions(&repository().join("typo3/sysext"), &mut files);
    files.sort();
    let mut statements = Vec::new();
    for file in files {
        let sql = std::fs::read_to_string(&file).expect("ext_tables.sql");
        for statement in typo3_schema::reader::create_table_statements(&sql) {
            let Ok(definition) = typo3_schema::parser::parse(&statement) else {
                continue;
            };
            let known = recorded.get(&definition.name).and_then(Json::as_object);
            let columns = definition.items.iter().filter_map(|item| match item {
                typo3_schema::parser::Item::Column(column) => Some(&column.name),
                _ => None,
            });
            if known.is_some_and(|known| columns.clone().all(|column| known.contains_key(column))) {
                statements.push(statement);
            }
        }
    }
    let target = {
        let database = server.create();
        typo3_schema::Target::of(&database.connect()).expect("target")
    };
    let tca = Tca::new(tca.as_object().cloned().unwrap_or_default());
    let mut tables = typo3_schema::expected_tables_for(&statements, &tca, &target)
        .unwrap_or_else(|error| panic!("{}: {error}", server.name()));
    tables.retain(|table| recorded.contains_key(&table.name));
    for (name, columns) in recorded {
        let columns: std::collections::BTreeSet<&str> = columns
            .as_object()
            .into_iter()
            .flatten()
            .map(|(column, _)| column.as_str())
            .collect();
        let table = tables.iter().find(|table| table.name == *name);
        let created: std::collections::BTreeSet<&str> = table
            .into_iter()
            .flat_map(|table| table.columns().map(|column| column.name.as_str()))
            .collect();
        // caches are no tables of the extensions; no run reads them
        assert!(
            created == columns || name.starts_with("cache_"),
            "{}: the table {name} of schema {schema_hash} cannot be created from the TCA and ext_tables.sql: recorded {columns:?}, created {created:?}",
            server.name()
        );
    }
    typo3_schema::create_statements(&tables, &target)
        .unwrap_or_else(|error| panic!("{}: {error}", server.name()))
}

/// A snapshot as it is compared on a server. The fixtures are those of SQLite; what a server
/// returns differently is named here and nowhere else:
/// - only SQLite keeps the order of creation and `sqlite_sequence`: rows are compared by
///   `uid`, the uid of every new record is part of its row;
/// - PostgreSQL returns float and decimal columns as text, MariaDB and MySQL decimal columns;
/// - MySQL keeps JSON columns in its own form: keys sorted, spaces after separators.
fn comparable_on_server(snapshot: &Snapshot, database: &Database) -> Snapshot {
    let platform = database.connection.platform();
    let mut comparable = Snapshot::new();
    for (table, rows) in snapshot {
        if table == "sqlite_sequence" {
            continue;
        }
        let types = database.column_types.get(table);
        let mut rows: Vec<Json> = rows.clone();
        for row in rows.iter_mut().filter_map(Json::as_object_mut) {
            for (column, value) in row.iter_mut() {
                let kind = types
                    .and_then(|types| types.get(column))
                    .map(String::as_str);
                let number_as_text = match platform {
                    Platform::PostgreSql => {
                        matches!(kind, Some("float" | "decimal" | "smallfloat"))
                    }
                    Platform::MariaDb | Platform::MySql => kind == Some("decimal"),
                    Platform::Sqlite => false,
                };
                let json = matches!(platform, Platform::MySql) && kind == Some("json");
                match value {
                    Json::Bool(boolean) => *value = Json::from(i64::from(*boolean)),
                    Json::String(text) if number_as_text => {
                        if let Ok(number) = text.parse::<f64>() {
                            *value = serde_json::json!(number);
                        }
                    }
                    Json::Number(number) if number_as_text => {
                        *value = serde_json::json!(number.as_f64().unwrap_or(0.0));
                    }
                    Json::String(text) if json => {
                        if let Ok(parsed) = serde_json::from_str::<Json>(text) {
                            *value = Json::String(sorted_json(&parsed).to_string());
                        }
                    }
                    _ => {}
                }
            }
        }
        rows.sort_by_cached_key(|row| (row["uid"].as_i64().unwrap_or(i64::MAX), row.to_string()));
        if !rows.is_empty() {
            comparable.insert(table.clone(), rows);
        }
    }
    comparable.sort_keys();
    comparable
}

/// A JSON value with the keys of its objects in one order.
fn sorted_json(value: &Json) -> Json {
    match value {
        Json::Object(object) => {
            let mut keys: Vec<&String> = object.keys().collect();
            keys.sort();
            let entries = keys
                .into_iter()
                .map(|key| (key.clone(), sorted_json(&object[key])));
            Json::Object(entries.collect())
        }
        Json::Array(items) => Json::Array(items.iter().map(sorted_json).collect()),
        other => other.clone(),
    }
}

const EXCLUDED_TABLES: [&str; 6] = [
    "be_sessions",
    "fe_sessions",
    "sys_registry",
    "sys_http_report",
    "sys_messenger_messages",
    "sys_lockedrecords",
];

/// Rows by table, in snapshot order.
type Snapshot = IndexMap<String, Vec<Json>>;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

thread_local! {
    static SHARED: RefCell<HashMap<String, Rc<Json>>> = RefCell::new(HashMap::new());
}

fn shared(hash: &str) -> Rc<Json> {
    SHARED.with(|cache| {
        cache
            .borrow_mut()
            .entry(hash.to_string())
            .or_insert_with(|| {
                let path = fixtures().join("shared").join(format!("{hash}.json"));
                let text = std::fs::read_to_string(&path)
                    .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
                Rc::new(serde_json::from_str(&text).expect("shared fixture is JSON"))
            })
            .clone()
    })
}

/// The `{"a": [[key, value], ...]}` encoding of PHP arrays as PHP value.
fn decode(json: &Json) -> Value {
    match json {
        Json::Object(map) if map.contains_key("a") => {
            let mut array = Array::new();
            for pair in map["a"].as_array().into_iter().flatten() {
                let key = match &pair[0] {
                    Json::Number(n) => Key::Int(n.as_i64().unwrap_or(0)),
                    Json::String(s) => Key::String(s.as_bytes().to_vec()),
                    other => Key::String(other.to_string().into_bytes()),
                };
                array.insert(key, decode(&pair[1]));
            }
            Value::Array(array)
        }
        Json::Object(map) => match (
            map.get("object").and_then(Json::as_str),
            map.get("properties"),
        ) {
            (Some(class), Some(properties)) if class.starts_with("DateTime") => {
                Value::Object(Rc::new(typo3_datahandler::datetime::DateTimeObject {
                    class: class.to_string(),
                    date: properties["date"].as_str().unwrap_or_default().to_string(),
                    timezone_type: properties["timezone_type"].as_i64().unwrap_or(3),
                    timezone: properties["timezone"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string(),
                }))
            }
            _ => Value::Null,
        },
        Json::Array(items) => Value::Array(items.iter().map(decode).collect()),
        Json::Null => Value::Null,
        Json::Bool(b) => Value::Bool(*b),
        Json::Number(n) => match n.as_i64() {
            Some(i) if !n.is_f64() => Value::Int(i),
            _ => Value::Float(n.as_f64().unwrap_or(0.0)),
        },
        Json::String(s) => Value::from(s.as_str()),
    }
}

fn decode_array(json: &Json) -> Array {
    match decode(json) {
        Value::Array(array) => array,
        _ => Array::new(),
    }
}

/// A PHP value in the `{"a": ...}` encoding.
fn encode(value: &Value) -> Json {
    match value {
        Value::Null | Value::Object(_) => Json::Null,
        Value::Bool(b) => Json::Bool(*b),
        Value::Int(i) => Json::from(*i),
        Value::Float(f) => serde_json::Number::from_f64(*f).map_or(Json::Null, Json::Number),
        Value::String(bytes) => Json::String(String::from_utf8_lossy(bytes).into_owned()),
        Value::Array(array) => {
            let pairs = array
                .iter()
                .map(|(key, value)| {
                    let key = match key {
                        Key::Int(i) => Json::from(*i),
                        Key::String(s) => Json::String(String::from_utf8_lossy(s).into_owned()),
                    };
                    Json::Array(vec![key, encode(value)])
                })
                .collect();
            let mut map = Map::new();
            map.insert("a".into(), Json::Array(pairs));
            Json::Object(map)
        }
    }
}

/// PHP `json_decode($json, true)` of a plain JSON value.
fn plain(json: &Json) -> Array {
    match typo3_datahandler::php::from_json(json) {
        Value::Array(array) => array,
        _ => Array::new(),
    }
}

struct RecordedTsConfig {
    configurations: Vec<Array>,
    pages: HashMap<i64, usize>,
}

impl PageTsConfigProvider for RecordedTsConfig {
    fn page_ts_config(&self, page_id: i64, db: &Db<'_>) -> Result<Array, Error> {
        let mut page_id = page_id;
        for _ in 0..100 {
            if let Some(index) = self.pages.get(&page_id) {
                return Ok(self.configurations[*index].clone());
            }
            if page_id <= 0 {
                break;
            }
            match db.record_raw("pages", page_id)? {
                Some(page) => {
                    page_id = typo3_datahandler::php::int_at(&page, "pid");
                }
                None => break,
            }
        }
        Ok(self
            .pages
            .get(&0)
            .map(|index| self.configurations[*index].clone())
            .unwrap_or_default())
    }
}

struct RecordedLabels(HashMap<String, String>);

impl LabelProvider for RecordedLabels {
    fn label(&self, reference: &str) -> String {
        match self.0.get(reference) {
            Some(label) => label.clone(),
            None if reference.starts_with("LLL:") => String::new(),
            None => reference.to_string(),
        }
    }
}

/// Resolves `EXT:` paths in the system extensions and the test extensions of the repository.
struct RepositoryFiles {
    extensions: HashMap<String, PathBuf>,
}

impl RepositoryFiles {
    fn new() -> Self {
        let mut extensions = HashMap::new();
        let sysext = repository().join("typo3/sysext");
        for entry in std::fs::read_dir(&sysext).into_iter().flatten().flatten() {
            extensions.insert(
                entry.file_name().to_string_lossy().into_owned(),
                entry.path(),
            );
        }
        let mut pending = vec![sysext];
        while let Some(directory) = pending.pop() {
            for entry in std::fs::read_dir(&directory)
                .into_iter()
                .flatten()
                .flatten()
            {
                let path = entry.path();
                if !path.is_dir() {
                    continue;
                }
                let name = entry.file_name().to_string_lossy().into_owned();
                if name == "Extensions" && path.components().any(|c| c.as_os_str() == "Tests") {
                    for extension in std::fs::read_dir(&path).into_iter().flatten().flatten() {
                        extensions
                            .entry(extension.file_name().to_string_lossy().into_owned())
                            .or_insert(extension.path());
                    }
                } else if !matches!(
                    name.as_str(),
                    "Resources" | "Classes" | "node_modules" | "Documentation"
                ) {
                    pending.push(path);
                }
            }
        }
        Self { extensions }
    }
}

impl FileResolver for RepositoryFiles {
    fn resolve(&self, path: &str) -> Option<PathBuf> {
        let rest = path.strip_prefix("EXT:")?;
        let (extension, file) = rest.split_once('/')?;
        let resolved = self.extensions.get(extension)?.join(file);
        resolved.exists().then_some(resolved)
    }
}

thread_local! {
    static FILES: Rc<RepositoryFiles> = Rc::new(RepositoryFiles::new());
}

/// The items processors of the test extension `test_datahandler`.
struct TestItemsProcessors;

impl ItemsProcessor for TestItemsProcessors {
    fn process_items(
        &self,
        items: &Array,
        context: &ItemsContext<'_>,
    ) -> Option<Result<Array, String>> {
        let function = typo3_datahandler::php::string_at(context.config, "itemsProcFunc");
        let added = match function.as_str() {
            "TYPO3Tests\\TestDatahandler\\Tca\\CheckboxElementItems->getItems" => "",
            "TYPO3Tests\\TestDatahandler\\Tca\\RadioElementItems->getItems"
            | "TYPO3Tests\\TestDatahandler\\Tca\\SelectElementItems->getItems" => "processed value",
            "TYPO3Tests\\TestDatahandler\\Tca\\FailingElementItems->getItems" => {
                return Some(Err(
                    "This processor only runs in the form it was written for".into(),
                ));
            }
            _ => return None,
        };
        let mut items = items.clone();
        let mut item = Array::new();
        item.insert("label", Value::from("processed label"));
        item.insert("value", Value::from(added));
        items.push(Value::Array(item));
        Some(Ok(items))
    }
}

/// The outcome of a recorded upstream test.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Passed,
    /// The first difference.
    Failed(String),
    /// The upstream test did not call the DataHandler (or not through its hooks).
    NoRuns,
}

/// The result of one recorded test.
#[derive(Debug, Clone)]
pub struct TestResult {
    pub name: String,
    pub runs: usize,
    pub workspace: bool,
    pub outcome: Outcome,
}

/// Replays all tests of a fixture file (`<Group>.json` without extension).
pub fn replay_group(group: &str) -> Vec<TestResult> {
    let fixture = load_fixture(group);
    let exec_time = fixture["execTime"].as_i64().unwrap_or(0);
    let mut results = Vec::new();
    let only = std::env::var("DATAHANDLER_ORACLE_TEST").ok();
    for test in fixture["tests"].as_array().into_iter().flatten() {
        let name = test["name"].as_str().unwrap_or_default().to_string();
        if only.as_ref().is_some_and(|only| *only != name) {
            continue;
        }
        let runs = test["runs"].as_array().cloned().unwrap_or_default();
        let workspace = runs
            .iter()
            .any(|run| run["user"]["workspace"].as_i64().unwrap_or(0) != 0);
        let outcome = if runs.is_empty() {
            Outcome::NoRuns
        } else {
            let replay = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                replay_test(&runs, exec_time)
            }));
            match replay {
                Ok(Ok(())) => Outcome::Passed,
                Ok(Err(difference)) => Outcome::Failed(difference),
                Err(panic) => {
                    let message = panic
                        .downcast_ref::<String>()
                        .cloned()
                        .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                        .unwrap_or_default();
                    Outcome::Failed(format!("panic: {message}"))
                }
            }
        };
        results.push(TestResult {
            name,
            runs: runs.len(),
            workspace,
            outcome,
        });
    }
    results
}

struct Database {
    connection: Connection,
    schema_hash: String,
    /// The tables in creation order.
    tables: Vec<String>,
    /// Doctrine column type names by table and column.
    column_types: HashMap<String, HashMap<String, String>>,
    /// On a server: the database, which goes back to those of its schema after the connection.
    _own: Option<TestDatabase>,
}

impl Database {
    fn create(schema_hash: &str, tca: &Json) -> Database {
        let schema = shared(schema_hash);
        let mut tables = Vec::new();
        let (connection, own) = match SERVER.get() {
            Some(server) => {
                let databases = DATABASES.with(|databases| {
                    let mut databases = databases.borrow_mut();
                    let known = databases.entry(schema_hash.to_string());
                    let created = known.or_insert_with(|| {
                        let statements = recorded_schema(schema_hash, server)
                            .unwrap_or_else(|| generated_schema(schema_hash, tca, server));
                        server.databases(statements)
                    });
                    created.clone()
                });
                let (connection, own) = databases.open();
                if connection.platform().is_mysql_like() {
                    connection
                        .execute_batch(&session_mode(ZERO_DATES.get()))
                        .expect("sql_mode");
                }
                (connection, Some(own))
            }
            None => {
                let connection = Connection::open_in_memory().expect("in-memory database");
                for statement in schema["schema"].as_array().into_iter().flatten() {
                    let sql = statement.as_str().unwrap_or_default();
                    connection
                        .execute_batch(sql)
                        .unwrap_or_else(|e| panic!("{sql}: {e}"));
                }
                (connection, None)
            }
        };
        let table_list = match connection.platform() {
            Platform::Sqlite => {
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY rowid"
            }
            Platform::PostgreSql => {
                "SELECT table_name AS name FROM information_schema.tables WHERE table_schema = current_schema() ORDER BY table_name"
            }
            Platform::MariaDb | Platform::MySql => {
                "SELECT TABLE_NAME AS name FROM information_schema.TABLES WHERE TABLE_SCHEMA = DATABASE() ORDER BY TABLE_NAME"
            }
        };
        let rows = connection.fetch_all(table_list, &[]).expect("table list");
        for row in rows {
            let name = row["name"].as_string();
            if !name.starts_with("cache_") && !EXCLUDED_TABLES.contains(&name.as_str()) {
                tables.push(name);
            }
        }
        let mut column_types = HashMap::new();
        if let Some(types) = schema["columnTypes"].as_object() {
            for (table, columns) in types {
                let columns = columns
                    .as_object()
                    .map(|columns| {
                        columns
                            .iter()
                            .map(|(column, kind)| {
                                (
                                    column.clone(),
                                    kind.as_str().unwrap_or_default().to_string(),
                                )
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                column_types.insert(table.clone(), columns);
            }
        }
        Database {
            connection,
            schema_hash: schema_hash.to_string(),
            tables,
            column_types,
            _own: own,
        }
    }

    fn load_table(&self, table: &str, rows: &[Json]) {
        let quoted = self.connection.quote_identifier(table);
        // on a server the counter of the table starts again, too
        let empty = match self.connection.platform() {
            Platform::Sqlite => format!("DELETE FROM {quoted}"),
            Platform::PostgreSql => format!("TRUNCATE TABLE {quoted} RESTART IDENTITY"),
            Platform::MariaDb | Platform::MySql => format!("TRUNCATE TABLE {quoted}"),
        };
        self.connection
            .execute_batch(&empty)
            .unwrap_or_else(|e| panic!("{table}: {e}"));
        let types = self.column_types.get(table);
        for row in rows {
            let Some(row) = row.as_object() else {
                continue;
            };
            let mut values = typo3_database::Row::new();
            for (column, value) in row {
                let is_blob = types
                    .and_then(|types| types.get(column))
                    .is_some_and(|kind| kind == "blob");
                let value = match value {
                    Json::Null => DbValue::Null,
                    Json::Bool(b) => DbValue::Int(i64::from(*b)),
                    Json::Number(n) => match n.as_i64() {
                        Some(i) if !n.is_f64() => DbValue::Int(i),
                        _ => DbValue::Float(n.as_f64().unwrap_or(0.0)),
                    },
                    Json::String(s) if is_blob => DbValue::Blob(s.as_bytes().to_vec()),
                    Json::String(s) => DbValue::Text(s.clone()),
                    other => DbValue::Text(other.to_string()),
                };
                values.insert(column.clone(), value);
            }
            self.connection
                .insert(table, &values)
                .unwrap_or_else(|e| panic!("{table}: {e}"));
        }
    }

    /// The counters of the tables as SQLite recorded them. On a server they decide the uid of
    /// the next record in the same way, so a new record has the recorded uid there, too.
    fn load_sequence(&self, rows: &[Json]) {
        let platform = self.connection.platform();
        if !matches!(platform, Platform::Sqlite) {
            for row in rows {
                let table = row["name"].as_str().unwrap_or_default();
                let counter = row["seq"].as_i64().unwrap_or(0);
                if counter < 1 || !self.tables.iter().any(|known| known == table) {
                    continue;
                }
                let quoted = self.connection.quote_identifier(table);
                let statement = match platform {
                    Platform::PostgreSql => format!(
                        "SELECT setval(pg_get_serial_sequence('{quoted}', 'uid'), {counter})"
                    ),
                    _ => format!("ALTER TABLE {quoted} AUTO_INCREMENT = {}", counter + 1),
                };
                self.connection
                    .execute_batch(&statement)
                    .unwrap_or_else(|e| panic!("{statement}: {e}"));
            }
            return;
        }
        let _ = self.connection.execute_batch("DELETE FROM sqlite_sequence");
        for row in rows {
            let mut values = typo3_database::Row::new();
            values.insert(
                "name".into(),
                DbValue::Text(row["name"].as_str().unwrap_or_default().to_string()),
            );
            values.insert("seq".into(), DbValue::Int(row["seq"].as_i64().unwrap_or(0)));
            self.connection
                .insert("sqlite_sequence", &values)
                .unwrap_or_else(|e| panic!("sqlite_sequence: {e}"));
        }
    }

    /// Makes the database hold the snapshot, reloading the tables that differ.
    fn restore(&self, expected: &Snapshot, actual: &Snapshot) {
        let mut changed = false;
        for table in &self.tables {
            let want = expected.get(table).map(Vec::as_slice).unwrap_or_default();
            let have = actual.get(table).map(Vec::as_slice).unwrap_or_default();
            if want != have {
                self.load_table(table, want);
                if want.first().is_some_and(|row| row["uid"].is_number()) {
                    services::advance_sequences(&self.connection, std::iter::once(table.as_str()));
                }
                changed = true;
            }
        }
        let want = expected
            .get("sqlite_sequence")
            .map(Vec::as_slice)
            .unwrap_or_default();
        let have = actual
            .get("sqlite_sequence")
            .map(Vec::as_slice)
            .unwrap_or_default();
        if changed || want != have {
            self.load_sequence(want);
        }
    }

    /// The snapshot of the oracle: the rows of all non-empty tables in rowid order and the
    /// AUTOINCREMENT counters, normalized.
    fn snapshot(&self, known: &std::collections::HashSet<String>) -> Snapshot {
        let mut snapshot = Snapshot::new();
        for table in &self.tables {
            let order = match self.connection.platform() {
                Platform::Sqlite => " ORDER BY rowid",
                _ => "",
            };
            let sql = format!(
                "SELECT * FROM {}{order}",
                self.connection.quote_identifier(table)
            );
            let rows = self
                .connection
                .fetch_all(&sql, &[])
                .unwrap_or_else(|e| panic!("{table}: {e}"));
            if !rows.is_empty() {
                snapshot.insert(table.clone(), rows.iter().map(row_json).collect());
            }
        }
        let sequence = match self.connection.platform() {
            Platform::Sqlite => self
                .connection
                .fetch_all("SELECT name, seq FROM sqlite_sequence ORDER BY name", &[])
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        let sequence: Vec<Json> = sequence
            .iter()
            .filter(|row| !row["name"].as_string().starts_with("cache_"))
            .map(row_json)
            .collect();
        if !sequence.is_empty() {
            snapshot.insert("sqlite_sequence".into(), sequence);
        }
        normalize(&mut snapshot, known);
        snapshot
    }
}

fn row_json(row: &typo3_database::Row) -> Json {
    let mut map = Map::new();
    for (column, value) in row {
        let value = match value {
            DbValue::Null => Json::Null,
            DbValue::Int(i) => Json::from(*i),
            DbValue::Float(f) => serde_json::Number::from_f64(*f).map_or(Json::Null, Json::Number),
            DbValue::Text(s) => Json::String(s.clone()),
            DbValue::Bool(b) => Json::Bool(*b),
            DbValue::Blob(b) => Json::String(String::from_utf8_lossy(b).into_owned()),
        };
        map.insert(column.clone(), value);
    }
    Json::Object(map)
}

/// The length of a uuid or password hash token at the start of `text`, like the token pattern
/// of the oracle.
fn token_length(text: &[u8]) -> Option<usize> {
    let is_hex = |b: &u8| b.is_ascii_digit() || (b'a'..=b'f').contains(b);
    if text.len() >= 36
        && text[..36]
            .iter()
            .enumerate()
            .all(|(index, byte)| match index {
                8 | 13 | 18 | 23 => *byte == b'-',
                _ => is_hex(byte),
            })
    {
        return Some(36);
    }
    if text.first() != Some(&b'$') {
        return None;
    }
    let digits = |text: &[u8], at: usize| {
        text[at.min(text.len())..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count()
    };
    let class = |text: &[u8], at: usize, extra: &[u8]| {
        text[at.min(text.len())..]
            .iter()
            .take_while(|b| b.is_ascii_alphanumeric() || extra.contains(b))
            .count()
    };
    let expect =
        |text: &[u8], at: usize, literal: &[u8]| text[at.min(text.len())..].starts_with(literal);
    if let Some(rest) = text.strip_prefix(b"$hash$") {
        let count = digits(rest, 0);
        return (count > 0).then_some(6 + count);
    }
    if let Some(rest) = text.strip_prefix(b"$2y$") {
        let count = digits(rest, 0);
        if count < 2 || !expect(rest, 2, b"$") {
            return None;
        }
        let tail = class(rest, 3, b"./\\");
        return (tail > 0).then_some(4 + 3 + tail);
    }
    let mut at = if text.starts_with(b"$argon2id$") {
        10
    } else if text.starts_with(b"$argon2i$") {
        9
    } else {
        return None;
    };
    for literal in [&b"v="[..], b"$m=", b",t=", b",p="] {
        if !expect(text, at, literal) {
            return None;
        }
        at += literal.len();
        let count = digits(text, at);
        if count == 0 {
            return None;
        }
        at += count;
    }
    for _ in 0..2 {
        if !expect(text, at, b"$") {
            return None;
        }
        at += 1;
        let count = class(text, at, b"+/\\");
        if count == 0 {
            return None;
        }
        at += count;
    }
    Some(at)
}

/// The uuid and password hash tokens of a text.
fn tokens(text: &str) -> Vec<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        match token_length(&bytes[index..]) {
            Some(length) => {
                found.push((index, length));
                index += length;
            }
            None => index += 1,
        }
    }
    found
}

/// The tokens of the strings of a snapshot.
fn known_tokens(snapshot: &Snapshot) -> std::collections::HashSet<String> {
    let mut known = std::collections::HashSet::new();
    for rows in snapshot.values() {
        for row in rows {
            for value in row.as_object().into_iter().flat_map(|row| row.values()) {
                if let Json::String(text) = value {
                    for (start, length) in tokens(text) {
                        known.insert(text[start..start + length].replace("\\/", "/"));
                    }
                }
            }
        }
    }
    known
}

/// The placeholders of the oracle for the correlation id scopes of `sys_history` and the uuids
/// and password hashes the run generated.
fn normalize(snapshot: &mut Snapshot, known: &std::collections::HashSet<String>) {
    let mut scopes: HashMap<String, String> = HashMap::new();
    if let Some(rows) = snapshot.get_mut("sys_history") {
        for row in rows.iter_mut() {
            let Some(correlation) = row
                .get("correlation_id")
                .and_then(Json::as_str)
                .map(str::to_string)
            else {
                continue;
            };
            let bytes = correlation.as_bytes();
            if bytes.len() > 5 && bytes[..4].iter().all(u8::is_ascii_hexdigit) && bytes[4] == b'$' {
                let rest = &correlation[5..];
                let scope_length = rest
                    .bytes()
                    .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-')
                    .count();
                if scope_length > 0 && rest.as_bytes().get(scope_length) == Some(&b':') {
                    let scope = &rest[..scope_length];
                    let count = scopes.len();
                    let placeholder = scopes
                        .entry(scope.to_string())
                        .or_insert_with(|| format!("scope{}", count + 1))
                        .clone();
                    let normalized = format!(
                        "{}{}{}",
                        &correlation[..5],
                        placeholder,
                        &rest[scope_length..]
                    );
                    row["correlation_id"] = Json::String(normalized);
                }
            }
        }
    }
    let mut placeholders: HashMap<String, String> = HashMap::new();
    let (mut uuids, mut hashes) = (0, 0);
    for rows in snapshot.values_mut() {
        for row in rows.iter_mut() {
            let Some(row) = row.as_object_mut() else {
                continue;
            };
            for value in row.values_mut() {
                let Json::String(text) = value else {
                    continue;
                };
                let found = tokens(text);
                if found.is_empty() {
                    continue;
                }
                let mut normalized = String::with_capacity(text.len());
                let mut position = 0;
                for (start, length) in found {
                    normalized.push_str(&text[position..start]);
                    let token = &text[start..start + length];
                    // The same value escaped in JSON (`\/`) gets the same placeholder
                    let canonical = token.replace("\\/", "/");
                    if known.contains(&canonical) {
                        normalized.push_str(token);
                    } else {
                        let placeholder = placeholders.entry(canonical).or_insert_with(|| {
                            if token.starts_with('$') {
                                hashes += 1;
                                format!("$hash${hashes}")
                            } else {
                                uuids += 1;
                                format!("00000000-0000-4000-8000-{uuids:012}")
                            }
                        });
                        normalized.push_str(placeholder);
                    }
                    position = start + length;
                }
                normalized.push_str(&text[position..]);
                *text = normalized;
            }
        }
    }
}

fn apply_diff(snapshot: &Snapshot, diff: &Json) -> Snapshot {
    let mut result = snapshot.clone();
    for (table, rows) in diff.as_object().into_iter().flatten() {
        let rows = rows.as_array().cloned().unwrap_or_default();
        if rows.is_empty() {
            result.shift_remove(table);
        } else {
            result.insert(table.clone(), rows);
        }
    }
    result
}

fn snapshot_of(json: &Json) -> Snapshot {
    if let Some(hash) = json.get("shared").and_then(Json::as_str) {
        return snapshot_of(&shared(hash)["snapshot"]);
    }
    json.as_object()
        .into_iter()
        .flatten()
        .map(|(table, rows)| (table.clone(), rows.as_array().cloned().unwrap_or_default()))
        .collect()
}

fn describe_difference(expected: &Snapshot, actual: &Snapshot) -> Option<String> {
    let mut tables: Vec<&String> = expected.keys().collect();
    for table in actual.keys() {
        if !tables.contains(&table) {
            tables.push(table);
        }
    }
    let mut report = String::new();
    for table in tables {
        let want = expected.get(table).map(Vec::as_slice).unwrap_or_default();
        let have = actual.get(table).map(Vec::as_slice).unwrap_or_default();
        if want == have {
            continue;
        }
        let _ = write!(
            report,
            "table {table}: {} rows expected, {} rows found",
            want.len(),
            have.len()
        );
        for index in 0..want.len().max(have.len()) {
            match (want.get(index), have.get(index)) {
                (Some(w), Some(h)) if w == h => {}
                (Some(w), Some(h)) => {
                    let mut fields = Vec::new();
                    for (column, value) in w.as_object().into_iter().flatten() {
                        if h.get(column) != Some(value) {
                            let (want, have) = (
                                value.to_string(),
                                h.get(column).map_or("<missing>".into(), Json::to_string),
                            );
                            fields.push(format!(
                                "{column}: expected {} found {}",
                                excerpt(&want, &have),
                                excerpt(&have, &want)
                            ));
                        }
                    }
                    let _ = write!(
                        report,
                        "; row {index} (uid {}): {}",
                        w.get("uid").unwrap_or(&Json::Null),
                        fields.join(", ")
                    );
                    break;
                }
                (Some(w), None) => {
                    let _ = write!(report, "; missing row {}", truncate(&w.to_string()));
                    break;
                }
                (None, Some(h)) => {
                    let _ = write!(report, "; unexpected row {}", truncate(&h.to_string()));
                    break;
                }
                (None, None) => {}
            }
        }
        report.push('\n');
    }
    (!report.is_empty()).then_some(report)
}

/// The part of `text` around its first difference from `other`.
fn excerpt(text: &str, other: &str) -> String {
    let common = text
        .char_indices()
        .zip(other.chars())
        .find(|((_, a), b)| a != b)
        .map_or(text.len().min(other.len()), |((index, _), _)| index);
    let mut start = common.saturating_sub(60);
    while !text.is_char_boundary(start) {
        start -= 1;
    }
    let prefix = if start > 0 { "…" } else { "" };
    format!("{prefix}{}", truncate(&text[start..]))
}

fn truncate(text: &str) -> String {
    if text.len() > 200 {
        let mut end = 200;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        format!("{}…", &text[..end])
    } else {
        text.to_string()
    }
}

fn user_of(json: &Json) -> BackendUser {
    let mut group_data = GroupData::default();
    for (key, value) in decode_array(&json["groupData"]).iter() {
        let key = typo3_datahandler::php::key_string(key);
        if key == "workspace_perms" {
            group_data.workspace_perms = typo3_datahandler::php::int(value);
        } else {
            group_data.set(&key, typo3_datahandler::php::string(value));
        }
    }
    BackendUser::from_state(
        decode_array(&json["user"]),
        group_data,
        json["userGroupsUID"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Json::as_i64)
            .collect(),
        json["workspace"].as_i64().unwrap_or(0),
        json["firstMainGroup"].as_i64().unwrap_or(0),
        decode_array(&json["uc"]),
        decode_array(&json["tsConfig"]),
    )
}

fn sites_of(json: &Json) -> Vec<Site> {
    json.as_array()
        .into_iter()
        .flatten()
        .map(|site| Site {
            identifier: site["identifier"].as_str().unwrap_or_default().to_string(),
            root_page_id: site["rootPageId"].as_i64().unwrap_or(0),
            languages: site["languages"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|language| SiteLanguage {
                    language_id: language["languageId"].as_i64().unwrap_or(0),
                    title: language["title"].as_str().unwrap_or_default().to_string(),
                    enabled: language["enabled"].as_bool().unwrap_or(true),
                })
                .collect(),
        })
        .collect()
}

fn ts_config_of(json: &Json) -> RecordedTsConfig {
    RecordedTsConfig {
        configurations: json["configurations"]
            .as_array()
            .into_iter()
            .flatten()
            .map(decode_array)
            .collect(),
        pages: json["pages"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|pair| {
                (
                    pair[0].as_i64().unwrap_or(0),
                    pair[1].as_u64().unwrap_or(0) as usize,
                )
            })
            .collect(),
    }
}

fn replay_test(runs: &[Json], exec_time: i64) -> Result<(), String> {
    let mut database: Option<Database> = None;
    let mut expected = Snapshot::new();
    let known = runs
        .first()
        .map(|run| known_tokens(&snapshot_of(&run["before"])))
        .unwrap_or_default();
    let mut previous_correlation: Option<(String, CorrelationId)> = None;
    for (index, run) in runs.iter().enumerate() {
        let environment = &run["environment"];
        let schema_hash = environment["schema"].as_str().unwrap_or_default();
        let tca_hash = environment["tca"].as_str().unwrap_or_default();
        let tca_json = shared(tca_hash);
        let tca_tables = &tca_json["tca"];
        let start = if run["beforeIsDiff"].as_bool().unwrap_or(false) {
            apply_diff(&expected, &run["before"])
        } else {
            snapshot_of(&run["before"])
        };
        if database
            .as_ref()
            .is_none_or(|db| db.schema_hash != schema_hash)
        {
            let created = Database::create(schema_hash, tca_tables);
            created.restore(&start, &Snapshot::new());
            database = Some(created);
        } else if let Some(db) = &database {
            let actual = db.snapshot(&known);
            db.restore(&start, &actual);
        }
        let db = database.as_ref().expect("database exists");
        let tca = Tca::new(tca_tables.as_object().cloned().unwrap_or_default());
        let labels = RecordedLabels(
            environment["labels"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(key, value)| (key.clone(), value.as_str().unwrap_or_default().to_string()))
                .collect(),
        );
        let ts_config = ts_config_of(&run["pageTsConfig"]);
        let files = FILES.with(Rc::clone);
        let richtext = richtext::processor(environment, &run["pageTsConfig"]);
        let env = Environment {
            connection: &db.connection,
            tca: &tca,
            exec_time,
            workspaces_loaded: environment["workspacesLoaded"].as_bool().unwrap_or(false),
            page_ts_config: &ts_config,
            labels: &labels,
            files: files.as_ref(),
            items_processor: &TestItemsProcessors,
            content_restrictions: &typo3_datahandler::NoContentRestrictions,
            richtext: &richtext,
            password_hashing: plain(&environment["passwordHashing"]),
            password_policies: default_password_policy(),
            system_maintainers: environment["systemMaintainers"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Json::as_i64)
                .collect(),
            sites: sites_of(&run["sites"]).into(),
            default_permissions: plain(&environment["defaultPermissions"]),
            timezone: environment["timezone"]
                .as_str()
                .unwrap_or("UTC")
                .to_string(),
            page_caches: None,
            security: None,
            hooks: None,
            hook_host: None,
            events: Default::default(),
        };
        let user = user_of(&run["user"]);
        let mut handler = DataHandler::new(&env, &user);
        let flags = &run["flags"];
        let mut outcome =
            handler.start(decode_array(&run["datamap"]), decode_array(&run["cmdmap"]));
        let recorded_scope = run["correlationId"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        if let Some((previous_recorded, previous_scope)) = &previous_correlation
            && !recorded_scope.is_empty()
            && *previous_recorded == recorded_scope
        {
            handler.state.correlation_id = previous_scope.clone();
        }
        handler.state.enable_logging = flags["enableLogging"].as_bool().unwrap_or(true);
        handler.state.reverse_order = flags["reverseOrder"].as_bool().unwrap_or(false);
        handler.state.is_importing = flags["isImporting"].as_bool().unwrap_or(false);
        handler.state.dont_process_transformations = flags["dontProcessTransformations"]
            .as_bool()
            .unwrap_or(false);
        handler.state.bypass_access_check_for_records = flags["bypassAccessCheckForRecords"]
            .as_bool()
            .unwrap_or(false);
        handler.state.suggested_insert_uids = decode_array(&flags["suggestedInsertUids"]);
        handler.state.default_values = decode_array(&flags["defaultValues"]);
        handler.set_control(decode_array(&flags["control"]));
        let initial = &run["initial"];
        if initial.is_object() {
            handler.state.subst_new_with_ids = decode_array(&initial["substNEWwithIDs"]);
            handler.state.subst_new_with_ids_table =
                decode_array(&initial["substNEWwithIDs_table"]);
            handler.state.copy_mapping_array = decode_array(&initial["copyMappingArray"]);
            handler.state.copy_mapping_array_merged =
                decode_array(&initial["copyMappingArray_merged"]);
            handler.state.new_related_ids = decode_array(&initial["newRelatedIDs"]);
            handler.state.auto_version_id_map = decode_array(&initial["autoVersionIdMap"]);
            handler.state.error_log = initial["errorLog"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|entry| entry.as_str().unwrap_or_default().to_string())
                .collect();
        }
        if outcome.is_ok() {
            for phase in run["phases"].as_array().into_iter().flatten() {
                outcome = match (phase.as_str(), phase["call"].as_str()) {
                    (Some("datamap"), _) => handler.process_datamap(),
                    (Some(_), _) => handler.process_cmdmap(),
                    (None, Some("deleteAction")) => {
                        let arguments = &phase["args"];
                        handler.delete_action(
                            arguments[0].as_str().unwrap_or_default(),
                            arguments[1].as_i64().unwrap_or(0),
                            arguments[2].as_bool().unwrap_or(false),
                            arguments[3].as_bool().unwrap_or(false),
                        )
                    }
                    (None, call) => panic!("unknown phase {call:?}"),
                };
                if outcome.is_err() {
                    break;
                }
            }
        }
        let label = format!("run {index}");
        match (&outcome, run.get("exception")) {
            (Err(Error::Unsupported(what)), _) => {
                return Err(format!("{label}: unsupported: {what}"));
            }
            (Err(Error::Database(message)), _) => {
                return Err(format!("{label}: database error: {message}"));
            }
            (
                Err(Error::Exception {
                    class,
                    code,
                    message,
                }),
                None,
            ) => {
                return Err(format!(
                    "{label}: unexpected exception {class} ({code}): {message}"
                ));
            }
            (Err(Error::Exception { class, code, .. }), Some(recorded)) => {
                if recorded["code"].as_i64() != Some(*code)
                    || recorded["class"].as_str() != Some(class.as_str())
                {
                    return Err(format!(
                        "{label}: exception {class} ({code}) instead of {}",
                        recorded
                    ));
                }
            }
            (Ok(()), Some(recorded)) => {
                return Err(format!("{label}: no exception, expected {recorded}"));
            }
            (Ok(()), None) => {}
        }
        let actual = db.snapshot(&known);
        expected = apply_diff(&start, &run["after"]);

        previous_correlation = Some((
            run["correlationId"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
            handler.state.correlation_id.clone(),
        ));
        let known_ids = new_ids_of_run(run);
        let state = &handler.state;
        let expected_ids = generated_ids(&run["result"]["substNEWwithIDs"], &known_ids);
        let actual_ids = generated_ids(
            &encode(&Value::Array(state.subst_new_with_ids.clone())),
            &known_ids,
        );
        let generated = |snapshot: &Snapshot, ids: &HashMap<String, String>| -> Snapshot {
            let mut snapshot = snapshot.clone();
            let mut map = ids.clone();
            for rows in snapshot.values_mut() {
                for row in rows.iter_mut() {
                    normalize_new_ids(row, &known_ids, &mut map);
                }
            }
            snapshot
        };
        let (mut expected_rows, mut actual_rows) = (
            generated(&expected, &expected_ids),
            generated(&actual, &actual_ids),
        );
        if SERVER.get().is_some() {
            expected_rows = comparable_on_server(&expected_rows, db);
            actual_rows = comparable_on_server(&actual_rows, db);
        }
        if let Some(difference) = describe_difference(&expected_rows, &actual_rows) {
            return Err(format!("{label}: database differs\n{difference}"));
        }
        let mut result = run["result"].clone();
        normalize_new_ids(&mut result, &known_ids, &mut expected_ids.clone());
        let mut actual_result = serde_json::json!({
            "substNEWwithIDs": encode(&Value::Array(state.subst_new_with_ids.clone())),
            "substNEWwithIDs_table": encode(&Value::Array(state.subst_new_with_ids_table.clone())),
            "copyMappingArray": encode(&Value::Array(state.copy_mapping_array.clone())),
            "copyMappingArray_merged": encode(&Value::Array(state.copy_mapping_array_merged.clone())),
            "newRelatedIDs": encode(&Value::Array(state.new_related_ids.clone())),
            "autoVersionIdMap": encode(&Value::Array(state.auto_version_id_map.clone())),
            "errorLog": state.error_log,
        });
        normalize_new_ids(&mut actual_result, &known_ids, &mut actual_ids.clone());
        let compare: [(&str, Json); 6] = [
            ("substNEWwithIDs", actual_result["substNEWwithIDs"].clone()),
            (
                "substNEWwithIDs_table",
                actual_result["substNEWwithIDs_table"].clone(),
            ),
            (
                "copyMappingArray",
                actual_result["copyMappingArray"].clone(),
            ),
            (
                "copyMappingArray_merged",
                actual_result["copyMappingArray_merged"].clone(),
            ),
            ("newRelatedIDs", actual_result["newRelatedIDs"].clone()),
            (
                "autoVersionIdMap",
                actual_result["autoVersionIdMap"].clone(),
            ),
        ];
        for (key, value) in compare {
            if result[key] != value {
                return Err(format!(
                    "{label}: {key} is {value}, expected {}",
                    result[key]
                ));
            }
        }
        if result["errorLog"] != actual_result["errorLog"] {
            return Err(format!(
                "{label}: errorLog is {}, expected {}",
                actual_result["errorLog"], result["errorLog"]
            ));
        }
        if result["pagetreeNeedsRefresh"].as_bool() != Some(state.pagetree_needs_refresh) {
            return Err(format!(
                "{label}: pagetreeNeedsRefresh is {}",
                state.pagetree_needs_refresh
            ));
        }
    }
    Ok(())
}

/// The `NEW...` ids a test chose: the keys of the data map and of the ids known before the run.
fn new_ids_of_run(run: &Json) -> std::collections::HashSet<String> {
    let mut known = std::collections::HashSet::new();
    let mut collect = |json: &Json| {
        let mut pending = vec![json];
        while let Some(value) = pending.pop() {
            match value {
                Json::String(text) if text.starts_with("NEW") => {
                    known.insert(text.clone());
                }
                Json::Array(items) => pending.extend(items),
                Json::Object(map) => pending.extend(map.values()),
                _ => {}
            }
        }
    };
    collect(&run["datamap"]);
    collect(&run["cmdmap"]);
    collect(&run["initial"]);
    known
}

/// Placeholders of the generated `NEW...` ids of `substNEWwithIDs` (in its `{"a": ...}`
/// encoding): the uid they were substituted with.
fn generated_ids(
    subst_new_with_ids: &Json,
    known: &std::collections::HashSet<String>,
) -> HashMap<String, String> {
    let mut ids = HashMap::new();
    for pair in subst_new_with_ids["a"].as_array().into_iter().flatten() {
        if let Some(id) = pair[0].as_str().filter(|id| !known.contains(*id)) {
            ids.insert(id.to_string(), format!("NEW#uid{}", pair[1]));
        }
    }
    ids
}

/// Replaces the ids `StringUtility::getUniqueId('NEW')` generated during a run (`NEW` and 22
/// hex digits) by placeholders in order of appearance.
fn normalize_new_ids(
    value: &mut Json,
    known: &std::collections::HashSet<String>,
    map: &mut HashMap<String, String>,
) {
    match value {
        Json::String(text) => {
            if !text.contains("NEW") {
                return;
            }
            let bytes = text.as_bytes();
            let mut normalized = String::with_capacity(text.len());
            let mut position = 0;
            let mut index = 0;
            while index + 25 <= bytes.len() {
                if &bytes[index..index + 3] == b"NEW"
                    && bytes[index + 3..index + 25]
                        .iter()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b))
                {
                    let token = &text[index..index + 25];
                    if !known.contains(token) {
                        let count = map
                            .values()
                            .filter(|placeholder| placeholder.starts_with("NEW#?"))
                            .count();
                        let placeholder = map
                            .entry(token.to_string())
                            .or_insert_with(|| format!("NEW#?{}", count + 1))
                            .clone();
                        normalized.push_str(&text[position..index]);
                        normalized.push_str(&placeholder);
                        position = index + 25;
                    }
                    index += 25;
                } else {
                    index += 1;
                }
            }
            normalized.push_str(&text[position..]);
            *text = normalized;
        }
        Json::Array(items) => items
            .iter_mut()
            .for_each(|item| normalize_new_ids(item, known, map)),
        Json::Object(entries) => entries
            .values_mut()
            .for_each(|item| normalize_new_ids(item, known, map)),
        _ => {}
    }
}

fn known_failures() -> HashMap<String, String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/known_failures.txt");
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
        .map(|line| match line.split_once(" # ") {
            Some((id, reason)) => (id.trim().to_string(), reason.trim().to_string()),
            None => (line.trim().to_string(), String::new()),
        })
        .collect()
}

/// Replays a group and fails if a test outside `tests/known_failures.txt` fails or a listed
/// test passes.
pub fn check_group(group: &str) {
    use std::io::Write;
    let mut problems = problems_of(group, None);
    let mut servers = services::selected();
    servers.retain(|server| {
        let reason = NOT_COMPARED_ON_SERVERS.iter().find(|(name, system, _)| {
            *name == group && (system.is_empty() || *system == server.system)
        });
        if let Some((_, _, reason)) = reason {
            // past the capture of the test, which hides the output of a passing test
            let line = format!("{group}: not compared on {}: {reason}\n", server.name());
            std::io::stderr().write_all(line.as_bytes()).unwrap();
        }
        reason.is_none()
    });
    // the servers side by side
    problems.extend(std::thread::scope(|scope| {
        let threads: Vec<_> = servers
            .iter()
            .map(|server| scope.spawn(|| problems_of(group, Some(server))))
            .collect();
        let results = threads
            .into_iter()
            .map(|thread| thread.join().expect("replay"));
        results.flatten().collect::<Vec<String>>()
    }));
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// Replays a group on SQLite or on a server; the tests that differ without being known for it.
fn problems_of(group: &str, server: Option<&'static Server>) -> Vec<String> {
    SERVER.set(server);
    ZERO_DATES.set(group == "DataHandler-DatetimeLegacy");
    let results = replay_group(group);
    // the databases of this thread go before the next server or group
    DATABASES.with(|databases| databases.borrow_mut().clear());
    let on = server.map_or_else(String::new, |server| format!("on {}: ", server.name()));
    let known = known_failures();
    let mut problems = Vec::new();
    for result in &results {
        let id = format!("{group}::{}", result.name);
        match (&result.outcome, known.contains_key(&id)) {
            (Outcome::Failed(difference), false) => {
                problems.push(format!("{on}{id}: {difference}"))
            }
            (Outcome::Passed, true) => problems.push(format!(
                "{on}{id}: passes, remove it from known_failures.txt"
            )),
            _ => {}
        }
    }
    let passed = results
        .iter()
        .filter(|r| r.outcome == Outcome::Passed)
        .count();
    let replayable = results
        .iter()
        .filter(|r| r.outcome != Outcome::NoRuns)
        .count();
    println!("{on}{group}: {passed}/{replayable} tests reproduced");
    problems
}

/// The fixture files, without extension.
pub fn groups() -> Vec<String> {
    let mut groups: Vec<String> = std::fs::read_dir(fixtures())
        .expect("fixtures exist")
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            name.strip_suffix(".json").map(str::to_string)
        })
        // the index of the schemas of the servers is no group
        .filter(|name| name != "systems")
        .collect();
    groups.sort();
    groups
}

fn load_fixture(group: &str) -> Json {
    let path = fixtures().join(format!("{group}.json"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).expect("fixture is JSON")
}

/// Replays the first reproduced test of the group with a changed recording: the first changed
/// value of its first run. Returns the reported difference.
pub fn replay_with_tampered_result(group: &str) -> Option<String> {
    let fixture = load_fixture(group);
    let exec_time = fixture["execTime"].as_i64().unwrap_or(0);
    for test in fixture["tests"].as_array().into_iter().flatten() {
        let mut runs = test["runs"].as_array().cloned().unwrap_or_default();
        if runs.is_empty() || replay_test(&runs, exec_time).is_err() {
            continue;
        }
        let after = runs[0]["after"].as_object_mut()?;
        let rows = after
            .values_mut()
            .find_map(|rows| rows.as_array_mut().filter(|rows| !rows.is_empty()))?;
        let row = rows[0].as_object_mut()?;
        let column = row.keys().find(|column| *column != "uid")?.clone();
        row.insert(column, Json::String("tampered".into()));
        return replay_test(&runs, exec_time).err();
    }
    None
}

/// Prints the pass rate per group; rewrites `tests/known_failures.txt` with
/// `DATAHANDLER_ORACLE_BLESS=1`.
pub fn summary() {
    let mut lines = Vec::new();
    let mut failures = Vec::new();
    let mut totals = [0usize; 5];
    println!(
        "{:<55} {:>6} {:>6} {:>6} {:>9} {:>7}",
        "group", "tests", "runs", "passed", "workspace", "no-runs"
    );
    for group in groups() {
        let results = replay_group(&group);
        let replayable: Vec<&TestResult> = results
            .iter()
            .filter(|r| r.outcome != Outcome::NoRuns)
            .collect();
        let passed = replayable
            .iter()
            .filter(|r| r.outcome == Outcome::Passed)
            .count();
        let workspace = replayable.iter().filter(|r| r.workspace).count();
        let runs: usize = replayable.iter().map(|r| r.runs).sum();
        let no_runs = results.len() - replayable.len();
        println!(
            "{group:<55} {:>6} {runs:>6} {passed:>6} {workspace:>9} {no_runs:>7}",
            replayable.len()
        );
        totals[0] += replayable.len();
        totals[1] += runs;
        totals[2] += passed;
        totals[3] += workspace;
        totals[4] += no_runs;
        for result in &results {
            if let Outcome::Failed(difference) = &result.outcome {
                let reason = difference
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .replace(" # ", " ");
                failures.push(format!("{group}::{} # {}", result.name, truncate(&reason)));
                lines.push(format!(
                    "{group}::{}\n    {}",
                    result.name,
                    difference.replace('\n', "\n    ")
                ));
            }
        }
    }
    println!(
        "{:<55} {:>6} {:>6} {:>6} {:>9} {:>7}",
        "total", totals[0], totals[1], totals[2], totals[3], totals[4]
    );
    if std::env::var("DATAHANDLER_ORACLE_VERBOSE").is_ok() {
        for line in &lines {
            println!("{line}");
        }
    }
    if std::env::var("DATAHANDLER_ORACLE_BLESS").is_ok() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/known_failures.txt");
        let mut text = String::from(
            "# Recorded upstream tests the port does not reproduce, with the first difference.\n\
             # Regenerate: DATAHANDLER_ORACLE_BLESS=1 cargo test -p typo3-datahandler --test datahandler_oracle -- --ignored summary\n",
        );
        for failure in failures {
            text.push_str(&failure);
            text.push('\n');
        }
        std::fs::write(path, text).expect("known failures written");
    }
}

/// The `default` password policy of the core configuration, which the recording lacks.
fn default_password_policy() -> Array {
    plain(&serde_json::json!({
        "default": {
            "validators": {
                "TYPO3\\CMS\\Core\\PasswordPolicy\\Validator\\CorePasswordValidator": {
                    "options": {
                        "minimumLength": 8,
                        "upperCaseCharacterRequired": true,
                        "lowerCaseCharacterRequired": true,
                        "digitCharacterRequired": true,
                        "specialCharacterRequired": true
                    }
                }
            }
        }
    }))
}
