//! Replays the record forms of users, groups and file mounts recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/UserRecordsOracleTest.php`.

mod common;
#[path = "common/module_requests.rs"]
mod module_requests;
#[path = "../../extbase/tests/uploads/mod.rs"]
mod uploads;

#[test]
fn replays_recorded_requests() {
    module_requests::replay("user-records.json", &|_, _| {});
}
