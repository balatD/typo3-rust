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
