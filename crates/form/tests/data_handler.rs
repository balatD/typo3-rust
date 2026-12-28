//! Replays writes to `form_definition` past the storage of the forms, recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/form/oracle/FormDataHandlerOracleTest.php`.

#[path = "../../backend/tests/common/mod.rs"]
mod common;
#[path = "../../backend/tests/common/module_requests.rs"]
mod module_requests;
#[path = "../../extbase/tests/uploads/mod.rs"]
mod uploads;

#[test]
fn replays_recorded_requests() {
    module_requests::replay("form-data-handler.json", &|environment, instance| {
        let extensions = [typo3_form::extension()];
        instance.set_extbase(typo3_backend::snapshot::extbase(environment, extensions));
    });
}
