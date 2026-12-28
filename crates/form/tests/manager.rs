//! Replays the form manager for users with different rights, recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/form/oracle/FormManagerOracleTest.php` and
//! `FormExtensionStorageOracleTest.php`, and the lists of records and files of `FormListsOracleTest.php`.

#[path = "../../backend/tests/common/mod.rs"]
mod common;
#[path = "../../backend/tests/common/file_requests.rs"]
mod file_requests;

fn replay(name: &str) {
    file_requests::replay_with(name, &|environment, instance| {
        let extensions = [typo3_form::extension()];
        instance.set_extbase(typo3_backend::snapshot::extbase(environment, extensions));
    });
}

#[test]
fn replays_recorded_requests() {
    replay("form-manager.json");
}

#[test]
fn replays_changes_of_forms_in_extensions() {
    replay("form-extension-storage.json");
}

#[test]
fn replays_lists_with_forms() {
    replay("form-lists.json");
}
