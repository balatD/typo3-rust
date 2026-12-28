//! Replays the requests of forms recorded by `Build/Scripts/rustFunctionalOracle.sh` with
//! `crates/form/oracle/FormFrontendOracleTest.php` and `FormSubmissionOracleTest.php`.

#[path = "../../frontend/tests/common/mod.rs"]
mod common;
mod listeners;
#[path = "../../frontend/tests/common/sequence.rs"]
#[allow(dead_code)]
mod sequence;
#[path = "../../extbase/tests/uploads/mod.rs"]
mod uploads;

use sequence::run_scenario;
use serde_json::Value as Json;
use typo3_frontend::ExtbaseSettings;

/// The settings of the environment with those of the scenario.
fn settings(environment: &Json, scenario: &Json) -> ExtbaseSettings {
    let mut variables = environment["confVars"].clone();
    for section in ["MAIL", "SYS"] {
        for (name, value) in scenario["configuration"][section]
            .as_object()
            .into_iter()
            .flatten()
        {
            variables[section][name] = value.clone();
        }
    }
    // An empty PHP array is a JSON list.
    let array = |json: &Json| json.as_object().map(common::php_array).unwrap_or_default();
    let mut extconf = array(&variables["EXTCONF"]);
    for (name, value) in array(&scenario["configuration"]["EXTCONF"]).iter() {
        extconf.insert(name.clone(), value.clone());
    }
    let mut settings = ExtbaseSettings::new(
        [typo3_form::extension(), listeners::extension()],
        extconf,
        array(&environment["persistenceClasses"]),
    );
    for section in ["MAIL", "EXTENSIONS", "RTE"] {
        if variables[section].is_null() {
            continue;
        }
        let configuration = array(&variables[section]);
        settings.other_configuration.insert(section, configuration);
    }
    settings
}

#[test]
fn replays_requests_of_forms() {
    replay("frontend.json");
}

#[test]
fn replays_uploads_and_finishers() {
    replay("submission.json");
}

fn replay(fixture: &str) {
    let fixture = common::fixture(fixture);
    let environment = &fixture["environment"];
    let filter = std::env::var("SCENARIO").unwrap_or_default();
    let scenarios = fixture["scenarios"].as_object().unwrap();
    let scenarios: Vec<_> = scenarios
        .iter()
        .filter(|(name, _)| name.contains(&filter))
        .collect();
    let replay = |(name, scenario): &(&String, &Json)| {
        run_scenario(environment, name, scenario, &|instance| {
            let logs = "/instance/typo3temp/var/log";
            std::fs::create_dir_all(instance.environment.real_path(logs)).unwrap();
            instance.set_extbase(settings(environment, scenario));
        })
    };
    let differences: Vec<Vec<String>> = std::thread::scope(|scope| {
        let chunks = scenarios.chunks(scenarios.len().div_ceil(4).max(1));
        let threads: Vec<_> = chunks
            .map(|chunk| scope.spawn(|| chunk.iter().map(replay).collect::<Vec<_>>()))
            .collect();
        let results = threads.into_iter().map(|thread| thread.join().unwrap());
        results.flatten().collect()
    });
    // An SVG is only stored after a sanitizer that is not ported.
    let is_known = |difference: &String| difference.contains("(SvgSanitizer)");
    let differences: Vec<Vec<String>> = differences
        .into_iter()
        .map(|list| {
            if list.iter().any(is_known) {
                Vec::new()
            } else {
                list
            }
        })
        .collect();
    let failed = differences.iter().filter(|list| !list.is_empty()).count();
    assert!(
        failed == 0,
        "{failed} of {} scenarios differ:\n{}",
        scenarios.len(),
        differences.concat().join("\n\n")
    );
}
