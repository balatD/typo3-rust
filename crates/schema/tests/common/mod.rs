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
    // Blocked indexes are listed apart from the others
    for entry in tables.values_mut() {
        if let Some(indexes) = entry.get_mut("addedIndexes").and_then(Json::as_array_mut) {
            indexes.sort_by_key(Json::to_string);
        }
    }
    json!({"droppedTables": dropped, "tables": tables})
}

/// The recorded differences, with the new indexes in the order of [`differences`].
pub fn recorded_differences(recorded: &Json) -> Json {
    let mut recorded = recorded.clone();
    for entry in recorded["tables"].as_object_mut().unwrap().values_mut() {
        if let Some(indexes) = entry.get_mut("addedIndexes").and_then(Json::as_array_mut) {
            indexes.sort_by_key(Json::to_string);
        }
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
