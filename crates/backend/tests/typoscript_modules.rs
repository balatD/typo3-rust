//! Replays the requests of the TypoScript modules recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/TypoScriptModulesOracleTest.php`:
//! EXT:tstemplate, the page TSconfig modules and the frontend after changes.

mod common;
#[path = "common/module_requests.rs"]
mod module_requests;
#[path = "../../extbase/tests/uploads/mod.rs"]
mod uploads;

#[test]
fn replays_recorded_requests() {
    module_requests::replay("typoscript-modules.json", &|_, _| {});
}
