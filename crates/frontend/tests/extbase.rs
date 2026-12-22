//! Replays the requests of pages with Extbase plugins recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/frontend/oracle/FrontendExtbaseOracleTest.php`.
//! The plugins are the Rust versions of the fixture extensions in `crates/extbase/tests/`.

mod common;
#[path = "common/sequence.rs"]
mod sequence;

#[path = "../../extbase/tests/blog_example/mod.rs"]
mod blog_example;
#[path = "../../extbase/tests/oracle_extension/mod.rs"]
mod oracle_extension;

use sequence::{run_scenario, user_functions};
use typo3_frontend::ExtbaseSettings;

/// The scenarios that wait for a part of Extbase that is not ported yet: "name: reason".
const PENDING: &str = include_str!("extbase_pending.txt");

/// The page links an icon of EXT:extbase with its modification time.
fn restore_recorded_mtime(fixture: &serde_json::Value) {
    const ICON: &str = "typo3/sysext/extbase/Resources/Public/Icons/Extension.svg";
    let recording = fixture["scenarios"].to_string();
    let link = regex::Regex::new(&format!(r"{ICON}\?([0-9]+)")).unwrap();
    let mtime = link.captures(&recording).expect("linked icon")[1].parse();
    let mtime = std::time::Duration::from_secs(mtime.unwrap());
    let icon = std::fs::OpenOptions::new()
        .write(true)
        .open(common::repository_root().join(ICON))
        .unwrap();
    icon.set_modified(std::time::UNIX_EPOCH + mtime).unwrap();
}

fn settings(environment: &serde_json::Value) -> ExtbaseSettings {
    let mut extensions = oracle_extension::extensions();
    extensions.push(blog_example::extension());
    let array = |json: &serde_json::Value| common::php_array(json.as_object().unwrap());
    ExtbaseSettings::new(
        extensions,
        array(&environment["confVars"]["EXTCONF"]),
        array(&environment["persistenceClasses"]),
    )
}

#[test]
fn replays_requests_of_extbase_plugins() {
    let fixture = common::fixture("frontend-extbase.json");
    restore_recorded_mtime(&fixture);
    let environment = &fixture["environment"];
    let pending: Vec<&str> = PENDING
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| line.rsplit_once(" => ").expect("name => reason").0)
        .collect();
    let filter = std::env::var("SCENARIO").unwrap_or_default();
    let scenarios = fixture["scenarios"].as_object().unwrap();
    for name in &pending {
        assert!(scenarios.contains_key(*name), "unknown scenario {name}");
    }
    let mut failures = Vec::new();
    let mut count = 0;
    for (name, scenario) in scenarios.iter().filter(|(name, _)| name.contains(&filter)) {
        let differences = run_scenario(environment, name, scenario, &|instance| {
            instance.set_user_functions(user_functions());
            instance.set_extbase(settings(environment));
        });
        count += 1;
        if pending.contains(&name.as_str()) {
            let unsupported = differences
                .last()
                .is_some_and(|difference| difference.contains("not supported by the Rust port"));
            if !unsupported {
                failures.push(format!(
                    "{name}: pending, but not unsupported: {differences:?}"
                ));
            }
        } else {
            failures.extend(differences);
        }
    }
    assert!(
        failures.is_empty(),
        "{} differences in {count} scenarios:\n{}",
        failures.len(),
        failures.join("\n\n")
    );
}

#[test]
fn refuses_files_for_plugins() {
    let fixture = common::fixture("frontend-extbase.json");
    let environment = &fixture["environment"];
    let mut scenario = fixture["scenarios"]["default and requested actions"].clone();
    let differences = |scenario: &serde_json::Value| {
        run_scenario(environment, "uploads", scenario, &|instance| {
            instance.set_user_functions(user_functions());
            instance.set_extbase(settings(environment));
        })
    };
    scenario["steps"][0]["uploadedFiles"] = serde_json::json!(["tx_other[file]", "file"]);
    assert_eq!(differences(&scenario), Vec::<String>::new());
    for name in [
        "tx_rustoracleextbase_main[file]",
        "tx_rustoracleextbase_main",
    ] {
        scenario["steps"][0]["uploadedFiles"] = serde_json::json!([name]);
        let differences = differences(&scenario);
        assert!(
            differences[0].contains("file uploads in Extbase requests"),
            "{differences:?}"
        );
    }
}
