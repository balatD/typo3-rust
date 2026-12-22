//! Replays the requests of a backend module with Extbase controllers recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/BackendExtbaseOracleTest.php`.

mod common;
#[path = "common/module_requests.rs"]
mod module_requests;
#[path = "../../extbase/tests/oracle_extension/mod.rs"]
mod oracle_extension;

use typo3_frontend::Instance;

fn prepare(environment: &serde_json::Value, instance: &mut Instance) {
    let extensions = oracle_extension::extensions();
    instance.set_extbase(typo3_backend::snapshot::extbase(environment, extensions));
}

#[test]
fn replays_recorded_requests() {
    // f:form needs the trusted properties of the property mapping
    let pending = ["admin form", "editor form"];
    module_requests::replay("backend-extbase.json", &pending, &prepare);
}

#[test]
fn refuses_files_for_modules() {
    let fixture = module_requests::fixture("backend-extbase.json");
    let mut scenario = fixture["scenarios"]["admin"].clone();
    scenario["steps"][3]["uploadedFiles"] = serde_json::json!(["file"]);
    let differences =
        module_requests::run_scenario(&fixture["environment"], "admin", &scenario, 4, &prepare);
    assert!(
        differences[0].contains("file uploads in Extbase requests"),
        "{differences:?}"
    );
}
