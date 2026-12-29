//! Replays the forms of the backend with the functions and the wizard of the extension, recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/bootstrap-package/oracle/BootstrapPackageBackendOracleTest.php`.

#[path = "../../backend/tests/common/mod.rs"]
mod common;
#[path = "../../backend/tests/common/module_requests.rs"]
mod module_requests;
#[path = "../../extbase/tests/uploads/mod.rs"]
mod uploads;

/// The labels and icons of the original that the forms show.
const FILES: &str = "/repository/crates/bootstrap-package/oracle/Extensions/bootstrap_package/";

#[test]
fn forms_are_those_of_the_original() {
    let mut fixture = module_requests::fixture("backend.json");
    let packages = fixture["environment"]["packages"].as_array_mut().unwrap();
    for package in packages {
        if package["key"] == "bootstrap_package" {
            package["realPath"] = FILES.into();
        }
    }
    for icon in [
        "Images/Icons/none",
        "Images/Icons/Glyphicons/adjust",
        "Images/Icons/Ionicons/minus",
        "Images/Icons/Ionicons/plus",
        "Icons/ContentElements/texticon",
        "Icons/ContentElements/timeline",
        "Icons/ContentElements/timeline-item",
    ] {
        let file = format!("{FILES}Resources/Public/{icon}.svg");
        fixture["environment"]["mtimes"][file] = 1_733_300_000.into();
    }
    module_requests::replay_recording(&fixture, &|environment, instance| {
        let extensions = [typo3_bootstrap_package::extension()];
        instance.set_extbase(typo3_backend::snapshot::extbase(environment, extensions));
    });
}
