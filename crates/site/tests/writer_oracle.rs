//! Compares the YAML files of sites and settings, their merging and `SettingsDiff` with the
//! results recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/site/oracle/SiteWriterOracleTest.php`.

mod common;

use std::path::PathBuf;

use common::{assert_no_failures, decode, encode, fixture, string};
use typo3_core::{Environment, PackageManager};
use typo3_site::settings::SettingsDiff;
use typo3_site::value::{Array, Value};
use typo3_site::{Context, SetRegistry, SiteConfiguration, SiteSettings, yaml_dump};

fn array(json: &serde_json::Value) -> Array {
    decode(json).as_array().cloned().unwrap()
}

#[test]
fn yaml_dump_matches_symfony() {
    let recording = fixture("site-writer.json");
    let cases = recording["dumps"].as_array().unwrap();
    let mut failures = Vec::new();
    for case in cases {
        let value = decode(&case["value"]);
        for (name, sequences) in [("configuration", false), ("settings", true)] {
            let (expected, actual) = (string(&case[name]), yaml_dump::dump(&value, sequences));
            if expected != actual {
                failures.push(format!("{name}: {actual:?} instead of {expected:?}"));
            }
        }
    }
    assert_no_failures(&failures, cases.len(), "dumps");
}

#[test]
fn written_files_match_upstream() {
    let recording = fixture("site-writer.json");
    let cases = recording["writes"].as_array().unwrap();
    let mut failures = Vec::new();
    for (index, case) in cases.iter().enumerate() {
        let directory = tempfile::TempDir::new().unwrap();
        for (name, content) in case["files"].as_object().unwrap() {
            let site = directory.path().join("sites/main");
            std::fs::create_dir_all(&site).unwrap();
            std::fs::write(site.join(name), content.as_str().unwrap()).unwrap();
        }
        let context = Context {
            environment: Environment {
                project_path: "/instance".into(),
                public_path: "/instance".into(),
                mounts: vec![("/instance/".into(), PathBuf::from(directory.path()))],
                mtimes: Default::default(),
            },
            packages: PackageManager::default(),
            sites_path: "/instance/sites".into(),
            env: Default::default(),
        };
        let registry = SetRegistry::default();
        let result = SiteConfiguration {
            context: &context,
            registry: &registry,
        }
        .config_file_content(
            "main",
            &array(&case["configuration"]),
            case["protect"].as_bool().unwrap(),
        );
        let actual = match result {
            Ok(content) => format!("{content:?}"),
            Err(error) if error.class == "TypeError" => error.class.to_string(),
            Err(error) => error.to_string(),
        };
        let expected = match case.get("error") {
            Some(error) if error["class"] == "TypeError" => "TypeError".to_string(),
            Some(error) => format!(
                "{} ({}): {}",
                string(&error["class"]),
                error["code"],
                string(&error["message"])
            ),
            None => format!("{:?}", string(&case["content"])),
        };
        if expected != actual {
            failures.push(format!("#{index}: {actual}\n  instead of {expected}"));
        }
    }
    assert_no_failures(&failures, cases.len(), "writes");
}

#[test]
fn settings_diffs_match_upstream() {
    let recording = fixture("site-writer.json");
    let cases = recording["diffs"].as_array().unwrap();
    let mut failures = Vec::new();
    for (index, case) in cases.iter().enumerate() {
        let defaults = case["defaults"]
            .is_array()
            .then(|| SiteSettings::create(array(&case["defaults"])).unwrap());
        let diff = SettingsDiff::create(
            &array(&case["current"]),
            &array(&case["target"]),
            defaults.as_ref(),
        );
        if diff.to_json() != string(&case["json"])
            || encode(&Value::Array(diff.settings.clone())) != case["settings"]
        {
            failures.push(format!(
                "#{index}: {} instead of {}",
                diff.to_json(),
                case["json"]
            ));
        }
    }
    assert_no_failures(&failures, cases.len(), "diffs");
}
