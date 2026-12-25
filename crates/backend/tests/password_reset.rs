//! Replays password resets and the mails about logins recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/PasswordResetOracleTest.php`.

mod common;
#[path = "common/module_requests.rs"]
mod module_requests;
#[path = "../../extbase/tests/uploads/mod.rs"]
mod uploads;

fn replay(part: usize) {
    module_requests::replay_part("password-reset.json", part, 4, &|environment, instance| {
        let log = instance
            .environment
            .real_path("/instance/typo3temp/var/log");
        std::fs::create_dir_all(log).unwrap();
        instance.set_extbase(typo3_backend::snapshot::extbase(environment, []));
    });
}

#[test]
fn replays_first_part() {
    replay(0);
}

#[test]
fn replays_second_part() {
    replay(1);
}

#[test]
fn replays_third_part() {
    replay(2);
}

#[test]
fn replays_fourth_part() {
    replay(3);
}
