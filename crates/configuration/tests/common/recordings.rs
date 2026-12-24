//! The recordings of `oracle/TcaOracleTest.php` and `oracle/LocalconfOracleTest.php`, compared for
//! any directories of the system extensions.

#![allow(dead_code)]

use std::collections::HashMap;

use serde_json::Value as Json;
use typo3_configuration::array::replace_recursive;
use typo3_configuration::localconf::{Localconf, Site, create};
use typo3_configuration::{Array, Error, Instance, TimeZone, Value, load, tca};
use typo3_core::PackageManager;

use crate::common::{difference, json, package};

/// The directory of an extension by its key.
pub type Paths<'a> = &'a dyn Fn(&str) -> String;

/// The unchanged originals, whose YAML files are embedded.
pub fn sysext(key: &str) -> String {
    format!("{}/../../typo3/sysext/{key}/", env!("CARGO_MANIFEST_DIR"))
}

fn packages(paths: Paths, keys: &Json) -> PackageManager {
    let keys = keys.as_array().unwrap().iter();
    PackageManager {
        active: keys
            .map(|key| key.as_str().unwrap())
            .map(|key| package(key, &paths(key)))
            .collect(),
    }
}

fn array(value: &Json) -> Array {
    json(value).as_array().cloned().unwrap()
}

fn set(paths: Paths, name: &str, set: &Json, recording: &Json) -> Result<(), String> {
    let packages = packages(paths, &set["packages"]);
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

/// The sets whose TCA is not that of the original.
pub fn wrong_tca(paths: Paths) -> Vec<String> {
    let recording: Json =
        serde_json::from_str(include_str!("../fixtures/tca.json")).expect("valid JSON");
    let sets = recording["sets"].as_object().unwrap();
    assert_eq!(sets.len(), 53);
    sets.iter()
        .filter_map(|(name, set)| self::set(paths, name, set, &recording).err())
        .collect()
}

/// Runs with the files in a configuration directory.
pub fn with_files(
    packages: &PackageManager,
    env: &HashMap<String, String>,
    files: &[(&str, &str)],
) -> Result<Localconf, Error> {
    let directory = tempfile::tempdir().unwrap();
    std::fs::create_dir(directory.path().join("system")).unwrap();
    for (name, content) in files {
        std::fs::write(directory.path().join("system").join(name), content).unwrap();
    }
    let path = directory.path().to_str().unwrap();
    create(Site {
        packages,
        config_path: path,
        context: "Development/Local/Mine",
        env,
        now: 0,
    })
    .map_err(|error| Error {
        message: error.message.replace(path, "/config"),
        ..error
    })
}

/// The instances whose `TYPO3_CONF_VARS` or services are not those of the original.
pub fn wrong_conf_vars(paths: Paths) -> Vec<String> {
    let recording: Json =
        serde_json::from_str(include_str!("../fixtures/localconf.json")).expect("valid JSON");
    let instances = recording["instances"].as_object().unwrap();
    assert_eq!(instances.len(), 59);
    let env: HashMap<String, String> = serde_json::from_value(recording["env"].clone()).unwrap();
    let part = |hash: &Json| recording["parts"][hash.as_str().unwrap()].clone();
    let mut failures = Vec::new();
    for (name, instance) in instances {
        let settings = typo3_site::yaml_dump::dump(&json(&instance["settings"]), false);
        let mut files = vec![("settings.yaml", settings.as_str())];
        files.extend(
            instance["additional"]
                .as_str()
                .map(|yaml| ("additional.yaml", yaml)),
        );
        let actual = match with_files(&packages(paths, &instance["packages"]), &env, &files) {
            Ok(actual) => actual,
            Err(error) => {
                failures.push(format!("{name}: {error}"));
                continue;
            }
        };
        let conf: serde_json::Map<String, Json> = instance["conf"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(key, hash)| (key.clone(), part(hash)))
            .collect();
        for (actual, expected) in [
            (actual.conf, Json::Object(conf)),
            (actual.services, part(&instance["services"])),
        ] {
            failures.extend(
                difference(&Value::Array(actual), &json(&expected))
                    .map(|difference| format!("{name}{difference}")),
            );
        }
    }
    failures
}
