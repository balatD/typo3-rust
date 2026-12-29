//! Replays the requests recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/frontend/oracle/ExtensionFilesOracleTest.php`: images of
//! extensions and other files of the fallback storage, with the index records and processed files.

mod common;
#[path = "common/sequence.rs"]
mod sequence;
#[path = "../../extbase/tests/uploads/mod.rs"]
mod uploads;

use sequence::{run_scenario, user_functions};

fn differences(fixture: &serde_json::Value) -> Option<String> {
    let mut fixture = fixture.clone();
    common::record_fixture_mtimes(&mut fixture, "rust_oracle_files");
    let filter = std::env::var("SCENARIO").unwrap_or_default();
    let scenarios = fixture["scenarios"].as_object().unwrap();
    let scenarios = scenarios.iter().filter(|(name, _)| name.contains(&filter));
    let failures: Vec<String> = scenarios
        .flat_map(|(name, scenario)| {
            run_scenario(&fixture["environment"], name, scenario, &|instance| {
                instance.set_user_functions(user_functions());
            })
        })
        .collect();
    (!failures.is_empty()).then(|| failures.join("\n\n"))
}

#[test]
fn replays_files_of_extensions() {
    common::replay_on_all("extension-files.json", differences);
}

/// Recorded with `StoredAssetsOracleTest.php`.
#[test]
fn replays_assets_of_storages() {
    common::replay_on_all("stored-assets.json", differences);
}

/// Recorded with `TypoScriptOptionsOracleTest.php`.
#[test]
fn replays_options_of_typoscript() {
    common::replay_on_all("typoscript-options.json", differences);
}

/// The address of a file on this server as error page, which the original asks itself for.
#[test]
fn files_of_this_server_are_error_pages() {
    let mut fixture = common::fixture("protection.json");
    let mut scenario = fixture["scenarios"]["error page: this server"].take();
    let steps = scenario["steps"].as_array_mut().unwrap();
    let address = steps[1]["response"]["headers"]["location"][0].take();
    steps.truncate(1);
    // Of another server the original takes nothing but the type
    let headers = steps[0]["response"]["headers"].as_object_mut().unwrap();
    headers.retain(|name, _| name == "content-type");
    let content_type = headers.remove("content-type").unwrap();
    headers.insert("Content-Type".into(), content_type);
    let sites = scenario["sites"].to_string();
    let changed = sites.replace("t3://page?uid=423", address.as_str().unwrap());
    assert_ne!(sites, changed);
    scenario["sites"] = serde_json::from_str(&changed).unwrap();
    fixture["scenarios"] = serde_json::json!({"file": scenario});
    assert_eq!(differences(&fixture), None);
}

/// Recorded with `ProtectionOracleTest.php`.
#[test]
fn replays_what_is_protected() {
    common::replay_on_all("protection.json", differences);
}
