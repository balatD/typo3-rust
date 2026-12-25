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
use typo3_core::CoreEvent;
use typo3_extbase::{Error, Extension};
use typo3_frontend::Instance;
use typo3_page::event::ModifyDefaultConstraintsForDatabaseQueryEvent;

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

/// The failure is reported where the condition of a query is built, which returns no error.
#[test]
fn a_failure_without_a_place_for_its_error_ends_the_backend_request() {
    let mut recording = module_requests::fixture("access-listeners.json");
    let scenarios = recording["scenarios"].as_object_mut().unwrap();
    scenarios.retain(|name, _| name == "admin records");
    let steps = scenarios["admin records"]["steps"].as_array_mut().unwrap();
    // The page module, after the login
    steps.drain(3..7);
    steps.truncate(4);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        module_requests::replay_recording(&recording, &|environment, instance| {
            let extension = Extension::new("broken").core_event_listener(
                ModifyDefaultConstraintsForDatabaseQueryEvent::CLASS,
                |event: &mut ModifyDefaultConstraintsForDatabaseQueryEvent, _| {
                    if event.table == "pages" {
                        return Err(Error::new("RuntimeException", 1, "No condition"));
                    }
                    Ok(())
                },
            );
            prepare(environment, instance, extension.unwrap());
        });
    }));
    let differences = *result.unwrap_err().downcast::<String>().unwrap();
    let mut lines = differences.lines();
    assert!(
        lines.any(|line| line.contains("/module/web/layout") && line.contains("No condition")),
        "{differences}"
    );
}
