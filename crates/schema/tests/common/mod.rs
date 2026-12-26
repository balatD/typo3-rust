#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{Value as Json, json};
use typo3_database::{Connection, Row, Value};
use typo3_schema::{Change, Difference, Plan};

pub fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

pub fn fixture(name: &str) -> Json {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

pub fn strings(json: &Json) -> Vec<String> {
    let list = json.as_array().into_iter().flatten();
    list.map(|value| value.as_str().unwrap().to_string())
        .collect()
}

pub fn names(connection: &Connection, table_type: &str) -> Vec<String> {
    let sql = format!(
        "SELECT name FROM sqlite_master WHERE type = '{table_type}' AND name NOT LIKE 'sqlite_%' ORDER BY name"
    );
    let rows = connection.fetch_all(&sql, &[]).unwrap();
    rows.iter().map(|row| row["name"].as_string()).collect()
}

/// `SchemaRecording::storedSchema()`.
pub fn stored(connection: &Connection) -> Vec<Json> {
    let sql = "SELECT type, name, tbl_name, sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' ORDER BY rowid";
    let rows = connection.fetch_all(sql, &[]).unwrap();
    rows.iter()
        .map(|row| row.values().map(Value::as_string).collect())
        .collect()
}

/// A database with a recorded schema.
pub fn database(path: &str, schema: &[Json]) -> Connection {
    let connection = Connection::open(path).unwrap();
    for object in schema {
        connection
            .execute_batch(object[3].as_str().unwrap())
            .unwrap();
    }
    connection
}

/// What SQLite makes of the statements: the columns and indexes of each table with types, default
/// values and collations, as the text of a statement differs when it adds a column.
pub fn structure(connection: &Connection) -> BTreeMap<String, Vec<Row>> {
    let pragma = |name: &str, of: &str| {
        connection
            .fetch_all(&format!("PRAGMA {name}(\"{of}\")"), &[])
            .unwrap()
    };
    let mut structure = BTreeMap::new();
    for table in names(connection, "table") {
        let mut indexes = pragma("index_list", &table);
        indexes.sort_by_key(|index| index["name"].as_string());
        for index in &mut indexes {
            // Its position in the order of creation
            index.shift_remove("seq");
            let name = index["name"].as_string();
            structure.insert(format!("{table} {name}"), pragma("index_xinfo", &name));
        }
        structure.insert(format!("{table} indexes"), indexes);
        structure.insert(format!("{table} columns"), pragma("table_xinfo", &table));
        let sql = format!(
            "SELECT sql LIKE '%AUTOINCREMENT%' AS counts FROM sqlite_master WHERE name = '{table}'"
        );
        structure.insert(
            format!("{table} options"),
            connection.fetch_all(&sql, &[]).unwrap(),
        );
    }
    for view in names(connection, "view") {
        structure.insert(format!("view {view}"), Vec::new());
    }
    structure
}

pub fn content(connection: &Connection) -> BTreeMap<String, Vec<Row>> {
    let mut content = BTreeMap::new();
    for table in names(connection, "table") {
        let rows = connection.fetch_all(&format!("SELECT * FROM \"{table}\" ORDER BY rowid"), &[]);
        content.insert(table, rows.unwrap());
    }
    let tables = "SELECT name FROM sqlite_master WHERE name = 'sqlite_sequence'";
    if !connection.fetch_all(tables, &[]).unwrap().is_empty() {
        let rows = connection.fetch_all("SELECT * FROM sqlite_sequence ORDER BY name", &[]);
        content.insert("sqlite_sequence".into(), rows.unwrap());
    }
    content
}

/// Requires every record of `before` with the same values and types. New fields have their
/// default value.
pub fn assert_content_kept(before: &BTreeMap<String, Vec<Row>>, connection: &Connection) {
    let after = content(connection);
    for (table, rows) in before {
        assert_eq!(rows.len(), after[table].len(), "records of {table}");
        for (old, new) in rows.iter().zip(&after[table]) {
            for (field, value) in old {
                assert_eq!(value, &new[field], "{table}.{field}");
            }
        }
    }
    let check = connection.fetch_all("PRAGMA integrity_check", &[]).unwrap();
    assert_eq!(check[0][0], Value::from("ok"));
}

/// The plan in the form of `SchemaRecording::differences()`.
pub fn differences(plan: &Plan) -> Json {
    let mut dropped = Vec::new();
    let mut tables: BTreeMap<String, Json> = BTreeMap::new();
    let mut list = |table: &str, key: &str, name: &str| {
        let entry = tables.entry(table.to_string()).or_insert_with(|| json!({}));
        if entry[key].is_null() {
            entry[key] = json!([]);
        }
        entry[key].as_array_mut().unwrap().push(json!(name));
    };
    let mut new_tables = Vec::new();
    for (change, _) in &plan.changes {
        match change {
            Change::Table { table } => new_tables.push(table.clone()),
            Change::Field { table, field } => list(table, "addedColumns", field),
            Change::Index { table, index } if !new_tables.contains(table) => {
                list(table, "addedIndexes", index)
            }
            Change::Index { .. } | Change::Comment { .. } => {}
        }
    }
    let mut maps = Vec::new();
    for pending in &plan.pending {
        match &pending.difference {
            Difference::UnusedTable { table } => dropped.push(table.clone()),
            Difference::UnusedField { table, field } => list(table, "droppedColumns", field),
            Difference::UnusedIndex { table, index } => list(table, "droppedIndexes", index),
            Difference::ChangedIndex { table, index } => list(table, "modifiedIndexes", index),
            Difference::BlockedIndex { table, index } => list(table, "addedIndexes", index),
            Difference::ChangedField {
                table,
                field,
                current,
                expected,
            } => maps.push((table, "changedColumns", field, json!([current, expected]))),
            Difference::RenamedIndex {
                table,
                index,
                expected,
            } => maps.push((table, "renamedIndexes", index, json!(expected))),
            Difference::ChangedTableOptions { .. } => {}
        }
    }
    for (table, key, name, value) in maps {
        tables.entry(table.clone()).or_insert_with(|| json!({}))[key][name] = value;
    }
    for entry in tables.values_mut() {
        sort_index_lists(entry);
    }
    json!({"droppedTables": dropped, "tables": tables})
}

/// The recorded differences, with the new indexes in the order of [`differences`].
pub fn recorded_differences(recorded: &Json) -> Json {
    let mut recorded = recorded.clone();
    for entry in recorded["tables"].as_object_mut().unwrap().values_mut() {
        sort_index_lists(entry);
    }
    recorded
}

/// The servers a fixture of `system` was recorded on, each with the version of the recording.
pub fn targets(system: &str) -> Vec<(typo3_schema::Target, String)> {
    use typo3_database::Platform;
    let oracle = fixture(&format!("migrations.{system}.json"));
    let platform = match system {
        "mariadb" => Platform::MariaDb,
        "mysql" => Platform::MySql,
        _ => Platform::PostgreSql,
    };
    let options = oracle["defaultTableOptions"].as_object().unwrap();
    let options: Vec<(&str, &str)> = options
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str().unwrap()))
        .collect();
    strings(&oracle["versions"])
        .into_iter()
        .map(|version| {
            let target = typo3_schema::Target::new(platform, &version, &options);
            (target, version)
        })
        .collect()
}

/// The result of a case on the server of `target`.
pub fn recorded<'a>(case: &'a Json, target: &typo3_schema::Target) -> &'a Json {
    let (major, minor, _) = target.version;
    let version = match target.platform {
        typo3_database::Platform::PostgreSql => major.to_string(),
        _ => format!("{major}.{minor}"),
    };
    let results = case["recorded"].as_array().unwrap();
    let found = results
        .iter()
        .find(|result| strings(&result["versions"]).contains(&version));
    found.unwrap_or_else(|| panic!("no recording of {version}"))
}

/// The first place where two recordings differ.
pub fn difference(expected: &Json, actual: &Json) -> String {
    let (expected, actual) = (expected.to_string(), actual.to_string());
    let common = expected
        .char_indices()
        .zip(actual.chars())
        .find(|((_, a), b)| a != b)
        .map_or(expected.len().min(actual.len()), |((at, _), _)| at);
    let mut from = common.saturating_sub(60);
    while !expected.is_char_boundary(from) {
        from -= 1;
    }
    let part = |text: &str| text[from..].chars().take(220).collect::<String>();
    format!("expected …{}\n     got …{}", part(&expected), part(&actual))
}

// The test servers of `Build/Scripts/rustDatabases.sh`, selected with TYPO3_RUST_TEST_DATABASES.
#[path = "../../../database/tests/services/mod.rs"]
pub mod services;

/// A database of its own on a test server, with the target the recordings were made for.
pub struct ServerDatabase {
    // Closed before the database is dropped
    pub connection: Connection,
    pub database: services::TestDatabase,
    pub target: typo3_schema::Target,
    pub system: &'static str,
}

/// Runs a test on every selected server at the same time, each with a new database of its own;
/// on none without TYPO3_RUST_TEST_DATABASES. The servers share nothing.
pub fn on_each_server(test: impl Fn(ServerDatabase) + Sync) {
    let failed: Vec<String> = std::thread::scope(|scope| {
        let servers = services::selected().into_iter();
        let threads: Vec<_> = servers
            .map(|server| {
                let test = &test;
                let thread = scope.spawn(move || {
                    let start = std::time::Instant::now();
                    test(server_database(server));
                    eprintln!("{}: {} s", server.name(), start.elapsed().as_secs());
                });
                (server.name(), thread)
            })
            .collect();
        let failed = threads.into_iter();
        failed
            .filter_map(|(name, thread)| thread.join().err().map(|_| name))
            .collect()
    });
    assert!(failed.is_empty(), "failed on {}", failed.join(", "));
}

fn server_database(server: &'static services::Server) -> ServerDatabase {
    let database = server.create();
    let connection = database.connect();
    let oracle = fixture(&format!("migrations.{}.json", server.system));
    let options = oracle["defaultTableOptions"].as_object().unwrap();
    let mut target = typo3_schema::Target::of(&connection).unwrap();
    target.default_table_options = options
        .iter()
        .map(|(name, value)| (name.clone(), value.as_str().unwrap().to_string()))
        .collect();
    ServerDatabase {
        connection,
        database,
        target,
        system: server.system,
    }
}

impl ServerDatabase {
    /// A new connection: the server keeps the prepared statements of one until it ends.
    pub fn reconnect(&mut self) {
        self.connection = self.database.connect();
    }

    pub fn is_postgres(&self) -> bool {
        self.system == "postgres"
    }

    pub fn name(&self) -> String {
        self.database.server.name()
    }

    fn rows(&self, sql: &str) -> Vec<Row> {
        let rows = self.connection.fetch_all(sql, &[]);
        rows.unwrap_or_else(|error| panic!("{}: {error} in {sql}", self.name()))
    }

    pub fn run(&self, sql: &str) {
        let result = self.connection.execute_batch(sql);
        result.unwrap_or_else(|error| panic!("{}: {error} in {sql}", self.name()));
    }

    pub fn quote(&self, name: &str) -> String {
        self.target.platform.quote_single_identifier(name)
    }

    /// Tables and views by name: `SchemaRecording::tableNames()`.
    pub fn table_names(&self) -> Vec<(String, bool)> {
        let sql = if self.is_postgres() {
            "SELECT table_name::text AS name, table_type::text AS type FROM information_schema.tables WHERE table_schema = 'public' ORDER BY table_name"
        } else {
            "SELECT TABLE_NAME AS name, TABLE_TYPE AS type FROM information_schema.TABLES WHERE TABLE_SCHEMA = DATABASE() ORDER BY TABLE_NAME"
        };
        let rows = self.rows(sql);
        rows.iter()
            .map(|row| (row["name"].as_string(), row["type"].as_string() == "VIEW"))
            .collect()
    }

    /// Removes everything, as `SchemaRecording::replaceSchema([])`.
    pub fn clear(&self) {
        for (name, is_view) in self.table_names() {
            let kind = if is_view { "VIEW" } else { "TABLE" };
            let cascade = if self.is_postgres() { " CASCADE" } else { "" };
            self.run(&format!(
                "DROP {kind} IF EXISTS {}{cascade}",
                self.quote(&name)
            ));
        }
    }

    /// What the server stores: `SchemaRecording::storedSchema()`.
    pub fn stored(&self) -> Json {
        let mut lists: BTreeMap<String, serde_json::Map<String, Json>> = BTreeMap::new();
        if self.is_postgres() {
            for (list, sql) in POSTGRES_SCHEMA {
                for row in self.rows(sql) {
                    let mut values = row.values().map(|value| match value {
                        Value::Null => Json::Null,
                        value => json!(value.as_string()),
                    });
                    let table = values.next().unwrap();
                    let entry = lists
                        .entry(table.as_str().unwrap().to_string())
                        .or_default();
                    let rows = entry.entry(list).or_insert_with(|| json!([]));
                    rows.as_array_mut().unwrap().push(values.collect());
                }
            }
        }
        let tables = self.table_names().into_iter().map(|(name, is_view)| {
            let kind = if is_view { "view" } else { "table" };
            let definition = if is_view && self.is_postgres() {
                Json::Null
            } else if self.is_postgres() {
                lists.remove(&name).map_or(Json::Null, Json::Object)
            } else {
                let created = self.rows(&format!("SHOW CREATE TABLE {}", self.quote(&name)));
                json!(created[0].values().nth(1).unwrap().as_string())
            };
            json!([kind, name, definition])
        });
        tables.collect()
    }

    /// All records of all tables, ordered by their first column.
    pub fn content(&self) -> BTreeMap<String, Vec<Row>> {
        let tables = self.table_names().into_iter();
        tables
            .filter(|(_, is_view)| !is_view)
            .map(|(name, _)| {
                let rows = self.rows(&format!("SELECT * FROM {} ORDER BY 1", self.quote(&name)));
                (name, rows)
            })
            .collect()
    }

    /// Requires every record of `before` with the same values and types, in any order.
    pub fn assert_content_kept(&self, before: &BTreeMap<String, Vec<Row>>, name: &str) {
        let after = self.content();
        for (table, rows) in before {
            let now = after
                .get(table)
                .unwrap_or_else(|| panic!("{name}: table {table} is gone"));
            assert_eq!(rows.len(), now.len(), "{name}: records of {table}");
            let fields: Vec<&String> = rows.first().into_iter().flat_map(Row::keys).collect();
            let sorted = |rows: &[Row]| {
                let mut rows: Vec<Vec<Option<Value>>> = rows
                    .iter()
                    .map(|row| {
                        fields
                            .iter()
                            .map(|field| row.get(*field).cloned())
                            .collect()
                    })
                    .collect();
                rows.sort_by_key(|row| format!("{row:?}"));
                rows
            };
            for (old, new) in sorted(rows).iter().zip(sorted(now)) {
                for ((field, old), new) in fields.iter().zip(old).zip(new) {
                    assert_eq!(old, &new, "{name}: {table}.{field}");
                }
            }
        }
    }

    /// Three records in each table: ordinary values, NULL wherever it is allowed, and the limits
    /// of the types with long texts of characters of one to four bytes.
    pub fn fill(&self) {
        let sql = if self.is_postgres() {
            "SELECT c.table_name::text AS table_name, c.column_name::text AS field, c.udt_name::text AS type, c.is_nullable::text AS nullable, c.character_maximum_length::text AS length, c.numeric_precision::text AS digits, c.numeric_scale::text AS scale, '' AS declared, 'utf8mb4' AS charset FROM information_schema.columns c JOIN information_schema.tables t ON t.table_schema = c.table_schema AND t.table_name = c.table_name AND t.table_type = 'BASE TABLE' WHERE c.table_schema = 'public' ORDER BY c.table_name, c.ordinal_position"
        } else {
            "SELECT c.TABLE_NAME AS table_name, c.COLUMN_NAME AS field, c.DATA_TYPE AS type, c.IS_NULLABLE AS nullable, c.CHARACTER_MAXIMUM_LENGTH AS length, c.NUMERIC_PRECISION AS digits, c.NUMERIC_SCALE AS scale, c.COLUMN_TYPE AS declared, c.CHARACTER_SET_NAME AS charset FROM information_schema.COLUMNS c JOIN information_schema.TABLES t ON t.TABLE_SCHEMA = c.TABLE_SCHEMA AND t.TABLE_NAME = c.TABLE_NAME AND t.TABLE_TYPE = 'BASE TABLE' WHERE c.TABLE_SCHEMA = DATABASE() ORDER BY c.TABLE_NAME, c.ORDINAL_POSITION"
        };
        // MariaDB has JSON as a text with a check
        let json = "IF(c.DATA_TYPE = 'longtext' AND EXISTS(SELECT * FROM information_schema.CHECK_CONSTRAINTS k WHERE k.CONSTRAINT_SCHEMA = DATABASE() AND k.TABLE_NAME = c.TABLE_NAME AND k.CHECK_CLAUSE = CONCAT('json_valid(`', c.COLUMN_NAME, '`)')), 'json', c.DATA_TYPE)";
        let sql = match self.target.platform {
            typo3_database::Platform::MariaDb => {
                sql.replace("c.DATA_TYPE AS type", &format!("{json} AS type"))
            }
            _ => sql.to_string(),
        };
        let mut tables: BTreeMap<String, Vec<Row>> = BTreeMap::new();
        for column in self.rows(&sql) {
            let table = column["table_name"].as_string();
            tables.entry(table).or_default().push(column);
        }
        for (table, columns) in &tables {
            for number in 1..=3 {
                let row: Row = columns
                    .iter()
                    .enumerate()
                    .map(|(index, column)| {
                        let value = fill_value(column, number, index as i64);
                        (column["field"].as_string(), value)
                    })
                    .collect();
                let result = self.connection.insert(table, &row);
                result.unwrap_or_else(|error| panic!("{}: {table}: {error}", self.name()));
            }
        }
    }
}

/// A value for a column of `ServerDatabase::fill()`.
fn fill_value(column: &Row, number: i64, index: i64) -> Value {
    let text = |name: &str| column[name].as_string();
    let amount = |name: &str| text(name).parse::<usize>().unwrap_or(0);
    if text("nullable") == "YES" && number == 2 {
        return Value::Null;
    }
    let unsigned = text("declared").contains("unsigned");
    let integer = |max: i64, unsigned_max: i64| match (number, unsigned) {
        (1, _) => Value::Int(100 + index),
        (2, false) => Value::Int(-max - 1),
        (2, true) => Value::Int(0),
        (_, false) => Value::Int(max),
        (_, true) => Value::Int(unsigned_max),
    };
    // A column of another character set than utf8mb4 is one of ASCII in TYPO3
    let characters = match text("charset").as_str() {
        "utf8mb4" => ['ä', '€', '😀', 'x', '\'', '\\', '"', '\n'],
        _ => ['a', 'B', '~', 'x', '\'', '\\', '"', '\n'],
    };
    let long = |length: usize| -> String {
        let start = format!("{number} {} ", text("field"));
        let rest = characters.iter().copied().cycle().take(length);
        start.chars().chain(rest).take(length).collect()
    };
    match text("type").as_str() {
        "tinyint" => integer(127, 255),
        "smallint" | "int2" => integer(32767, 65535),
        "year" => Value::Int(2000 + number),
        "mediumint" => integer(8388607, 16777215),
        "int" | "int4" => integer(2147483647, 4294967295),
        "bigint" | "int8" => integer(i64::MAX, i64::MAX),
        "decimal" | "numeric" => {
            let (digits, scale) = (amount("digits"), amount("scale"));
            let nines = format!("{}.{}", "9".repeat(digits - scale), "9".repeat(scale));
            let nines = nines.trim_end_matches('.').to_string();
            Value::Text(match (number, unsigned) {
                (1, _) => "1".into(),
                (2, false) => format!("-{nines}"),
                (2, true) => "0".into(),
                _ => nines,
            })
        }
        "float" | "double" | "float4" | "float8" => Value::Float(match number {
            3 => 1.5e10,
            number => number as f64 + 0.25,
        }),
        "date" => {
            Value::Text(["2024-02-29", "1000-01-01", "9999-12-31"][number as usize - 1].into())
        }
        "datetime" | "timestamp" => Value::Text(
            [
                "2024-02-29 23:59:59",
                "1000-01-01 00:00:00",
                "9999-12-31 23:59:59",
            ][number as usize - 1]
                .into(),
        ),
        "time" => Value::Text(format!("23:59:0{number}")),
        "json" => Value::Text(format!("{{\"n\": [{number}, \"ä😀\", null]}}")),
        "uuid" => Value::Text(format!(
            "00000000-0000-4000-8000-{:012}",
            number * 1000 + index
        )),
        "enum" | "set" => {
            let declared = text("declared");
            let mut values = declared.split('\'');
            Value::Text(values.nth(1).unwrap_or_default().to_string())
        }
        "binary" | "varbinary" | "tinyblob" | "blob" | "mediumblob" | "longblob" | "bytea" => {
            let length = match amount("length") {
                0 => 70000,
                length => length.min(70000),
            };
            let length = if number == 3 { length } else { length.min(6) };
            let bytes = [number as u8, 0, 255, b'\'', b'\\', 0x80];
            Value::Blob(bytes.iter().cycle().take(length).copied().collect())
        }
        // Texts: MariaDB and MySQL count the bytes of `TEXT` types, the characters of `VARCHAR`
        kind => {
            let length = match (kind, amount("length")) {
                ("tinytext", _) => 60,
                ("text", 65535) => 16000,
                (_, 0) | ("mediumtext" | "longtext", _) => 70000,
                (_, length) => length,
            };
            Value::Text(long(if number == 3 { length } else { length.min(40) }))
        }
    }
}

/// The lists of `SchemaRecording::POSTGRES_SCHEMA`.
const POSTGRES_SCHEMA: [(&str, &str); 5] = [
    (
        "columns",
        "SELECT table_name::text, column_name::text, column_default::text, is_nullable::text, udt_name::text, character_maximum_length::text, numeric_precision::text, numeric_scale::text, datetime_precision::text, is_identity::text, identity_generation::text FROM information_schema.columns WHERE table_schema = 'public' ORDER BY table_name, ordinal_position",
    ),
    (
        "indexes",
        "SELECT tablename::text, indexname::text, indexdef FROM pg_indexes WHERE schemaname = 'public' ORDER BY tablename, indexname",
    ),
    (
        "constraints",
        "SELECT conrelid::regclass::text, conname::text, contype::text, pg_get_constraintdef(oid) FROM pg_constraint WHERE connamespace = 'public'::regnamespace AND contype <> 'n' ORDER BY 1, 2",
    ),
    (
        "comments",
        "SELECT c.relname::text, COALESCE(a.attname::text, ''), d.description FROM pg_description d JOIN pg_class c ON c.oid = d.objoid AND d.classoid = 'pg_class'::regclass LEFT JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum = d.objsubid AND d.objsubid > 0 WHERE c.relnamespace = 'public'::regnamespace ORDER BY 1, 2",
    ),
    (
        "sequences",
        "SELECT t.relname::text AS table_name, s.relname::text AS sequence_name, q.data_type::text, q.start_value::text, q.increment_by::text FROM pg_class s JOIN pg_depend d ON d.objid = s.oid AND d.classid = 'pg_class'::regclass AND d.refclassid = 'pg_class'::regclass AND d.deptype IN ('a', 'i') JOIN pg_class t ON t.oid = d.refobjid JOIN pg_sequences q ON q.schemaname = 'public' AND q.sequencename = s.relname WHERE s.relkind = 'S' AND s.relnamespace = 'public'::regnamespace ORDER BY 1, 2",
    ),
];

/// Runs one case of many and keeps its name when it fails, so that a run shows all failures.
pub fn check(failures: &mut Vec<String>, name: &str, case: impl FnOnce()) {
    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(case)).is_err() {
        failures.push(name.chars().take(200).collect());
    }
}

pub fn assert_none_failed(failures: &[String]) {
    assert!(
        failures.is_empty(),
        "{} failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// Blocked indexes are listed apart from the new ones, and MariaDB and MySQL list the indexes of
/// a table in no fixed order.
fn sort_index_lists(entry: &mut Json) {
    for list in ["addedIndexes", "modifiedIndexes", "droppedIndexes"] {
        if let Some(indexes) = entry.get_mut(list).and_then(Json::as_array_mut) {
            indexes.sort_by_key(Json::to_string);
        }
    }
}

/// What MariaDB and MySQL store without the positions of the counters, which depend on the
/// content.
pub fn without_counters(stored: &Json) -> Json {
    let text = stored.to_string();
    let mut result = String::new();
    let mut rest = text.as_str();
    while let Some(at) = rest.find(" AUTO_INCREMENT=") {
        result += &rest[..at];
        rest = rest[at + 16..].trim_start_matches(|c: char| c.is_ascii_digit());
    }
    serde_json::from_str(&(result + rest)).unwrap()
}
