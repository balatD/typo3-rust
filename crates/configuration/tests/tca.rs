//! The TCA of sets of system extensions equals what `TcaFactory` computes, recorded by
//! `oracle/TcaOracleTest.php`.

mod common;

use common::{difference, json, package};
use serde_json::Value as Json;
use typo3_configuration::array::replace_recursive;
use typo3_configuration::{Array, Instance, TimeZone, Value, load, tca};
use typo3_core::PackageManager;

fn array(value: &Json) -> Array {
    json(value).as_array().cloned().unwrap()
}

fn set(name: &str, set: &Json, recording: &Json) -> Result<(), String> {
    let packages = PackageManager {
        active: set["packages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|key| {
                let key = key.as_str().unwrap();
                package(
                    key,
                    &format!("{}/../../typo3/sysext/{key}/", env!("CARGO_MANIFEST_DIR")),
                )
            })
            .collect(),
    };
    let defaults = load(
        &package("core", "/missing/"),
        "Configuration/DefaultConfiguration",
    );
    let mut conf = defaults.unwrap().unwrap().as_array().cloned().unwrap();
    conf.insert("EXTENSIONS", json(&recording["extensions"]));
    replace_recursive(&mut conf, &array(&set["conf"]));
    let tca = tca::create(Instance {
        packages: &packages,
        conf: &conf,
        now: recording["now"].as_i64().unwrap(),
        timezone: TimeZone::Offset(set["offset"].as_i64().unwrap() as i32),
        locales: &[],
        env: &Default::default(),
        context: "Production",
    });
    let tca = match (tca, set["error"].as_str()) {
        (Ok(tca), None) => tca,
        (Err(error), Some(_)) if Some(error.code) == set["code"].as_i64() => return Ok(()),
        (Ok(_), Some(error)) => return Err(format!("{name}: no error, expected {error}")),
        (Err(error), expected) => return Err(format!("{name}: {error}, expected {expected:?}")),
    };
    let expected: serde_json::Map<String, Json> = set["tca"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(table, hash)| {
            (
                table.clone(),
                recording["tables"][hash.as_str().unwrap()].clone(),
            )
        })
        .collect();
    match difference(&Value::Array(tca), &json(&Json::Object(expected))) {
        Some(difference) => Err(format!("{name}{difference}")),
        None => Ok(()),
    }
}

#[test]
fn tca_of_system_extensions_equals_the_original() {
    let recording: Json =
        serde_json::from_str(include_str!("fixtures/tca.json")).expect("valid JSON");
    let sets = recording["sets"].as_object().unwrap();
    assert_eq!(sets.len(), 53);
    let failures: Vec<String> = sets
        .iter()
        .filter_map(|(name, set)| self::set(name, set, &recording).err())
        .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
