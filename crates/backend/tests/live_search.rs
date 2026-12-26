//! Replays the live search, recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/LiveSearchOracleTest.php`, and
//! listeners of an extension for it, by `LiveSearchListenersOracleTest.php`.

mod common;
#[path = "common/module_requests.rs"]
mod module_requests;
#[path = "common/search_listeners.rs"]
mod search_listeners;
#[path = "../../extbase/tests/uploads/mod.rs"]
mod uploads;

#[test]
fn replays_recorded_requests() {
    module_requests::replay("live-search.json", &|_, _| {});
}

#[test]
fn replays_recorded_requests_with_listeners() {
    module_requests::replay("live-search-listeners.json", &|environment, instance| {
        let extension = search_listeners::extension();
        instance.set_extbase(typo3_backend::snapshot::extbase(environment, [extension]));
    });
}
