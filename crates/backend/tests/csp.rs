//! Replays the Content Security Policies, the reports of violations and their module recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/CspOracleTest.php`, and tests the
//! limits only the Rust server has.

mod common;
#[path = "common/module_requests.rs"]
mod module_requests;
#[path = "../../extbase/tests/uploads/mod.rs"]
mod uploads;

use serde_json::{Value as Json, json};

#[test]
fn replays_recorded_requests() {
    module_requests::replay("csp.json", &|_, _| {});
}

/// The status for the last of many reports, which `change` changes.
fn status(endpoint: &str, count: usize, change: impl Fn(&mut Json)) -> u16 {
    let mut fixture = module_requests::fixture("csp.json");
    let steps = fixture["scenarios"][endpoint]["steps"]
        .as_array_mut()
        .unwrap();
    let mut report = steps[1].clone();
    report["request"]["compare"] = false.into();
    steps.truncate(1);
    steps.extend(vec![report; count]);
    change(&mut steps.last_mut().unwrap()["request"]);
    module_requests::last_response(&fixture, endpoint).status
}

#[test]
fn limits_of_the_reporting_endpoint() {
    for endpoint in ["endpoint of the backend", "endpoint of the frontend"] {
        assert_eq!(status(endpoint, 100, |_| {}), 201);
        assert_eq!(status(endpoint, 101, |_| {}), 429);
        let other_address = |request: &mut Json| {
            request["server"] = json!({"REMOTE_ADDR": "198.51.100.1"});
        };
        assert_eq!(status(endpoint, 101, other_address), 201);
        for (size, expected) in [(65536 - 2, 201), (65536 - 1, 413)] {
            let sized = |request: &mut Json| {
                request["rawBody"] = format!("\"{}\"", "a".repeat(size)).into();
            };
            assert_eq!(status(endpoint, 1, sized), expected, "{size}");
        }
        for (count, expected) in [(49_999, 201), (50_000, 429)] {
            let stored = |request: &mut Json| {
                request["sql"] = json!([format!(
                    "WITH RECURSIVE numbers(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM numbers WHERE n < {count})
                    INSERT INTO sys_http_report (uuid, created, changed, type, scope, request_time, summary) SELECT n, 1, 1, 'csp-report', 'backend', 1, 'a' FROM numbers"
                )]);
            };
            assert_eq!(status(endpoint, 1, stored), expected, "{count}");
        }
    }
}
