//! Replays the requests of the login plugin recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/felogin/oracle/FeloginOracleTest.php`, with the
//! users, sessions, mails and events after each of them.

#[path = "../../frontend/tests/common/mod.rs"]
mod common;
mod listeners;
#[path = "../../frontend/tests/common/sequence.rs"]
#[allow(dead_code)]
mod sequence;
#[path = "../../extbase/tests/uploads/mod.rs"]
mod uploads;

use sequence::run_scenario;
use serde_json::{Value as Json, json};
use typo3_frontend::ExtbaseSettings;

/// The settings of the environment with those of the scenario.
fn settings(environment: &Json, scenario: &Json) -> ExtbaseSettings {
    let mut variables = environment["confVars"].clone();
    for (section, changes) in scenario["configuration"].as_object().into_iter().flatten() {
        merge(&mut variables[section], changes);
    }
    // An empty PHP array is a JSON list.
    let array = |json: &Json| json.as_object().map(common::php_array).unwrap_or_default();
    let mut settings = ExtbaseSettings::new(
        [typo3_felogin::extension(), listeners::extension()],
        array(&variables["EXTCONF"]),
        Default::default(),
    );
    for section in ["MAIL", "EXTENSIONS"] {
        let configuration = array(&variables[section]);
        settings.other_configuration.insert(section, configuration);
    }
    settings
}

fn merge(target: &mut Json, changes: &Json) {
    match (target, changes) {
        (Json::Object(target), Json::Object(changes)) => {
            for (key, value) in changes {
                merge(target.entry(key).or_insert(Json::Null), value);
            }
        }
        // An empty PHP array changes nothing.
        (_, Json::Array(changes)) if changes.is_empty() => {}
        (target, changes) => *target = changes.clone(),
    }
}

fn replay(environment: &Json, name: &str, scenario: &Json) -> Vec<String> {
    run_scenario(environment, name, scenario, &|instance| {
        let directory = instance
            .environment
            .real_path("/instance/typo3temp/var/log");
        std::fs::create_dir_all(directory).unwrap();
        instance.set_extbase(settings(environment, scenario));
    })
}

#[test]
fn replays_requests_of_the_login_plugin() {
    let fixture = common::fixture("felogin.json");
    let environment = &fixture["environment"];
    let filter = std::env::var("SCENARIO").unwrap_or_default();
    let scenarios = fixture["scenarios"].as_object().unwrap();
    let scenarios: Vec<_> = scenarios
        .iter()
        .filter(|(name, _)| name.contains(&filter))
        .collect();
    let replay = |(name, scenario): &(&String, &Json)| {
        run_scenario(environment, name, scenario, &|instance| {
            let directory = instance
                .environment
                .real_path("/instance/typo3temp/var/log");
            std::fs::create_dir_all(directory).unwrap();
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
    let failed = differences.iter().filter(|list| !list.is_empty()).count();
    assert!(
        failed == 0,
        "{failed} of {} scenarios differ:\n{}",
        scenarios.len(),
        differences.concat().join("\n\n")
    );
}

/// Nobody may see from the answer whether there would have been a mail.
#[test]
fn transports_without_port_are_refused_for_every_user() {
    let fixture = common::fixture("felogin.json");
    let recording = &fixture["scenarios"]["recovery for \"member\""];
    for transport in ["Some\\Transport", "ses"] {
        for user in ["member", "nobody"] {
            let mut scenario = recording.clone();
            scenario["configuration"] = json!({"MAIL": {"transport": transport}});
            scenario["steps"][1]["body"]["tx_felogin_login"]["userIdentifier"] = user.into();
            let differences = replay(&fixture["environment"], user, &scenario);
            let refusal = format!("the mail transport \"{transport}\" instead of");
            assert!(differences[0].contains(&refusal), "{differences:?}");
        }
    }
}
