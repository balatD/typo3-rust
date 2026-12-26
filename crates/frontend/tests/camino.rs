//! Replays the requests recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/frontend/oracle/CaminoOracleTest.php`: the
//! distribution of EXT:theme_camino with all site settings, translations, additional pages for
//! every option of its templates and the instances of the theme's own tests. Status, headers,
//! body and the image processing command lines must be identical.

mod common;

use common::{
    actual_headers, fake_executions, first_difference, instance, normalize, recorded_headers,
};
use regex::Regex;
use serde_json::Value as Json;
use tempfile::TempDir;
use typo3_database::{Connection, Value};
use typo3_frontend::{Application, Error, Instance, RequestGlobals, ServerRequest};

/// Command lines with a placeholder for the hash of the absolute path and `uniqid()`.
fn commands(arguments: impl IntoIterator<Item = Vec<String>>) -> Vec<String> {
    let unique_id = Regex::new(r"[0-9a-f]{32}\.[0-9a-f]{14}\.[0-9]{8}\.tmp").unwrap();
    arguments
        .into_iter()
        .map(|argv| {
            unique_id
                .replace(&argv.join(" "), "<temporary>")
                .into_owned()
        })
        .collect()
}

/// The rows of `sys_file_processedfile` without their numbers and times.
fn processed_files(connection: &Connection) -> Vec<Json> {
    let rows = connection
        .fetch_all("SELECT * FROM sys_file_processedfile", &[])
        .expect("table");
    rows.into_iter()
        .map(|row| {
            row.into_iter()
                .filter(|(column, _)| !["uid", "tstamp", "crdate"].contains(&column.as_str()))
                .map(|(column, value)| {
                    let value = match value {
                        Value::Null => Json::Null,
                        Value::Int(i) => i.into(),
                        Value::Float(f) => f.into(),
                        Value::Text(s) => s.into(),
                        Value::Bool(b) => Json::Bool(b),
                        Value::Blob(b) => String::from_utf8(b).expect("text").into(),
                    };
                    (column, value)
                })
                .collect()
        })
        .collect()
}

fn differences(instance: &Instance, recorded: &Json) -> Vec<String> {
    let expected = &recorded["response"];
    let body = expected["body"].as_str().unwrap_or_default();
    let globals = RequestGlobals {
        sim_access_time: recorded["simAccessTime"].as_i64().unwrap(),
        ..RequestGlobals::at(
            recorded["execTime"].as_i64().unwrap(),
            common::request_id(body),
        )
    };
    let request = ServerRequest::get(recorded["url"].as_str().unwrap()).expect("URL");
    let response = match Application::new(instance).handle(request, globals) {
        Err(Error::Exception { code, .. }) if expected["exception"].as_u64() == Some(code) => {
            return Vec::new();
        }
        Err(error) if expected["exception"].is_number() => {
            return vec![format!("{error} instead of {expected}")];
        }
        Err(error) => return vec![error.to_string()],
        Ok(_) if expected["exception"].is_number() => {
            return vec![format!("a response instead of {expected}")];
        }
        Ok(response) => response,
    };
    let mut differences = Vec::new();
    if i64::from(response.status) != expected["status"].as_i64().unwrap() {
        differences.push(format!(
            "status {} instead of {}",
            response.status, expected["status"]
        ));
    }
    if actual_headers(&response) != recorded_headers(expected) {
        differences.push(format!(
            "headers {:?} instead of {:?}",
            actual_headers(&response),
            recorded_headers(expected)
        ));
    }
    let (expected, actual) = (normalize(body), normalize(&response.body));
    if actual != expected {
        differences.push(format!(
            "body differs at {}",
            first_difference(&expected, &actual)
        ));
    }
    differences
}

#[test]
fn renders_the_theme_camino() {
    let fixture = common::fixture("camino.json");
    let scenarios = fixture["scenarios"].as_object().expect("scenarios");
    let only = std::env::var("SCENARIO").ok();
    let mut failures = Vec::new();
    let mut count = 0;
    for (name, scenario) in scenarios {
        if only.as_deref().is_some_and(|only| only != name) {
            continue;
        }
        let mut scenario = scenario.clone();
        let mut executions = Vec::new();
        for request in scenario["requests"].as_array_mut().unwrap() {
            for execution in request["executions"].as_array_mut().unwrap() {
                if let Some(hash) = execution["output"].as_str() {
                    execution["output"] = fixture["outputs"][hash].clone();
                }
                executions.push(execution.clone());
            }
        }
        scenario["executions"] = executions.into();
        scenario["execTime"] = scenario["requests"][0]["execTime"].clone();
        let directory = TempDir::new().unwrap();
        let instance = instance(&fixture["environment"], &scenario, directory.path());
        for request in scenario["requests"].as_array().unwrap() {
            count += 1;
            for difference in differences(&instance, request) {
                failures.push(format!("{name} {}: {difference}", request["url"]));
            }
        }
        let processed = processed_files(&instance.connection);
        if Json::from(processed.clone()) != scenario["processed"] {
            failures.push(format!(
                "{name}: processed files {processed:#?} instead of {:#}",
                scenario["processed"]
            ));
        }
        let expected = commands(scenario["executions"].as_array().unwrap().iter().map(|e| {
            let argv = e["argv"].as_array().unwrap();
            argv.iter().map(common::string).collect()
        }));
        let actual = commands(fake_executions(directory.path()));
        if actual != expected {
            failures.push(format!(
                "{name}: {} instead of {} executions, {}",
                actual.len(),
                expected.len(),
                first_difference(&expected.join("\n"), &actual.join("\n"))
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} differences in {count} requests:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
