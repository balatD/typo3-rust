//! Replays the requests to the backend routes of an extension recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/BackendAccessOracleTest.php`,
//! with the targets of the routes in Rust.

#[path = "common/access_extension.rs"]
mod access_extension;
mod common;
#[path = "common/module_requests.rs"]
mod module_requests;
#[path = "../../extbase/tests/uploads/mod.rs"]
mod uploads;

use serde_json::Value as Json;
use typo3_frontend::Instance;

fn prepare(environment: &Json, instance: &mut Instance) {
    let extensions = [access_extension::extension()];
    instance.set_extbase(typo3_backend::snapshot::extbase(environment, extensions));
}

#[test]
fn replays_recorded_requests() {
    module_requests::replay("backend-access.json", &prepare);
}

/// The differences of a scenario when something is missing.
fn differences(change: &dyn Fn(&mut Json), prepare: module_requests::Prepare<'_>) -> String {
    let mut recording = module_requests::fixture("backend-access.json");
    change(&mut recording);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        module_requests::replay_recording(&recording, prepare);
    }));
    *result.unwrap_err().downcast::<String>().unwrap()
}

fn only(recording: &mut Json, scenario: &str) {
    let scenarios = recording["scenarios"].as_object_mut().unwrap();
    scenarios.retain(|name, _| name == scenario);
}

#[test]
fn a_target_without_handler_is_named() {
    let differences = differences(
        &|recording| only(recording, "without login"),
        &|environment, instance| {
            instance.set_extbase(typo3_backend::snapshot::extbase(environment, []));
        },
    );
    assert!(differences.starts_with("1 differences"), "{differences}");
    assert!(
        differences.ends_with(
            "/typo3/install.php: not supported by the Rust port: \
             backend route target TYPO3\\CMS\\RustOracleAccess\\PageController::infoAction"
        ),
        "{differences}"
    );
}

/// Upstream runs the target, as every token is valid without user and this path needs none.
#[test]
fn a_route_that_is_not_public_needs_a_user_on_every_path() {
    let differences = differences(
        &|recording| {
            only(recording, "without login");
            let route = &mut recording["environment"]["routes"]["access_no_login"];
            route["options"]["access"] = Json::Null;
            let steps = &mut recording["scenarios"]["without login"]["steps"];
            let url = "https://localhost/typo3/install.php?token=dummyToken";
            steps[4]["request"]["template"]["url"] = url.into();
        },
        &prepare,
    );
    assert!(
        differences.contains("install.php?token=dummyToken: status 401 instead of 200"),
        "{differences}"
    );
}
