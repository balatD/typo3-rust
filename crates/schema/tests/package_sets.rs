//! The schema of package sets and updates between them against `oracle/PackageSetsOracleTest.php`.

mod common;

use std::sync::LazyLock;

use common::*;
use serde_json::{Map, Value as Json};
use typo3_core::{Package, PackageManager, Tca};
use typo3_database::{Connection, Row, Value};
use typo3_schema::{Table, expected_tables, plan, reader, stored_schema, update};

static ORACLE: LazyLock<Json> = LazyLock::new(|| fixture("package-sets.json"));

fn pooled(hashes: &Json) -> Vec<Json> {
    let hashes = hashes.as_array().unwrap().iter();
    hashes
        .map(|hash| ORACLE["pool"][hash.as_str().unwrap()].clone())
        .collect()
}

fn tca(set: &Json) -> Tca {
    let mut tca = Map::new();
    for (name, table) in set["tca"].as_object().unwrap() {
        let mut definition = ORACLE["pool"][table["other"].as_str().unwrap()].clone();
        let columns = table["columns"].as_object().unwrap().iter();
        let columns: Map<String, Json> = columns
            .map(|(name, hash)| (name.clone(), ORACLE["pool"][hash.as_str().unwrap()].clone()))
            .collect();
        definition["columns"] = columns.into();
        tca.insert(name.clone(), definition);
    }
    Tca::new(tca)
}

fn statements(set: &Json) -> Vec<String> {
    let packages = set["packages"].as_object().unwrap().iter();
    let active = packages
        .map(|(key, path)| Package {
            key: key.clone(),
            composer_name: None,
            path: repository()
                .join(path.as_str().unwrap())
                .display()
                .to_string(),
        })
        .collect();
    let definition = reader::tables_definition(&PackageManager { active }, &set["confVars"]);
    reader::create_table_statements(&definition.unwrap())
}

fn tables(set: &Json) -> Vec<Table> {
    expected_tables(&statements(set), &tca(set)).unwrap()
}

/// Two records in each table, with values of the declared types and the odd ones SQLite allows.
fn fill(connection: &Connection) {
    for table in names(connection, "table") {
        let columns = connection
            .fetch_all(&format!("PRAGMA table_info(\"{table}\")"), &[])
            .unwrap();
        for number in 1..=2 {
            let row: Row = columns
                .iter()
                .enumerate()
                .map(|(index, column)| {
                    let field = column["name"].as_string();
                    let declared = column["type"].as_string();
                    let value = match declared.as_str() {
                        _ if column["notnull"].as_int() == 0 && number == 2 => Value::Null,
                        declared if declared.contains("INT") => {
                            Value::Int(number * 100 + index as i64)
                        }
                        "BLOB" => Value::Blob(vec![0, 255, number as u8]),
                        "DOUBLE PRECISION" => Value::Float(number as f64 + 0.25),
                        _ => Value::Text(format!("{field} {number} 'ä\n007")),
                    };
                    (field, value)
                })
                .collect();
            connection.insert(&table, &row).unwrap();
        }
    }
    // A deleted record: its uid must not be used again
    connection
        .execute_batch("INSERT INTO pages (uid) VALUES (9000); DELETE FROM pages WHERE uid = 9000")
        .unwrap();
}

#[test]
fn new_databases_are_those_of_the_original() {
    let sets = ORACLE["sets"].as_object().unwrap();
    assert_eq!(sets.len(), 36);
    for (name, set) in sets {
        assert_eq!(
            statements(set),
            pooled(&set["statements"])
                .iter()
                .map(|s| s.as_str().unwrap())
                .collect::<Vec<_>>(),
            "{name}"
        );
        let connection = Connection::open_in_memory().unwrap();
        let expected = tables(set);
        let result = update(&connection, &expected).unwrap();
        assert!(result.pending.is_empty(), "{name}");
        let schema = pooled(&set["schema"]);
        for (actual, expected) in stored(&connection).iter().zip(&schema) {
            assert_eq!(actual, expected, "{name}");
        }
        assert_eq!(stored(&connection).len(), schema.len(), "{name}");
        let sql: Vec<&str> = schema
            .iter()
            .map(|object| object[3].as_str().unwrap())
            .collect();
        assert_eq!(stored_schema(&connection).unwrap(), sql);
        assert_eq!(
            plan(&connection, &expected).unwrap(),
            Default::default(),
            "{name}"
        );
    }
}

#[test]
fn updates_have_the_result_of_the_original_and_keep_the_content() {
    let updates = ORACLE["updates"].as_array().unwrap();
    assert_eq!(updates.len(), 69);
    for case in updates {
        let name = format!("{} to {}", case["from"], case["to"]);
        let from = &ORACLE["sets"][case["from"].as_str().unwrap()];
        let to = &ORACLE["sets"][case["to"].as_str().unwrap()];
        let connection = database(":memory:", &pooled(&from["schema"]));
        fill(&connection);
        let before = content(&connection);
        let expected = tables(to);

        let result = update(&connection, &expected).unwrap();
        assert_eq!(
            differences(&result),
            recorded_differences(&case["differences"]),
            "{name}"
        );
        assert_content_kept(&before, &connection);
        let recorded = database(":memory:", &pooled(&case["schema"]));
        assert_eq!(structure(&connection), structure(&recorded), "{name}");

        let again = plan(&connection, &expected).unwrap();
        assert!(again.changes.is_empty(), "{name}: {:?}", again.changes);
        assert_eq!(again.pending, result.pending, "{name}");
    }
}
