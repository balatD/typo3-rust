//! Replays the frontend responses recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/frontend/oracle/ContentRenderingOracleTest.php`
//! (a site with the `typo3/fluid-styled-content` set, a PAGEVIEW sitepackage, menus,
//! typolinks and content elements of all types without images) and requires the identical
//! response: status, headers and body byte for byte.

mod common;

use common::{actual_headers, first_difference, normalize, recorded_headers, run};
use tempfile::TempDir;

#[test]
fn renders_recorded_content() {
    let fixture = common::fixture("content-rendering.json");
    replay(&fixture);
    for recording in common::server_recordings("content-rendering.json", &fixture) {
        replay(&recording);
    }
}

fn replay(fixture: &serde_json::Value) {
    let environment = &fixture["environment"];
    let scenarios = fixture["scenarios"].as_object().expect("scenarios");
    let only = std::env::var("SCENARIO").ok();
    let mut failures = Vec::new();
    let mut count = 0;
    for (name, scenario) in scenarios {
        if only.as_deref().is_some_and(|only| only != name) {
            continue;
        }
        count += 1;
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
            if let Ok(path) = std::env::var("DUMP_BODY") {
                std::fs::write(format!("{path}/{name}.expected.html"), &expected_body).unwrap();
                std::fs::write(format!("{path}/{name}.actual.html"), &actual_body).unwrap();
            }
            failures.push(format!(
                "{name}: body differs at {}",
                first_difference(&expected_body, &actual_body)
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{}{} differences in {count} scenarios:\n{}",
        environment["server"]
            .as_str()
            .map_or_else(String::new, |server| format!("on {server}: ")),
        failures.len(),
        failures.join("\n")
    );
}
