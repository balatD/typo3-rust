//! Replays the search in relations, sorted pages and generated passwords recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/RecordToolsOracleTest.php`.

mod common;
#[path = "common/module_requests.rs"]
mod module_requests;
#[path = "../../extbase/tests/uploads/mod.rs"]
mod uploads;

#[test]
fn replays_recorded_requests() {
    module_requests::replay("record-tools.json", &|_, _| {});
}
