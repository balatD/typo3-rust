//! Replays the download of records recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/RecordDownloadOracleTest.php`.

mod common;
#[path = "common/module_requests.rs"]
mod module_requests;
#[path = "../../extbase/tests/uploads/mod.rs"]
mod uploads;

#[test]
fn replays_recorded_requests() {
    module_requests::replay("record-download.json", &|_, _| {});
}
