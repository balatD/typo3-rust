//! Replays complete frontend requests recorded on a real instance by
//! `Build/Scripts/rustFunctionalOracle.sh crates/frontend/oracle/PageRenderingOracleTest.php`
//! through the Rust request pipeline and requires the identical response: status, headers
//! and body byte for byte.
//!
//! Files written to `typo3temp/` carry the time they were written as version suffix
//! (`?1796896224`), which the comparison normalizes; the fixture extension's files get the
//! modification time the oracle gave them.

mod common;

use std::time::UNIX_EPOCH;

use common::{
    actual_headers, first_difference, instance, normalize, recorded_headers, run, string,
};
use regex::Regex;
use serde_json::Value as Json;
use tempfile::TempDir;
use typo3_frontend::Application;

fn fixture() -> Json {
    common::fixture("page-rendering.json")
}

fn touch_fixture_files(mtime: u64) {
    common::touch_fixture_files("rust_oracle_page", mtime);
}

#[test]
fn middleware_stack_matches_upstream_order() {
    let fixture = fixture();
    let environment = &fixture["environment"];
    let scenario = &fixture["scenarios"]["hello world"];
    let directory = TempDir::new().unwrap();
    let instance = instance(environment, scenario, directory.path());
    let mut recorded: Vec<String> = environment["middlewares"]
        .as_array()
        .expect("middlewares")
        .iter()
        .map(string)
        .collect();
    recorded.reverse();
    assert_eq!(Application::new(&instance).middlewares(), recorded);
}

#[test]
fn renders_recorded_responses() {
    let fixture = fixture();
    let environment = &fixture["environment"];
    touch_fixture_files(environment["mtime"].as_u64().expect("mtime"));
    let scenarios = fixture["scenarios"].as_object().expect("scenarios");
    let mut failures = Vec::new();
    for (name, scenario) in scenarios {
        let directory = TempDir::new().unwrap();
        let expected = &scenario["response"];
        let response = match run(environment, scenario, directory.path()) {
            Ok(response) => response,
            Err(error) => {
                failures.push(format!("{name}: {error}"));
                continue;
            }
        };
        if i64::from(response.status) != expected["status"].as_i64().unwrap() {
            failures.push(format!(
                "{name}: status {} instead of {}",
                response.status, expected["status"]
            ));
        }
        let expected_headers = recorded_headers(expected);
        if actual_headers(&response) != expected_headers {
            failures.push(format!(
                "{name}: headers {:?} instead of {expected_headers:?}",
                actual_headers(&response)
            ));
        }
        let expected_body = normalize(expected["body"].as_str().unwrap());
        let actual_body = normalize(&response.body);
        if actual_body != expected_body {
            failures.push(format!(
                "{name}: body differs at {}",
                first_difference(&expected_body, &actual_body)
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} scenarios differ:\n{}",
        failures.len(),
        scenarios.len(),
        failures.join("\n")
    );
}

/// The version suffix of a written `typo3temp/` file is its modification time.
#[test]
fn temporary_files_carry_their_modification_time() {
    let fixture = fixture();
    let environment = &fixture["environment"];
    touch_fixture_files(environment["mtime"].as_u64().expect("mtime"));
    let scenario = &fixture["scenarios"]["full root"];
    let directory = TempDir::new().unwrap();
    let response = run(environment, scenario, directory.path()).expect("renders");
    let found = Regex::new(r"/(typo3temp/assets/css/[0-9a-f]{32}\.css)\?([0-9]+)")
        .unwrap()
        .captures(&response.body)
        .expect("a written stylesheet");
    let modified = std::fs::metadata(directory.path().join(&found[1]))
        .expect("the stylesheet was written")
        .modified()
        .unwrap()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    assert_eq!(found[2].parse::<u64>().unwrap(), modified);
}
