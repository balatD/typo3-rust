//! Replays the page properties and the status module with the fields of EXT:seo, recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/seo/oracle/SeoBackendOracleTest.php`.

#[path = "../../backend/tests/common/mod.rs"]
mod common;
#[path = "../../backend/tests/common/module_requests.rs"]
mod module_requests;
#[path = "../../extbase/tests/uploads/mod.rs"]
mod uploads;

#[test]
fn replays_recorded_requests() {
    module_requests::replay("backend.json", &|_, _| {});
}
