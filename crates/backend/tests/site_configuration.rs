//! Replays the requests of the "Sites" module, with the files of the sites after every request,
//! recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/SiteConfigurationOracleTest.php`.

mod common;
#[path = "common/module_requests.rs"]
mod module_requests;
#[path = "../../extbase/tests/uploads/mod.rs"]
mod uploads;

#[test]
fn replays_recorded_requests() {
    module_requests::replay("site-configuration.json", &|_, _| {});
}

/// Upstream deletes the `config.yaml` of any folder a path leads to.
#[test]
fn deletes_only_sites_by_name() {
    let mut recording = module_requests::fixture("site-configuration.json");
    let scenarios = recording["scenarios"].as_object_mut().unwrap();
    scenarios.retain(|name, _| name == "admin delete");
    let steps = scenarios["admin delete"]["steps"].as_array_mut().unwrap();
    let refused = steps
        .iter()
        .position(|step| step["request"]["template"]["body"]["site"] == "unknown")
        .unwrap();
    let paths = ["../sites/main", "./main", "main/.", "main/", "..", "."];
    for path in paths {
        let mut step = steps[refused].clone();
        step["request"]["template"]["body"]["site"] = path.into();
        steps.insert(refused, step);
    }
    module_requests::replay_recording(&recording, &|_, _| {});
}
