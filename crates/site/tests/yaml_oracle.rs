//! Compares `Yaml::parse()` semantics and `YamlFileLoader` with upstream results recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/site/oracle/SiteOracleTest.php`.

mod common;

use common::{
    assert_no_failures, context, encode, error_json, expected_error, first_difference, fixture,
    pairs, string,
};
use serde_json::json;
use typo3_site::yaml;
use typo3_site::yaml_loader::YamlFileLoader;

#[test]
fn yaml_parsing_matches_symfony() {
    let oracle = fixture("yaml-oracle.json");
    let root = common::repository_root();
    let cases = oracle["yaml"].as_array().unwrap();
    let mut failures = Vec::new();
    for case in cases {
        let file = string(&case["file"]);
        let object_for_map = case["objectForMap"].as_bool().unwrap();
        let content = std::fs::read_to_string(file.replacen("/repository", &root, 1)).unwrap();
        let name = format!("{file} (objectForMap: {object_for_map})");
        match (yaml::parse(&content, object_for_map), case.get("error")) {
            (Ok(_), Some(error)) => failures.push(format!("{name}: expected error {error}")),
            (Err(error), None) => {
                failures.push(format!("{name}: unexpected error {}", error.message))
            }
            (Err(_), Some(_)) => {}
            (Ok(value), None) => {
                if let Some(difference) = first_difference(&case["result"], &encode(&value), "") {
                    failures.push(format!("{name}: {difference}"));
                }
            }
        }
    }
    assert_no_failures(&failures, cases.len(), "YAML files");
}

#[test]
fn yaml_file_loader_matches_upstream() {
    let oracle = fixture("yaml-oracle.json");
    let cases = oracle["loader"].as_array().unwrap();
    let mut failures = Vec::new();
    for case in cases {
        let context = context(&oracle["environment"], &case["env"], None);
        let loader = YamlFileLoader { context: &context };
        let file = string(&case["file"]);
        let flags = case["flags"].as_u64().unwrap() as u32;
        let actual = match loader.load(&file, flags) {
            Ok(array) => json!({ "result": pairs(&array) }),
            Err(error) => json!({ "error": error_json(&error) }),
        };
        let expected = match case.get("error") {
            Some(error) => json!({ "error": expected_error(error) }),
            None => json!({ "result": case["result"] }),
        };
        if let Some(difference) = first_difference(&expected, &actual, "") {
            failures.push(format!("{file} (flags {flags}): {difference}"));
        }
    }
    assert_no_failures(&failures, cases.len(), "YamlFileLoader cases");
}
