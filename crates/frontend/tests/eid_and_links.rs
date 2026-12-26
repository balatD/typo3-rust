//! Replays the requests recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/frontend/oracle/EidAndLinksOracleTest.php`:
//! the eID scripts `tx_cms_showpic` and `dumpFile` with valid, rejected and tampered requests,
//! and pages with record links, link options and file dump URLs. Status, headers and body, the
//! image processing command lines, the changed tables and the new files must be identical.

mod common;

use std::collections::BTreeMap;
use std::path::Path;

use common::{actual_headers, fake_executions, first_difference, instance, recorded_headers};
use md5::{Digest, Md5};
use regex::Regex;
use serde_json::{Map, Value as Json};
use tempfile::TempDir;
use typo3_frontend::{Application, Error, RequestGlobals, ServerRequest};
use typo3_php::base64::base64_decode;

/// The modification time of the recorded files; files processed during the request are newer.
const LAST_MODIFIED: &str = "Wed, 04 Dec 2024 08:13:20 GMT";

fn hide_processing_time(headers: &mut [(String, Vec<String>)]) {
    for (name, values) in headers {
        if name == "Last-Modified" && values[0] != LAST_MODIFIED {
            values[0] = "<processed>".into();
        }
    }
}

fn table(connection: &typo3_database::Connection, table: &str) -> Vec<Map<String, Json>> {
    let tca = typo3_core::Tca::new(Map::new());
    let mut query = typo3_database::QueryBuilder::new(
        connection,
        &tca,
        typo3_database::Restrictions::default(),
    );
    query.select(&["*"]).from(table, None);
    query
        .fetch_all()
        .expect("table")
        .into_iter()
        .map(|row| {
            row.into_iter()
                .map(|(column, value)| {
                    let value = match value {
                        typo3_database::Value::Null => Json::Null,
                        typo3_database::Value::Int(i) => i.into(),
                        typo3_database::Value::Float(f) => f.into(),
                        typo3_database::Value::Text(s) => s.into(),
                        typo3_database::Value::Bool(b) => Json::Bool(b),
                        typo3_database::Value::Blob(b) => {
                            String::from_utf8(b).expect("text").into()
                        }
                    };
                    (column, value)
                })
                .collect()
        })
        .collect()
}

fn files(directory: &Path, path: &str, found: &mut BTreeMap<String, String>) {
    for entry in std::fs::read_dir(directory.join(path)).expect("storage") {
        let entry = entry.unwrap();
        let name = format!("{path}/{}", entry.file_name().to_string_lossy());
        if entry.path().is_dir() {
            files(directory, &name, found);
        } else {
            let hash: String = Md5::digest(std::fs::read(entry.path()).unwrap())
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect();
            found.insert(name, hash);
        }
    }
}

fn differences(environment: &Json, scenario: &Json) -> Vec<String> {
    let directory = TempDir::new().unwrap();
    let instance = instance(environment, scenario, directory.path());
    let expected_body = base64_decode(
        scenario["response"]["body"]
            .as_str()
            .unwrap_or_default()
            .as_bytes(),
    );
    let globals = RequestGlobals {
        sim_access_time: scenario["simAccessTime"].as_i64().unwrap(),
        ..RequestGlobals::at(
            scenario["execTime"].as_i64().unwrap(),
            common::request_id(&String::from_utf8_lossy(&expected_body)),
        )
    };
    let mut request = ServerRequest::get(scenario["url"].as_str().unwrap()).expect("URL");
    if let Some(body) = scenario["body"].as_object() {
        let mut parsed = typo3_site::Array::new();
        for (name, value) in body {
            parsed.insert(
                name.as_str(),
                typo3_site::Value::from(value.as_str().unwrap()),
            );
        }
        request.parsed_body = Some(parsed);
    }
    let expected = &scenario["response"];
    let mut differences = Vec::new();
    match Application::new(&instance).handle(request, globals) {
        Err(Error::Exception { code, .. }) if expected["exception"].as_u64() == Some(code) => {}
        Err(error) => return vec![format!("{error} instead of {expected}")],
        Ok(_) if expected["exception"].is_number() => {
            return vec![format!("a response instead of {expected}")];
        }
        Ok(response) => {
            if i64::from(response.status) != expected["status"].as_i64().unwrap() {
                differences.push(format!(
                    "status {} instead of {}",
                    response.status, expected["status"]
                ));
            }
            let mut expected_headers = recorded_headers(expected);
            let mut headers = actual_headers(&response);
            hide_processing_time(&mut expected_headers);
            hide_processing_time(&mut headers);
            if headers != expected_headers {
                differences.push(format!(
                    "headers {headers:?} instead of {expected_headers:?}"
                ));
            }
            let body = match &response.file {
                Some(file) => std::fs::read(file).expect("streamed file"),
                None => response.body.into_bytes(),
            };
            if body != expected_body {
                differences.push(format!(
                    "body differs at {}",
                    first_difference(
                        &String::from_utf8_lossy(&expected_body).replace("<li", "\n<li"),
                        &String::from_utf8_lossy(&body).replace("<li", "\n<li"),
                    )
                ));
            }
        }
    }

    // A hash of the absolute path and uniqid()
    let unique_id = Regex::new(r"[0-9a-f]{32}\.[0-9a-f]{14}\.[0-9]{8}\.tmp").unwrap();
    let command = |argv: Vec<String>| {
        unique_id
            .replace(&argv.join(" "), "<temporary>")
            .into_owned()
    };
    let expected_executions: Vec<String> = scenario["executions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|execution| {
            command(
                execution["argv"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(common::string)
                    .collect(),
            )
        })
        .collect();
    let executions: Vec<String> = fake_executions(directory.path())
        .into_iter()
        .map(command)
        .collect();
    if executions != expected_executions {
        differences.push(format!(
            "executions {executions:#?} instead of {expected_executions:#?}"
        ));
    }
    let before = scenario["database"].as_object().unwrap();
    let changes = scenario["changes"].as_object().unwrap();
    for name in before.keys().chain(changes.keys()) {
        let expected = changes.get(name).unwrap_or_else(|| &before[name]);
        let actual = Json::from(table(&instance.connection, name));
        if &actual != expected {
            differences.push(format!("table {name}: {actual} instead of {expected}"));
        }
    }
    let mut actual = BTreeMap::new();
    for storage in ["fileadmin", "private"] {
        files(directory.path(), storage, &mut actual);
    }
    actual.retain(|name, _| scenario["files"].get(name).is_none());
    let expected: BTreeMap<String, String> = scenario["newFiles"]
        .as_object()
        .map(|files| {
            files
                .iter()
                .map(|(name, content)| (name.clone(), common::string(content)))
                .collect()
        })
        .unwrap_or_default();
    if actual != expected {
        differences.push(format!(
            "new files {:?} instead of {:?}",
            actual.keys(),
            expected.keys()
        ));
    }
    differences
}

#[test]
fn answers_recorded_requests() {
    let fixture = common::fixture("eid-and-links.json");
    let scenarios = fixture["scenarios"].as_object().expect("scenarios");
    let only = std::env::var("SCENARIO").ok();
    let mut failures = Vec::new();
    for (name, scenario) in scenarios {
        if only.as_deref().is_some_and(|only| only != name) {
            continue;
        }
        for difference in differences(&fixture["environment"], scenario) {
            failures.push(format!("{name}: {difference}"));
        }
    }
    assert!(
        failures.is_empty(),
        "{} differences in {} scenarios:\n{}",
        failures.len(),
        scenarios.len(),
        failures.join("\n")
    );
}
