//! The statements for a new database on MariaDB, MySQL and PostgreSQL against the recordings of
//! `oracle/MigrationOracleTest.php` on each server. Needs no server.

mod common;

use common::*;
use serde_json::{Value as Json, json};
use typo3_core::Tca;
use typo3_schema::reader::create_table_statements;
use typo3_schema::{Target, create_statements, expected_tables_for};

/// What the original does with the case on this server: the error of the definition, or the
/// statements it runs.
fn check(case: &Json, recorded: &Json, target: &Target) -> Result<(), String> {
    let tca = Tca::new(case["tca"].as_object().cloned().unwrap_or_default());
    let statements = create_table_statements(case["sql"].as_str().unwrap());
    let result = expected_tables_for(&statements, &tca, target)
        .and_then(|tables| create_statements(&tables, target));
    let (actual, expected) = match result {
        Err(error) => (
            json!([error.code, error.message]),
            json!([recorded["code"], recorded["message"]]),
        ),
        Ok(statements) => {
            let recorded = recorded["statements"].as_array();
            let recorded: Vec<&Json> = recorded.into_iter().flatten().map(|s| &s[0]).collect();
            (json!(statements), json!(recorded))
        }
    };
    if actual == expected {
        return Ok(());
    }
    Err(format!(
        "{:?} {} {}\n{}",
        target.version,
        case["sql"],
        case["tca"],
        difference(&expected, &actual)
    ))
}

fn check_all(system: &str, group: &str, count: usize) {
    for (target, _) in targets(system) {
        let oracle = fixture(&format!("migrations.{system}.json"));
        let cases = oracle[group].as_array().unwrap();
        assert_eq!(cases.len(), count);
        let failures: Vec<String> = cases
            .iter()
            .filter_map(|case| check(case, recorded(case, &target), &target).err())
            .collect();
        assert!(
            failures.is_empty(),
            "{} failures\n{}",
            failures.len(),
            failures.join("\n\n")
        );
    }
}

#[test]
fn statements_create_the_recorded_tables_on_mariadb() {
    check_all("mariadb", "sql", 128);
}

#[test]
fn statements_create_the_recorded_tables_on_mysql() {
    check_all("mysql", "sql", 128);
}

#[test]
fn statements_create_the_recorded_tables_on_postgres() {
    check_all("postgres", "sql", 128);
}

#[test]
fn tca_creates_the_recorded_fields_on_mariadb() {
    check_all("mariadb", "tca", 164);
}

#[test]
fn tca_creates_the_recorded_fields_on_mysql() {
    check_all("mysql", "tca", 164);
}

#[test]
fn tca_creates_the_recorded_fields_on_postgres() {
    check_all("postgres", "tca", 164);
}
