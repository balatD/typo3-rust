//! Single statements, TCA fields and updates against `oracle/MigrationOracleTest.php`.

mod common;

use common::*;
use serde_json::{Value as Json, json};
use typo3_core::Tca;
use typo3_database::{Connection, Error};
use typo3_schema::reader::create_table_statements;
use typo3_schema::{Plan, expected_tables, update};

fn migrate(connection: &Connection, sql: &str, tca: &Json) -> Result<Plan, Error> {
    let tca = Tca::new(tca.as_object().cloned().unwrap_or_default());
    update(
        connection,
        &expected_tables(&create_table_statements(sql), &tca)?,
    )
}

/// An error of the original while it reads the definition has the same code and message. Where it
/// goes on after an error of the database, the port has the error and changes nothing.
fn check_creation(case: &Json) -> Result<(), String> {
    let connection = Connection::open_in_memory().unwrap();
    let result = migrate(&connection, case["sql"].as_str().unwrap(), &case["tca"]);
    let failed = case["errors"]
        .as_object()
        .is_some_and(|errors| !errors.is_empty());
    let (actual, expected) = match result {
        Err(error) if failed && error.message.contains("syntax error") => {
            (json!(stored(&connection)), json!([]))
        }
        Err(error) => (
            json!([error.code, error.message]),
            json!([case["code"], case["message"]]),
        ),
        Ok(_) => (
            json!([{}, stored(&connection)]),
            json!([case["errors"], case["schema"]]),
        ),
    };
    if actual == expected {
        return Ok(());
    }
    Err(format!(
        "{} {}\nexpected {expected}\n     got {actual}",
        case["sql"], case["tca"]
    ))
}

fn check_all(cases: &Json, count: usize) {
    let cases = cases.as_array().unwrap();
    assert_eq!(cases.len(), count);
    let failures: Vec<String> = cases
        .iter()
        .filter_map(|c| check_creation(c).err())
        .collect();
    assert!(
        failures.is_empty(),
        "{} failures\n{}",
        failures.len(),
        failures.join("\n\n")
    );
}

#[test]
fn statements_create_the_recorded_tables() {
    check_all(&fixture("migrations.json")["sql"], 128);
}

#[test]
fn tca_creates_the_recorded_fields() {
    check_all(&fixture("migrations.json")["tca"], 163);
}

#[test]
fn updates_have_the_recorded_result() {
    let oracle = fixture("migrations.json");
    let cases = oracle["updates"].as_array().unwrap();
    assert_eq!(cases.len(), 26);
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let connection = Connection::open_in_memory().unwrap();
        migrate(&connection, case["before"].as_str().unwrap(), &json!({})).unwrap();
        for sql in strings(&case["rows"]) {
            connection.execute_batch(&sql).unwrap();
        }
        let before = (stored(&connection), content(&connection));
        let result = migrate(&connection, case["after"].as_str().unwrap(), &json!({}));

        // The original goes on after errors, or recreates the table
        let refused = match name {
            "required field" => Some("new field a_test_table.slug: Cannot add a NOT NULL column"),
            "required field and index" => {
                Some("new field a_test_table.slug: Cannot add a NOT NULL column")
            }
            "unique index of equal values" => {
                Some("new index only_7df004eb of a_test_table: UNIQUE constraint failed")
            }
            "new uid" => Some("Unsupported: new AUTO_INCREMENT field a.uid of an existing table"),
            _ => None,
        };
        if let Some(message) = refused {
            let error = result.unwrap_err();
            assert!(error.message.starts_with(message), "{name}: {error}");
            assert_eq!(
                (stored(&connection), content(&connection)),
                before,
                "{name}"
            );
            continue;
        }
        let differences = differences(&result.unwrap());
        assert_eq!(
            differences,
            recorded_differences(&case["differences"]),
            "{name}"
        );
        assert_content_kept(&before.1, &connection);
        let recorded = database(":memory:", case["schema"].as_array().unwrap());
        assert_eq!(structure(&connection), structure(&recorded), "{name}");
        for (table, rows) in case["content"].as_object().unwrap() {
            let actual: Vec<Json> = content(&connection)[table].iter().map(json_row).collect();
            assert_eq!(&json!(actual), rows, "{name}");
        }
    }
}

fn json_row(row: &typo3_database::Row) -> Json {
    use typo3_database::Value;
    let values = row.iter().map(|(field, value)| {
        let value = match value {
            Value::Null => Json::Null,
            Value::Int(value) => json!(value),
            Value::Float(value) => json!(value),
            other => json!(other.as_string()),
        };
        (field.clone(), value)
    });
    Json::Object(values.collect())
}
