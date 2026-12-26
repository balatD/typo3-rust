//! Single statements, TCA fields and updates against `oracle/MigrationOracleTest.php`.

mod common;

use common::*;
use serde_json::{Value as Json, json};
use std::collections::BTreeMap;
use typo3_core::Tca;
use typo3_database::{Connection, Error};
use typo3_schema::reader::create_table_statements;

use typo3_schema::{Difference, Plan, expected_tables, plan, update};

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
    check_all(&fixture("migrations.json")["tca"], 164);
}

#[test]
fn updates_have_the_recorded_result() {
    let oracle = fixture("migrations.json");
    let cases = oracle["updates"].as_array().unwrap();
    assert_eq!(cases.len(), 32);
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

/// The tables of a case for a server.
fn server_tables(
    sql: &str,
    tca: &Json,
    server: &ServerDatabase,
) -> Result<Vec<typo3_schema::Table>, Error> {
    let tca = Tca::new(tca.as_object().cloned().unwrap_or_default());
    typo3_schema::expected_tables_for(&create_table_statements(sql), &tca, &server.target)
}

/// The first statement the original could not run.
fn failed_statement(recorded: &Json) -> Option<usize> {
    let statements = recorded["statements"].as_array()?;
    statements.iter().position(|statement| statement[1] != "")
}

/// On MariaDB, MySQL and PostgreSQL the database has the recorded tables after the creation, and
/// the differences the original still finds in it. Where the original goes on after a statement
/// the server refuses, the port ends there: PostgreSQL has nothing then, MariaDB and MySQL the
/// tables before it.
#[test]
fn single_cases_create_the_recorded_database_on_the_servers() {
    on_each_server(|server| {
        let mut failures = Vec::new();
        let oracle = fixture(&format!("migrations.{}.json", server.system));
        let mut checked = 0;
        for group in ["sql", "tca"] {
            for case in oracle[group].as_array().unwrap() {
                let label = format!("{} {} {}", server.name(), case["sql"], case["tca"]);
                check(&mut failures, &label, || {
                    let recorded = recorded(case, &server.target);
                    let name = format!("{} {} {}", server.name(), case["sql"], case["tca"]);
                    server.clear();
                    let Ok(tables) =
                        server_tables(case["sql"].as_str().unwrap(), &case["tca"], &server)
                    else {
                        assert!(recorded["code"].is_number(), "{name}");
                        return;
                    };
                    let result = update(&server.connection, &tables);
                    // The original fails when it writes the statements
                    if recorded["code"].is_number() {
                        let error = result.expect_err(&name);
                        assert_eq!(
                            json!([error.code, error.message]),
                            json!([recorded["code"], recorded["message"]]),
                            "{name}"
                        );
                        return;
                    }
                    if let Some(failed) = failed_statement(recorded) {
                        let error = result.expect_err(&name);
                        let statement = recorded["statements"][failed][0].as_str().unwrap();
                        assert!(error.message.contains(statement), "{name}: {error}");
                        if server.is_postgres() {
                            assert_eq!(server.stored(), json!([]), "{name}");
                        }
                        return;
                    }
                    let created = result.unwrap_or_else(|error| panic!("{name}: {error}"));
                    let statements: Vec<&String> =
                        created.changes.iter().map(|(_, sql)| sql).collect();
                    let run: Vec<&Json> = recorded["statements"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|statement| &statement[0])
                        .collect();
                    assert_eq!(json!(statements), json!(run), "{name}");
                    let stored = server.stored();
                    assert!(
                        stored == recorded["schema"],
                        "{name}\n{}",
                        difference(&recorded["schema"], &stored)
                    );
                    let again = plan(&server.connection, &tables).unwrap();
                    assert!(again.changes.is_empty(), "{name}: {:?}", again.changes);
                    assert_eq!(
                        differences(&again),
                        recorded_differences(&recorded["differences"]),
                        "{name}"
                    );
                    checked += 1;
                });
            }
        }
        assert!(
            failures.len() + checked > 200,
            "{}: {checked}",
            server.name()
        );
        assert_none_failed(&failures);
    });
}

/// Every statement of a plan, each list sorted.
fn sorted(lists: &[&Json]) -> Vec<String> {
    let mut statements: Vec<String> = lists
        .iter()
        .flat_map(|list| match list {
            Json::Object(map) => map
                .values()
                .map(|v| v.as_str().unwrap().to_string())
                .collect(),
            other => strings(other),
        })
        .collect();
    statements.sort();
    statements
}

#[test]
fn updates_have_the_recorded_result_on_the_servers() {
    on_each_server(|server| {
        let mut failures = Vec::new();
        let oracle = fixture(&format!("migrations.{}.json", server.system));
        let cases = oracle["updates"].as_array().unwrap();
        assert_eq!(cases.len(), 32);
        for case in cases {
            let label = format!("{} {}", server.name(), case["name"]);
            check(&mut failures, &label, || {
                let recorded = recorded(case, &server.target);
                let name = format!("{} {}", server.name(), case["name"]);
                server.clear();
                let before = server_tables(case["before"].as_str().unwrap(), &json!({}), &server);
                update(&server.connection, &before.unwrap()).unwrap();
                for sql in strings(&case["rows"]) {
                    server.run(&sql);
                }
                let stored = server.stored();
                let content = server.content();
                let tables =
                    server_tables(case["after"].as_str().unwrap(), &json!({}), &server).unwrap();

                // What is new has the statements the database analyzer offers as additions, the rest
                // those of its changes and removals
                let planned = plan(&server.connection, &tables).unwrap();
                // MariaDB and MySQL take a counting field only together with its key, as the
                // original adds them when it installs. Its analyzer offers two statements, of
                // which the first fails.
                let together = case["name"] == "new uid" && !server.is_postgres();
                let mut found = differences(&planned);
                if together {
                    found["tables"]["a"]["addedIndexes"] = json!(["primary"]);
                }
                assert_eq!(
                    found,
                    recorded_differences(&recorded["differences"]),
                    "{name}"
                );
                let (add, remove) = (&recorded["suggestions"][0], &recorded["suggestions"][1]);
                let blocked = |pending: &&typo3_schema::Pending| {
                    matches!(pending.difference, Difference::BlockedIndex { .. })
                };
                let mut additions: Vec<String> =
                    planned.changes.iter().map(|(_, s)| s.clone()).collect();
                additions.extend(
                    (planned.pending.iter().filter(blocked)).flat_map(|p| p.statements.clone()),
                );
                additions.sort();
                if together {
                    let run: Vec<&Json> =
                        recorded["statements"].as_array().unwrap().iter().collect();
                    let table = server.quote("a");
                    let statement =
                        run[0][0]
                            .as_str()
                            .unwrap()
                            .replacen(" a ", &format!(" {table} "), 1);
                    assert_eq!(additions, [statement], "{name}");
                } else {
                    assert_eq!(
                        additions,
                        sorted(&[&add["create_table"], &add["add"]]),
                        "{name}"
                    );
                }
                let mut pending: Vec<String> = (planned.pending.iter().filter(|p| !blocked(p)))
                    .flat_map(|pending| pending.statements.clone())
                    .collect();
                pending.sort();
                let suggested = sorted(&[
                    &add["change"],
                    &remove["change"],
                    &remove["change_table"],
                    &remove["drop"],
                    &remove["drop_table"],
                ]);
                assert_eq!(pending, suggested, "{name}");

                let result = update(&server.connection, &tables);
                if failed_statement(recorded).is_some() {
                    let error = result.expect_err(&name);
                    if server.is_postgres() {
                        assert_eq!(server.stored(), stored, "{name}");
                    }
                    server.assert_content_kept(&content, &name);
                    let again = update(&server.connection, &tables).expect_err(&name);
                    let message =
                        |error: &Error| error.message.split(" (").next().unwrap().to_string();
                    assert_eq!(message(&again), message(&error), "{name}");
                    return;
                }
                let result = result.unwrap_or_else(|error| panic!("{name}: {error}"));
                assert_eq!(result, planned, "{name}");
                server.assert_content_kept(&content, &name);
                // The original changes storage engine and character set of a table even when it
                // only adds; here that is pending, and the table stays as it is
                let run = recorded["statements"].as_array().unwrap();
                let only_reported = result.pending.iter().any(|pending| {
                    let mut statements = pending.statements.iter();
                    statements.any(|statement| run.iter().any(|run| run[0] == **statement))
                });
                let stored = server.stored();
                assert!(
                    stored == recorded["schema"] || only_reported,
                    "{name}\n{}",
                    difference(&recorded["schema"], &stored)
                );
                let rows: BTreeMap<String, Vec<Json>> = (server.content().iter())
                    .map(|(table, rows)| (table.clone(), rows.iter().map(text_row).collect()))
                    .collect();
                assert_eq!(json!(rows), recorded["content"], "{name}");
            });
        }
        assert_none_failed(&failures);
    });
}

/// A record as the oracle stores it: every value as text.
fn text_row(row: &typo3_database::Row) -> Json {
    let values = row.iter().map(|(field, value)| {
        let value = match value {
            typo3_database::Value::Null => Json::Null,
            other => json!(other.as_string()),
        };
        (field.clone(), value)
    });
    Json::Object(values.collect())
}
