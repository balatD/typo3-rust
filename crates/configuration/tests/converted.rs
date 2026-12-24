//! The output of the converter (`typo3-rust convert`), recorded by `oracle/converted.php`, gives the
//! same configuration as the PHP files.

mod common;
#[path = "common/recordings.rs"]
mod recordings;

use std::collections::HashMap;
use std::path::Path;

use common::{difference, json, package};
use serde_json::Value as Json;
use tempfile::TempDir;
use typo3_configuration::localconf::{Site, create};
use typo3_configuration::{Instance, TimeZone, Value, load, tca};
use typo3_core::PackageManager;

fn converted() -> Json {
    serde_json::from_str(include_str!("fixtures/converted.json")).expect("valid JSON")
}

fn is_finished(file: &Json) -> bool {
    file["unfinished"].as_array().unwrap().is_empty()
}

/// Writes the converted files of an extension that pass the filter.
fn write(directory: &Path, extension: &Json, filter: impl Fn(&Json) -> bool) {
    for (path, file) in extension["files"].as_object().unwrap() {
        if filter(file) {
            let path = directory.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, file["yaml"].as_str().unwrap()).unwrap();
        }
    }
}

#[test]
fn system_extensions_with_converted_files_equal_the_original() {
    let converted = converted();
    let root = TempDir::new().unwrap();
    let mut counts: HashMap<&str, [usize; 2]> = HashMap::new();
    for (key, extension) in converted.as_object().unwrap() {
        let directory = root.path().join(key);
        std::fs::create_dir(&directory).unwrap();
        let template = Path::new(&recordings::sysext(key)).join("ext_conf_template.txt");
        if template.is_file() {
            std::fs::copy(&template, directory.join("ext_conf_template.txt")).unwrap();
        }
        if key.starts_with("test_") {
            continue;
        }
        // The embedded file is used for what is not finished
        write(&directory, extension, is_finished);
        for (path, file) in extension["files"].as_object().unwrap() {
            let kind = match path.rsplit_once('/') {
                Some((directory, _)) => directory,
                None => path,
            };
            let count = counts.entry(kind).or_default();
            count[0] += usize::from(is_finished(file));
            count[1] += 1;
        }
    }
    assert_eq!(counts["Configuration/TCA/Overrides"], [81, 85]);
    assert_eq!(counts["ext_localconf.yaml"], [20, 23]);
    assert_eq!(counts["Configuration/TCA"], [107, 107]);

    let paths = |key: &str| format!("{}/{key}/", root.path().display());
    let mut wrong = recordings::wrong_tca(&paths);
    wrong.extend(recordings::wrong_conf_vars(&paths));
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn an_extension_with_php_in_many_forms_equals_the_original() {
    let recording: Json =
        serde_json::from_str(include_str!("fixtures/conversion.json")).expect("valid JSON");
    let part = |hash: &Json| recording["parts"][hash.as_str().unwrap()].clone();
    let source = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/oracle/Extensions/test_conversion"
    );
    let root = TempDir::new().unwrap();
    let converted = converted();
    write(root.path(), &converted["test_conversion"], |_| true);
    std::fs::copy(
        Path::new(source).join("ext_conf_template.txt"),
        root.path().join("ext_conf_template.txt"),
    )
    .unwrap();
    let cases = recording["cases"].as_object().unwrap();
    assert_eq!(cases.len(), 18);
    for (name, case) in cases {
        let keys = case["packages"].as_array().unwrap().iter();
        let packages = PackageManager {
            active: keys
                .map(|key| match key.as_str().unwrap() {
                    "test_conversion" => {
                        package("test_conversion", &format!("{}/", root.path().display()))
                    }
                    key => package(key, &recordings::sysext(key)),
                })
                .collect(),
        };
        let env: HashMap<String, String> = serde_json::from_value(case["env"].clone()).unwrap();
        let config = TempDir::new().unwrap();
        std::fs::create_dir(config.path().join("system")).unwrap();
        let settings = typo3_site::yaml_dump::dump(&json(&case["settings"]), false);
        std::fs::write(config.path().join("system/settings.yaml"), settings).unwrap();
        let context = recording["context"].as_str().unwrap();
        let conf = create(Site {
            packages: &packages,
            config_path: config.path().to_str().unwrap(),
            context,
            env: &env,
            now: 0,
        })
        .unwrap_or_else(|error| panic!("{name}: {error}"))
        .conf;
        for (group, hash) in case["conf"].as_object().unwrap() {
            let actual = conf.get(group.as_str()).cloned().unwrap_or(Value::Null);
            let difference = difference(&actual, &json(&part(hash)));
            assert_eq!(difference, None, "{name}: {group}");
        }
        let tca = tca::create(Instance {
            packages: &packages,
            conf: &conf,
            now: 0,
            timezone: TimeZone::Utc,
            locales: &[],
            env: &env,
            context,
        })
        .unwrap_or_else(|error| panic!("{name}: {error}"));
        for (table, hash) in case["tca"].as_object().unwrap() {
            let actual = tca.get(table.as_str()).cloned().unwrap_or(Value::Null);
            let difference = difference(&actual, &json(&part(hash)));
            assert_eq!(difference, None, "{name}: {table}");
        }
    }
}

#[test]
fn unfinished_files_cannot_be_loaded() {
    let converted = converted();
    let extension = &converted["test_conversion_unfinished"];
    let root = TempDir::new().unwrap();
    write(root.path(), extension, |_| true);
    let package = package("test", &format!("{}/", root.path().display()));
    let files = extension["files"].as_object().unwrap();
    assert_eq!(files.len(), 4);
    for (path, file) in files {
        assert!(!is_finished(file), "{path}");
        let first = file["unfinished"][0].as_str().unwrap();
        let (line, reason) = first.split_once(": ").unwrap();
        let error = load(&package, path.strip_suffix(".yaml").unwrap()).unwrap_err();
        assert_eq!(
            error.message,
            format!(
                "EXT:test/{path}: unfinished, line {line} of the PHP file has no counterpart: {reason}"
            )
        );
    }
    let lines: Vec<&str> = files["Configuration/TCA/Overrides/pages.yaml"]["unfinished"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry.as_str().unwrap().split(':').next().unwrap())
        .collect();
    let expected = "8 9 10 11 14 22 23 25 26 27 28 29 30 31 38 41";
    assert_eq!(lines.join(" "), expected);
}

/// The listeners the converter found, as the oracles record those of the container.
fn found(extension: &Json) -> Vec<String> {
    let listeners = extension["listeners"].as_array().unwrap().iter();
    listeners
        .map(|listener| {
            let get = |name: &str| listener[name].as_str().unwrap();
            format!("{} {}::{}", get("event"), get("class"), get("method"))
        })
        .collect()
}

#[test]
fn event_listeners_are_those_of_the_container() {
    let converted = converted();
    let mut actual: Vec<String> = Vec::new();
    for (key, extension) in converted.as_object().unwrap() {
        if !key.starts_with("test_") {
            actual.extend(found(extension));
        }
    }
    actual.sort();
    let recording: Json =
        serde_json::from_str(include_str!("fixtures/localconf.json")).expect("valid JSON");
    let expected: Vec<String> = serde_json::from_value(recording["listeners"].clone()).unwrap();
    // PHP code registers these: the ServiceProvider of core and backend, a compiler pass of webhooks
    let (by_code, expected): (Vec<String>, Vec<String>) =
        expected.into_iter().partition(|listener| {
            [
                "Backend\\Module\\ModuleRegistry::registerRoutesForModules",
                "Core\\Cache\\CacheManager::handleCacheFlushEvent",
                "Core\\Imaging\\IconRegistry::warmupCaches",
                "Core\\Package\\PackageManager::warmupCaches",
                "Core\\Package\\PackageManager::packagesMayHaveChanged",
                "Webhooks\\Listener\\MessageListener::__invoke",
            ]
            .iter()
            .any(|name| listener.ends_with(&format!("TYPO3\\CMS\\{name}")))
        });
    assert_eq!((by_code.len(), expected.len()), (11, 124));
    assert_eq!(actual, expected);

    let recording: Json =
        serde_json::from_str(include_str!("fixtures/conversion.json")).expect("valid JSON");
    let expected: Vec<String> = serde_json::from_value(recording["listeners"].clone()).unwrap();
    assert_eq!(expected.len(), 9);
    let mut actual = found(&converted["test_conversion"]);
    actual.sort();
    assert_eq!(actual, expected);
}

#[test]
fn listeners_that_are_not_understood_are_named() {
    let converted = converted();
    let extension = &converted["test_conversion_unfinished"];
    assert_eq!(
        found(extension),
        ["Vendor\\OwnEvent TYPO3Tests\\TestConversionUnfinished\\Broken::own"]
    );
    let notes = extension["notes"].to_string();
    for note in [
        "Classes/Broken.php:9: an event listener that is not in the list: no event for",
        "Classes/Broken.php:12: an event listener that is not in the list: Class",
        "Classes/Syntax.php: not checked for event listeners",
        "Configuration/Services.yaml does not exist",
        "Configuration/Services.php: services are Rust code, there is no YAML file for it. Event listeners",
    ] {
        assert!(notes.contains(note), "{note}");
    }
}
