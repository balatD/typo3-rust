//! Replays the modules of EXT:beuser and the switches between users recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/beuser/oracle/BeuserOracleTest.php`,
//! `SwitchUserOracleTest.php` and `BeuserDebugOracleTest.php`.

#[path = "../../backend/tests/common/mod.rs"]
mod common;
#[path = "../../backend/tests/common/module_requests.rs"]
mod module_requests;
#[path = "../../extbase/tests/uploads/mod.rs"]
mod uploads;

use typo3_frontend::Instance;

fn prepare(environment: &serde_json::Value, instance: &mut Instance) {
    let extensions = [typo3_beuser::extension()];
    instance.set_extbase(typo3_backend::snapshot::extbase(environment, extensions));
}

#[test]
fn replays_recorded_requests() {
    module_requests::replay("beuser.json", &prepare);
}

#[test]
fn replays_switches_between_users() {
    module_requests::replay("switch-user.json", &prepare);
}

#[test]
fn replays_requests_with_debug_information() {
    module_requests::replay("beuser-debug.json", &prepare);
}

#[test]
fn replays_password_resets_of_other_users() {
    module_requests::replay("initiate-password-reset.json", &|environment, instance| {
        let log = instance
            .environment
            .real_path("/instance/typo3temp/var/log");
        std::fs::create_dir_all(log).unwrap();
        prepare(environment, instance);
    });
}
