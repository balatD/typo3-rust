//! Replays the requests of the Page and List module recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/BackendModulesOracleTest.php`
//! (module content, record context menus, column selector, clipboard panel) through the Rust
//! entry point.

mod common;
#[path = "common/module_requests.rs"]
mod module_requests;
#[path = "../../extbase/tests/uploads/mod.rs"]
mod uploads;

#[test]
fn replays_recorded_requests() {
    module_requests::replay("backend-modules.json", &|_, _| {});
}
