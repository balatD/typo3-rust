//! Replays what the listeners of an extension do to logins, second steps, password resets and mails,
//! recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/LoginListenersOracleTest.php`,
//! with the same listeners in Rust.

mod common;
#[path = "common/listeners_extension.rs"]
mod listeners_extension;
#[path = "common/module_requests.rs"]
mod module_requests;
#[path = "../../extbase/tests/uploads/mod.rs"]
mod uploads;

#[test]
fn replays_recorded_requests() {
    module_requests::replay("login-listeners.json", &|environment, instance| {
        let log = instance
            .environment
            .real_path("/instance/typo3temp/var/log");
        std::fs::create_dir_all(log).unwrap();
        let extension = listeners_extension::extension();
        instance.set_extbase(typo3_backend::snapshot::extbase(environment, [extension]));
    });
}
