//! Replays the command `form:cleanup:uploads`, recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/form/oracle/CleanupCommandOracleTest.php`.

#[path = "../../backend/tests/common/mod.rs"]
mod common;
#[path = "../../backend/tests/common/module_requests.rs"]
mod module_requests;
#[path = "../../extbase/tests/uploads/mod.rs"]
mod uploads;

#[test]
fn old_uploads_are_deleted_and_nothing_else() {
    // The width of the recorded terminal
    // SAFETY: the only test of this process
    unsafe { std::env::set_var("COLUMNS", "80") };
    module_requests::replay("cleanup-command.json", &|environment, instance| {
        let extensions = [typo3_form::extension()];
        instance.set_extbase(typo3_backend::snapshot::extbase(environment, extensions));
    });
}
