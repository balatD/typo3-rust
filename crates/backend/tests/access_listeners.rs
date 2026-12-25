//! Replays what the listeners of an extension do to access decisions, recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/AccessListenersOracleTest.php`,
//! with the same listeners in Rust.

mod common;
#[path = "common/listeners_extension.rs"]
mod listeners_extension;
#[path = "common/module_requests.rs"]
mod module_requests;
#[path = "../../extbase/tests/uploads/mod.rs"]
mod uploads;

use serde_json::Value as Json;
use typo3_extbase::Extension;
use typo3_frontend::Instance;

fn prepare(environment: &Json, instance: &mut Instance, extension: Extension) {
    let graphics = typo3_backend::snapshot::php_array(
        environment["confVars"]["GFX"].as_object().expect("GFX"),
    );
    instance.set_fal(typo3_frontend::FalSettings {
        configuration: typo3_frontend::fal_configuration(
            &instance.system,
            &instance.backend,
            &graphics,
        ),
        case_sensitive_file_system: true,
        http_client: None,
    });
    instance.set_extbase(typo3_backend::snapshot::extbase(environment, [extension]));
}

#[test]
fn replays_recorded_requests() {
    module_requests::replay("access-listeners.json", &|environment, instance| {
        prepare(environment, instance, listeners_extension::extension());
    });
}
