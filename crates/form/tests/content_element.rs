//! Replays the content element of the form framework in the edit form, recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/form/oracle/FormContentElementOracleTest.php`.

#[path = "../../backend/tests/common/mod.rs"]
mod common;
#[path = "../../backend/tests/common/file_requests.rs"]
mod file_requests;

#[test]
fn replays_recorded_requests() {
    file_requests::replay_with("form-content-element.json", &|environment, instance| {
        let extensions = [typo3_form::extension()];
        instance.set_extbase(typo3_backend::snapshot::extbase(environment, extensions));
    });
}
