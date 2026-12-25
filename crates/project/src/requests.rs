//! The tests of extensions in `tests/requests.yaml`: requests to a copy of the instance that has
//! the records of the test. They need neither Rust code nor Cargo.

use std::path::Path;

use typo3_configuration::{Array, Value};
use typo3_database::{Connection, Value as DbValue};
use typo3_server::testing::TestInstance;

use crate::Notes;
use crate::files::failed;
use crate::project::{Project, read};

pub const FILE: &str = "tests/requests.yaml";

/// Runs the requests of all extensions; `None` if there are none.
pub fn run(project: &Project, notes: Notes<'_>) -> Result<Option<usize>, String> {
    let mut count = 0;
    let mut errors = Vec::new();
    for package in &project.packages {
        let path = package.directory.join(FILE);
        if !path.is_file() {
            continue;
        }
        for test in tests(&path)? {
            count += 1;
            let name = text(&test, "name");
            match check(project, &test) {
                Ok(()) => notes(&format!("{}: {name} ... ok", package.key)),
                Err(error) => {
                    notes(&format!("{}: {name} ... FAILED", package.key));
                    errors.push(format!("{}: {name}: {error}", path.display()));
                }
            }
        }
    }
    match errors.is_empty() {
        true => Ok((count > 0).then_some(count)),
        false => Err(errors.join("\n")),
    }
}

fn tests(path: &Path) -> Result<Vec<Array>, String> {
    let known = ["name", "records", "get", "status", "contains", "excludes"];
    let value = typo3_site::yaml::parse(&read(path)?, false)
        .map_err(|error| failed(path)(std::io::Error::other(error.message)))?;
    let Value::Array(list) = value else {
        return Err(format!("{}: expected a list of requests", path.display()));
    };
    list.values()
        .map(|test| {
            let test = test.as_array().filter(|test| {
                let is_known = |key: String| known.contains(&key.as_str());
                test.keys().all(|key| is_known(key.to_php_string()))
                    && !text(test, "get").is_empty()
            });
            test.cloned().ok_or_else(|| {
                format!(
                    "{}: a request has get and optionally {}",
                    path.display(),
                    known.join(", ")
                )
            })
        })
        .collect()
}

fn text(test: &Array, name: &str) -> String {
    test.get(name).map(Value::to_php_string).unwrap_or_default()
}

fn list(test: &Array, name: &str) -> Vec<String> {
    let list = test.get(name).and_then(Value::as_array);
    list.into_iter()
        .flat_map(|list| list.values().map(Value::to_php_string))
        .collect()
}

fn check(project: &Project, test: &Array) -> Result<(), String> {
    let instance = TestInstance::boot_copy(&project.config(), |database| {
        let tables = test.get("records").and_then(Value::as_array);
        for (table, records) in tables.into_iter().flat_map(Array::iter) {
            replace(database, &table.to_php_string(), records)?;
        }
        Ok(())
    })
    .map_err(|error| error.to_string())?;
    let response = instance.get(&text(test, "get"));
    let status = match test.get("status") {
        Some(status) => status.to_php_string(),
        None => "200".into(),
    };
    let mut errors = Vec::new();
    if response.status.to_string() != status {
        errors.push(format!("status {} instead of {status}", response.status));
    }
    for part in list(test, "contains") {
        if !response.body.contains(&part) {
            errors.push(format!("the page does not contain \"{part}\""));
        }
    }
    for part in list(test, "excludes") {
        if response.body.contains(&part) {
            errors.push(format!("the page contains \"{part}\""));
        }
    }
    match errors.is_empty() {
        true => Ok(()),
        false => {
            let lines = response.body.lines().filter(|line| !line.trim().is_empty());
            let body: Vec<&str> = lines.collect();
            Err(format!("{}\n{}", errors.join(", "), body.join("\n")))
        }
    }
}

/// Gives a table exactly these records.
fn replace(
    database: &Connection,
    table: &str,
    records: &Value,
) -> Result<(), typo3_database::Error> {
    database.execute_batch(&format!("DELETE FROM {}", database.quote_identifier(table)))?;
    for record in records.as_array().into_iter().flat_map(Array::values) {
        let row = record
            .as_array()
            .into_iter()
            .flat_map(Array::iter)
            .map(|(column, value)| {
                let value = match value {
                    Value::Null => DbValue::Null,
                    Value::Int(value) => DbValue::Int(*value),
                    Value::Bool(value) => DbValue::Int((*value).into()),
                    value => DbValue::from(value.to_php_string().as_str()),
                };
                (column.to_php_string(), value)
            })
            .collect();
        database.insert(table, &row)?;
    }
    Ok(())
}
