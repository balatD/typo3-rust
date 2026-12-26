//! Replays listeners for Content Security Policies and downloads of records, recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/PolicyListenersOracleTest.php`,
//! with the same listeners in Rust.

mod common;
#[path = "common/module_requests.rs"]
mod module_requests;
#[path = "common/search_listeners.rs"]
mod search_listeners;
#[path = "../../extbase/tests/uploads/mod.rs"]
mod uploads;

#[test]
fn replays_recorded_requests() {
    module_requests::replay("policy-listeners.json", &|environment, instance| {
        let extension = search_listeners::extension();
        instance.set_extbase(typo3_backend::snapshot::extbase(environment, [extension]));
    });
}
