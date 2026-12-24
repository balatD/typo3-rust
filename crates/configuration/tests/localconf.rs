//! `TYPO3_CONF_VARS` with `ext_localconf` equals that of the original for sets of system extensions
//! and settings of the instance, recorded by `oracle/LocalconfOracleTest.php`.

mod common;

use std::collections::HashMap;

use common::{difference, json, package};
use serde_json::Value as Json;
use typo3_configuration::localconf::{Localconf, Site, create};
use typo3_configuration::{Error, Value};
use typo3_core::PackageManager;

fn packages(keys: &[&str]) -> PackageManager {
    let sysext = concat!(env!("CARGO_MANIFEST_DIR"), "/../../typo3/sysext");
    PackageManager {
        active: keys
            .iter()
            .map(|key| package(key, &format!("{sysext}/{key}/")))
            .collect(),
    }
}

/// Runs with the files in a configuration directory.
fn with_files(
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

#[test]
fn conf_vars_of_system_extensions_equal_the_original() {
    let recording: Json =
        serde_json::from_str(include_str!("fixtures/localconf.json")).expect("valid JSON");
    let instances = recording["instances"].as_object().unwrap();
    assert_eq!(instances.len(), 59);
    let env: HashMap<String, String> = serde_json::from_value(recording["env"].clone()).unwrap();
    let part = |hash: &Json| recording["parts"][hash.as_str().unwrap()].clone();
    let mut failures = Vec::new();
    for (name, instance) in instances {
        let keys: Vec<&str> = instance["packages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|key| key.as_str().unwrap())
            .collect();
        let settings = typo3_site::yaml_dump::dump(&json(&instance["settings"]), false);
        let mut files = vec![("settings.yaml", settings.as_str())];
        files.extend(
            instance["additional"]
                .as_str()
                .map(|yaml| ("additional.yaml", yaml)),
        );
        let actual = match with_files(&packages(&keys), &env, &files) {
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
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn settings_and_operations_of_the_instance() {
    let env = HashMap::from([("NAME".to_string(), "from env".to_string())]);
    let core = packages(&["core"]);
    let conf = |files: &[(&str, &str)]| with_files(&core, &env, files).map(|result| result.conf);
    let get =
        |conf: &typo3_configuration::Array, name: &str| conf.get("SYS").unwrap().get(name).cloned();

    assert_eq!(get(&conf(&[]).unwrap(), "sitename"), Some("TYPO3".into()));
    let result = conf(&[
        ("settings.yaml", "SYS: {sitename: {$get: {env: NAME}}}\n"),
        (
            "additional.yaml",
            "- when: {isArray: {conf: [SYS, features]}}\n  set: {path: [SYS, a], value: 1}\n\
             - when: {isArray: {conf: [SYS, sitename]}}\n  set: {path: [SYS, b], value: 1}\n\
             - when: {context: Development}\n  set: {path: [SYS, d], value: 1}\n\
             - set: {path: [SYS, c], value: {$get: {conf: [SYS, sitename]}}}\n",
        ),
    ])
    .unwrap();
    assert_eq!(get(&result, "sitename"), Some("from env".into()));
    assert_eq!(get(&result, "a"), Some(Value::Int(1)));
    assert_eq!(get(&result, "b"), None);
    assert_eq!(get(&result, "d"), Some(Value::Int(1)));
    assert_eq!(get(&result, "c"), Some("from env".into()));

    for (files, expected) in [
        (
            [("settings.yaml", "- a\nb: c")],
            "/config/system/settings.yaml: ",
        ),
        (
            [("settings.yaml", "text")],
            "/config/system/settings.yaml: expected a mapping",
        ),
        (
            [("settings.yaml", "a: {$get: {env: MISSING}}")],
            "/config/system/settings.yaml: env MISSING is missing and has no default",
        ),
        (
            [("settings.php", "<?php return [];")],
            "unsupported: /config/system/settings.php has no YAML file",
        ),
        (
            [("additional.php", "<?php")],
            "unsupported: /config/system/additional.php has no YAML file",
        ),
        (
            [("additional.yaml", "a: 1")],
            "/config/system/additional.yaml: expected a list of operations",
        ),
        (
            [(
                "additional.yaml",
                "- when: {isset: {tca: [pages]}}\n  unset: {path: [a]}",
            )],
            "/config/system/additional.yaml: entry 1: when: there is no TCA in ext_localconf and in the settings",
        ),
        (
            [(
                "additional.yaml",
                "- addTCAcolumns: {table: a, columnArray: {}}",
            )],
            "/config/system/additional.yaml: entry 1: addTCAcolumns: unknown operation for TYPO3_CONF_VARS",
        ),
        (
            [(
                "additional.yaml",
                "- addTypoScriptSetup: {content: a, includeInSiteSets: 1}",
            )],
            "/config/system/additional.yaml: entry 1: addTypoScriptSetup: parameter \"includeInSiteSets\" must be true or false",
        ),
    ] {
        let message = conf(&files).unwrap_err().message;
        assert!(message.starts_with(expected), "{message}");
    }
}

#[test]
fn only_the_authentication_service_of_the_core_is_supported() {
    let check = |additional: &str| {
        let result = with_files(
            &packages(&["core"]),
            &HashMap::new(),
            &[("additional.yaml", additional)],
        );
        result
            .unwrap()
            .check_authentication_services()
            .map_err(|error| error.message)
    };
    let service = |service_type: &str, available: bool| {
        format!(
            "- addService:\n    extKey: my_sso\n    serviceType: {service_type}\n    serviceKey: sso\n    \
             info: {{subtype: authUserBE, available: {available}, priority: 80, className: Vendor\\Sso}}\n"
        )
    };
    assert_eq!(check(""), Ok(()));
    assert_eq!(check(&service("other", true)), Ok(()));
    assert_eq!(check(&service("auth", false)), Ok(()));
    assert_eq!(
        check(&service("auth", true)).unwrap_err(),
        "unsupported: the extension my_sso registers the authentication service sso (Vendor\\Sso)"
    );
    let core = "T3_SERVICES, auth, TYPO3\\CMS\\Core\\Authentication\\AuthenticationService";
    assert_eq!(
        check(&format!(
            "- set: {{path: [{core}, className], value: Vendor\\Own}}"
        ))
        .unwrap_err(),
        "unsupported: the extension core registers the authentication service \
         TYPO3\\CMS\\Core\\Authentication\\AuthenticationService (Vendor\\Own)"
    );
    assert_eq!(
        check(&format!(
            "- set: {{path: [{core}, available], value: false}}"
        ))
        .unwrap_err(),
        "unsupported: the authentication service of the core is not available"
    );
}
