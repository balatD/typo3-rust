//! Replays the user settings recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/UserSettingsOracleTest.php`.

mod common;
#[path = "common/module_requests.rs"]
mod module_requests;
#[path = "../../extbase/tests/uploads/mod.rs"]
mod uploads;

#[test]
fn replays_recorded_requests() {
    module_requests::replay("user-settings.json", &|_, _| {});
}
