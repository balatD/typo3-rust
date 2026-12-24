//! Replays step-up authentication recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/SudoModeOracleTest.php`.

mod common;
#[path = "common/module_requests.rs"]
mod module_requests;
#[path = "../../extbase/tests/uploads/mod.rs"]
mod uploads;

#[test]
fn replays_recorded_requests() {
    module_requests::replay("sudo-mode.json", &|_, _| {});
}
