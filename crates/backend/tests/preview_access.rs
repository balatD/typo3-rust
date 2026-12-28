//! Replays the links to pages with frontend groups and times, and the pages behind them, recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/PreviewAccessOracleTest.php`.

mod common;
#[path = "common/module_requests.rs"]
mod module_requests;
#[path = "../../extbase/tests/uploads/mod.rs"]
mod uploads;

#[test]
fn replays_previews_of_restricted_pages() {
    module_requests::replay("preview-access.json", &|_, _| {});
}
