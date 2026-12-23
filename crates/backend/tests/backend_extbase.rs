//! Replays the requests of a backend module with Extbase controllers recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/BackendExtbaseOracleTest.php`.

mod common;
#[path = "common/module_requests.rs"]
mod module_requests;
#[path = "../../extbase/tests/oracle_extension/mod.rs"]
mod oracle_extension;
#[path = "../../extbase/tests/uploads/mod.rs"]
mod uploads;

use typo3_frontend::Instance;

fn prepare(environment: &serde_json::Value, instance: &mut Instance) {
    let extensions = oracle_extension::extensions();
    instance.set_extbase(typo3_backend::snapshot::extbase(environment, extensions));
}

#[test]
fn replays_recorded_requests() {
    module_requests::replay("backend-extbase.json", &prepare);
}
