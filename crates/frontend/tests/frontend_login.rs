//! Replays the request sequences recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/frontend/oracle/FrontendLoginOracleTest.php`
//! (and its variant `FrontendLoginStorageOracleTest.php` with EXT:felogin): login, logout,
//! sessions, access restricted content and the page cache of one or more browsers. Responses
//! have to be identical byte for byte, and so the sessions, users, logs and page cache entries
//! after every request. Random values (JWTs, nonces, session ids, password hashes) are numbered
//! by first appearance on both sides; request id and clock come from the recording.

mod common;
#[path = "common/sequence.rs"]
mod sequence;
#[path = "../../extbase/tests/uploads/mod.rs"]
mod uploads;

use sequence::{run_scenario, user_functions};

fn replay(name: &str) {
    let fixture = common::fixture(name);
    let mut failures: Vec<String> = differences(&fixture).into_iter().collect();
    for recording in common::server_recordings(name, &fixture) {
        failures.extend(differences(&recording));
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

/// What differs in the replay of a recording, as the message of the failure.
fn differences(fixture: &serde_json::Value) -> Option<String> {
    let filter = std::env::var("SCENARIO").unwrap_or_default();
    let scenarios: Vec<_> = fixture["scenarios"]
        .as_object()
        .unwrap()
        .iter()
        .filter(|(name, _)| name.contains(&filter))
        .collect();
    let mut failures = Vec::new();
    let mut failed = 0;
    for (name, scenario) in &scenarios {
        let differences = run_scenario(&fixture["environment"], name, scenario, &|instance| {
            instance.set_user_functions(user_functions());
        });
        failed += usize::from(!differences.is_empty());
        failures.extend(differences);
    }
    if failures.is_empty() {
        return None;
    }
    let server = fixture["environment"]["server"].as_str();
    Some(format!(
        "{}{failed} of {} scenarios differ:\n{}",
        server.map_or_else(String::new, |server| format!("on {server}: ")),
        scenarios.len(),
        failures.join("\n\n")
    ))
}

#[test]
fn replays_logins_sessions_and_the_page_cache() {
    replay("frontend-login.json");
}

#[test]
fn replays_logins_with_storage_pages_of_felogin() {
    replay("frontend-login-storage.json");
}
