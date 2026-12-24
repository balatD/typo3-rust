//! The schema of package sets and updates between them against `oracle/PackageSetsOracleTest.php`.

mod common;

use std::sync::LazyLock;

use common::*;
use serde_json::{Map, Value as Json, json};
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

fn package(key: &str, path: &str) -> Package {
    Package {
        key: key.to_string(),
        composer_name: None,
        path: repository().join(path).display().to_string(),
    }
}

fn statements(set: &Json) -> Vec<String> {
    let packages = set["packages"].as_object().unwrap().iter();
    let active = packages
        .map(|(key, path)| package(key, path.as_str().unwrap()))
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

/// From the YAML configuration of the extensions to the database, without PHP.
#[test]
fn computed_tca_leads_to_the_same_databases() {
    let defaults =
        typo3_configuration::load(&package("core", ""), "Configuration/DefaultConfiguration");
    let mut conf = defaults.unwrap().unwrap().as_array().cloned().unwrap();
    // The settings of all `ext_conf_template.txt`
    let recording = repository().join("crates/configuration/tests/fixtures/tca.json");
    let recording: Json =
        serde_json::from_str(&std::fs::read_to_string(recording).unwrap()).unwrap();
    // All settings are strings
    fn array(json: &Json) -> typo3_site::Value {
        match json {
            Json::Object(entries) => typo3_site::Value::Array(
                entries
                    .iter()
                    .map(|(key, value)| (key.as_str().into(), array(value)))
                    .collect(),
            ),
            value => value.as_str().unwrap().into(),
        }
    }
    conf.insert("EXTENSIONS", array(&recording["extensions"]));
    for (name, set) in ORACLE["sets"].as_object().unwrap() {
        let packages = set["packages"].as_object().unwrap().iter();
        let packages = PackageManager {
            active: packages
                .map(|(key, path)| package(key, path.as_str().unwrap()))
                .collect(),
        };
        let tca = typo3_configuration::tca::create(typo3_configuration::Instance {
            packages: &packages,
            conf: &conf,
            now: 1700000000,
            timezone: typo3_configuration::TimeZone::Offset(0),
            locales: &[],
            env: &Default::default(),
            context: "Production",
        });
        let tca = typo3_site::Value::Array(tca.unwrap());
        let tca = Tca::from_json(&typo3_site::value::json_encode(&tca).unwrap()).unwrap();
        let connection = Connection::open_in_memory().unwrap();
        update(
            &connection,
            &expected_tables(&statements(set), &tca).unwrap(),
        )
        .unwrap();
        assert_eq!(stored(&connection), pooled(&set["schema"]), "{name}");
    }
}

#[test]
fn caches_need_tables_only_in_the_database_backend() {
    let sql = |keys: &[&str], conf: Json| {
        let active = keys
            .iter()
            .map(|key| package(key, &format!("typo3/sysext/{key}/")));
        reader::tables_definition(
            &PackageManager {
                active: active.collect(),
            },
            &conf,
        )
    };
    let caches = |configuration: Json| {
        let conf = json!({"SYS": {"caching": {"cacheConfigurations": {"one": configuration}}}});
        sql(&["core"], conf).map(|sql| sql.contains("CREATE TABLE cache_one_tags ("))
    };
    let backend = "TYPO3\\CMS\\Core\\Cache\\Backend\\";
    assert!(caches(json!({})).unwrap());
    assert!(caches(json!({"backend": format!("{backend}Typo3DatabaseBackend")})).unwrap());
    assert!(caches(json!({"backend": format!("\\{backend}Typo3DatabaseBackend")})).unwrap());
    assert!(!caches(json!({"backend": format!("{backend}NullBackend")})).unwrap());
    let error = caches(json!({"backend": "Vendor\\Backend"})).unwrap_err();
    assert_eq!(
        error.message,
        "Unsupported: backend Vendor\\Backend of the cache one"
    );

    let conf = json!({"EXTENSIONS": {"indexed_search": {"useMysqlFulltext": "1"}}});
    assert!(
        sql(&["core", "indexed_search"], conf.clone())
            .unwrap()
            .contains("FULLTEXT")
    );
    assert!(!sql(&["core"], conf).unwrap().contains("FULLTEXT"));
}
