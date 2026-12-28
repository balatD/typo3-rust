//! Replays the backend in time zones that change their clocks, recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/belog/oracle/TimeZoneOracleTest.php`.

#[path = "../../backend/tests/common/mod.rs"]
mod common;
#[path = "../../backend/tests/common/module_requests.rs"]
mod module_requests;
#[path = "../../extbase/tests/uploads/mod.rs"]
mod uploads;

use typo3_frontend::Instance;

fn prepare(environment: &serde_json::Value, instance: &mut Instance) {
    let extensions = [typo3_belog::extension()];
    instance.set_extbase(typo3_backend::snapshot::extbase(environment, extensions));
}

#[test]
fn replays_recorded_requests() {
    module_requests::replay("time-zones.json", &prepare);
}
