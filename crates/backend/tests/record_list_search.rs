//! Replays the search of the List module with words of digits, recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/RecordListSearchOracleTest.php`.

mod common;
#[path = "common/module_requests.rs"]
mod module_requests;
#[path = "../../extbase/tests/uploads/mod.rs"]
mod uploads;

#[test]
fn replays_recorded_requests() {
    module_requests::replay("record-list-search.json", &|_, _| {});
}
