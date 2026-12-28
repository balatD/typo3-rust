//! The environment of the demo instances, computed from their files, is the one PHP recorded
//! (`crates/server/demo/`), and an instance of PHP gets these files without losing anything.

mod support;

use std::path::Path;

use serde_json::{Value as Json, json};
use support::repository;
use tempfile::TempDir;
use typo3_server::Config;
use typo3_server::environment::{EXTENSIONS_FILE, assemble, extension_keys, migrate};

const DEMO: &str = include_str!("fixtures/demo.json");
const CAMINO: &str = include_str!("fixtures/camino.json");

fn config(instance: &TempDir) -> Config {
    Config {
        instance: instance.path().to_path_buf(),
        repository: repository(),
        extensions: instance.path().join("extensions"),
        register: |_| {},
    }
}

/// An instance with the recording of PHP.
fn instance(snapshot: &str) -> TempDir {
    let directory = TempDir::new().unwrap();
    std::fs::write(directory.path().join("instance.json"), snapshot).unwrap();
    directory
}

/// The differences in values, types and order.
fn compare(path: &str, actual: &Json, expected: &Json, differences: &mut Vec<String>) {
    match (actual, expected) {
        (Json::Object(a), Json::Object(b)) => {
            if !a.keys().eq(b.keys()) {
                let missing: Vec<_> = b.keys().filter(|key| !a.contains_key(*key)).collect();
                let new: Vec<_> = a.keys().filter(|key| !b.contains_key(*key)).collect();
                differences.push(match missing.is_empty() && new.is_empty() {
                    true => format!("{path}: order"),
                    false => format!("{path}: missing {missing:?}, new {new:?}"),
                });
            }
            for (key, actual) in a {
                if let Some(expected) = b.get(key) {
                    compare(&format!("{path}/{key}"), actual, expected, differences);
                }
            }
        }
        (Json::Array(a), Json::Array(b)) if a.len() == b.len() => {
            for (index, (actual, expected)) in a.iter().zip(b).enumerate() {
                compare(&format!("{path}/{index}"), actual, expected, differences);
            }
        }
        _ if actual == expected => {}
        // PHP writes 1.0 as 1
        (Json::Number(a), Json::Number(b)) if a.is_f64() && a.as_f64() == b.as_f64() => {}
        _ => differences.push(format!("{path}: {actual} instead of {expected}")),
    }
}

fn remove_impexp(value: &mut Json) {
    if let Json::Object(entries) = value {
        entries.retain(|key, _| !key.starts_with("tx_impexp_"));
        entries.values_mut().for_each(remove_impexp);
    }
}

/// The entries in the order of another object, all others after them.
fn in_order_of(order: &Json, value: &Json) -> Json {
    let mut value = value.as_object().unwrap().clone();
    let mut result = serde_json::Map::new();
    for key in order.as_object().unwrap().keys() {
        if let Some(entry) = value.shift_remove(key) {
            result.insert(key.clone(), entry);
        }
    }
    result.extend(value);
    result.into()
}

/// The recording with the differences that are intended.
fn expected(snapshot: &str, instance: &Path, actual: &Json) -> Json {
    let mut expected: Json = serde_json::from_str(snapshot).unwrap();
    let repository = repository().display().to_string();
    for package in expected["packages"].as_array_mut().unwrap() {
        let path = package["realPath"].as_str().unwrap();
        // The instance has a link to an extension that is no system extension
        let path = match path.contains("/demo/Extensions/") {
            true => format!("{}/typo3conf/ext/rust_demo/", instance.display()),
            false => path.replace("/repository", &repository),
        };
        package["realPath"] = path.into();
    }
    // New: defaults of placeholders, the frontend middlewares and the request size
    for (identifier, route) in expected["routes"].as_object_mut().unwrap() {
        let options = route.as_object_mut().unwrap().shift_remove("options");
        route["defaults"] = actual["routes"][identifier]["defaults"].clone();
        route["options"] = options.unwrap();
    }
    let recorded = expected["middlewares"].take();
    for (stack, middlewares) in actual["middlewares"].as_object().unwrap() {
        let identifiers = json!(middlewares.as_object().unwrap().keys().collect::<Vec<_>>());
        let recorded = recorded.get(stack).unwrap_or(&identifiers);
        assert_eq!(identifiers, *recorded, "{stack}");
        // New: the classes, by which those of extensions are found
        expected["middlewares"][stack] = middlewares.clone();
    }
    assert!(actual["maxRequestSize"].is_number());
    expected["maxRequestSize"] = actual["maxRequestSize"].clone();
    // Every registration of these extensions has its Rust code
    expected["uncalled"] = json!([]);
    // New: the hooks of the core, which are Rust code
    let hooks = actual["dataHandlerHooks"].as_object().unwrap();
    assert!(!hooks["processDatamapClass"].as_array().unwrap().is_empty());
    expected["dataHandlerHooks"] = hooks.clone().into();
    expected["metaTagHooks"] = json!([]);
    // New: the classes `eval` of a field can name, of which these extensions have none
    expected["evaluations"] = json!({});
    // The testing framework has these, not the instance
    let system = &mut expected["confVars"]["SYS"];
    system["displayErrors"] = (-1).into();
    system["debugExceptionHandler"] = "TYPO3\\CMS\\Core\\Error\\DebugExceptionHandler".into();
    *system = in_order_of(&actual["confVars"]["SYS"], system);
    // PHP fills the defaults of ext_conf_template.txt when an extension is set up
    let extension = &actual["confVars"]["EXTENSIONS"]["backend"];
    assert!(
        extension
            .as_object()
            .unwrap()
            .values()
            .all(|value| value == "")
    );
    expected["confVars"]["EXTENSIONS"] = json!({"backend": extension});
    // Tables by name instead of the order of the file system, the locales of this machine
    let mut tables: Vec<_> = expected["siteTca"]
        .as_object()
        .unwrap()
        .clone()
        .into_iter()
        .collect();
    tables.sort_by(|(a, _), (b, _)| a.cmp(b));
    expected["siteTca"] = tables.into_iter().collect();
    let locales = "/site_language/columns/locale/config/valuePicker/items";
    *expected["siteTca"].pointer_mut(locales).unwrap() =
        actual["siteTca"].pointer(locales).unwrap().clone();
    // From the packages instead of the time and size of PackageStates.php
    for key in [
        "backendIconsCacheIdentifier",
        "javaScriptLanguageDomainCacheIdentifier",
    ] {
        let length = |value: &Json| value.as_str().unwrap().len();
        assert_eq!(length(&actual[key]), length(&expected[key]));
        expected[key] = actual[key].clone();
    }
    // The recording of Camino has the extension impexp, but does not list it as package
    remove_impexp(&mut expected["routes"]);
    remove_impexp(&mut expected["tca"]);
    expected["confVars"]["EXTCONF"] = in_order_of(
        &actual["confVars"]["EXTCONF"],
        &expected["confVars"]["EXTCONF"],
    );
    // time()
    for field in ["content_creation_date", "content_modification_date"] {
        let path = format!("/tca/sys_file_metadata/columns/{field}/config/default");
        if let Some(default) = expected.pointer_mut(&path) {
            assert!(default.is_number());
            *default = actual.pointer(&path).unwrap().clone();
        }
    }
    // The limit of the server instead of that of php.ini
    expected["maxUploadFileSize"] = (16 * 1024).into();
    expected
}

#[test]
fn environment_of_the_demo_instances() {
    for (name, snapshot) in [("demo", DEMO), ("camino", CAMINO)] {
        let directory = instance(snapshot);
        let config = config(&directory);
        assert!(migrate(&config, &[]).unwrap(), "{name}");
        let actual = assemble(&config).unwrap().unwrap();
        let mut differences = Vec::new();
        let expected = expected(snapshot, directory.path(), &actual);
        compare("", &actual, &expected, &mut differences);
        assert_eq!(differences, Vec::<String>::new(), "{name}");
    }
}

#[test]
fn an_instance_of_php_keeps_its_key_and_its_recording() {
    let directory = instance(DEMO);
    let config = config(&directory);
    let read = |name: &str| std::fs::read_to_string(directory.path().join(name)).unwrap();
    assert!(assemble(&config).unwrap().is_none());
    assert!(migrate(&config, &[]).unwrap());
    assert_eq!(read("instance.json"), DEMO);
    let settings = read("typo3conf/system/settings.yaml");
    let snapshot: Json = serde_json::from_str(DEMO).unwrap();
    let key = snapshot["confVars"]["SYS"]["encryptionKey"]
        .as_str()
        .unwrap();
    assert!(settings.contains(key), "{settings}");

    // The second time nothing changes, whatever the recording has
    std::fs::write(directory.path().join("instance.json"), "{").unwrap();
    assert!(!migrate(&config, &[]).unwrap());
    assert_eq!(read("typo3conf/system/settings.yaml"), settings);
    std::fs::remove_file(directory.path().join("instance.json")).unwrap();
    let environment = assemble(&config).unwrap().unwrap();
    assert_eq!(environment["confVars"]["SYS"]["encryptionKey"], key);
}

#[test]
fn a_failed_migration_leaves_the_recording_in_use() {
    // Another key would end all sessions
    let directory = instance(DEMO);
    let config = config(&directory);
    let system = directory.path().join("typo3conf/system");
    std::fs::create_dir_all(&system).unwrap();
    let settings = "SYS: {encryptionKey: another}\n";
    std::fs::write(system.join("settings.yaml"), settings).unwrap();
    let error = migrate(&config, &[]).unwrap_err().to_string();
    assert!(error.contains("another encryption key"), "{error}");
    assert_eq!(extension_keys(directory.path()).unwrap(), None);
    let current = std::fs::read_to_string(system.join("settings.yaml")).unwrap();
    assert_eq!(current, settings);
}

#[test]
fn an_instance_that_would_not_boot_keeps_the_recording() {
    let mut snapshot: Json = serde_json::from_str(DEMO).unwrap();
    let extension = TempDir::new().unwrap();
    let write = |name: &str, content: &str| {
        std::fs::write(extension.path().join(name), content).unwrap();
    };
    write(
        "composer.json",
        r#"{"name": "a/b", "type": "typo3-cms-extension", "extra": {"typo3/cms": {"extension-key": "my_ext"}}}"#,
    );
    std::fs::create_dir(extension.path().join("Configuration")).unwrap();
    write("Configuration/RequestMiddlewares.php", "<?php");
    let package = json!({"key": "my_ext", "realPath": extension.path(), "path": "/instance/typo3conf/ext/my_ext/"});
    snapshot["packages"].as_array_mut().unwrap().push(package);
    let directory = instance(&snapshot.to_string());
    let config = config(&directory);
    let error = migrate(&config, &[]).unwrap_err().to_string();
    assert!(
        error.contains("EXT:my_ext/Configuration/RequestMiddlewares.php"),
        "{error}"
    );
    assert_eq!(extension_keys(directory.path()).unwrap(), None);

    // Once the file is converted, it goes on with the settings of the first time
    write("Configuration/RequestMiddlewares.yaml", "");
    assert!(migrate(&config, &[]).unwrap());
    assert!(assemble(&config).unwrap().is_some());
}

#[test]
fn errors_name_the_file_and_the_entry() {
    let error = |files: &[(&str, &str)]| {
        let directory = TempDir::new().unwrap();
        let mut all = vec![
            (EXTENSIONS_FILE, "- my_ext\n"),
            (
                "typo3conf/system/settings.yaml",
                "SYS: {encryptionKey: 0123}\n",
            ),
            (
                "extensions/my_ext/composer.json",
                r#"{"name": "a/b", "type": "typo3-cms-extension", "extra": {"typo3/cms": {"extension-key": "my_ext"}}}"#,
            ),
        ];
        all.extend(files);
        for (path, content) in all {
            let path = directory.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, content).unwrap();
        }
        let result = assemble(&config(&directory));
        result.map(|_| ()).map_err(|error| error.to_string())
    };
    assert_eq!(error(&[]), Ok(()));
    let localconf = "extensions/my_ext/ext_localconf.yaml";
    let settings = "typo3conf/system/settings.yaml";
    for (file, content, parts) in [
        (EXTENSIONS_FILE, "a: b", ["extensions.yaml", "list"]),
        (EXTENSIONS_FILE, "- ../a", ["extensions.yaml", "list"]),
        (EXTENSIONS_FILE, "- [", ["extensions.yaml", ""]),
        (EXTENSIONS_FILE, "- other", ["extensions.yaml", "other"]),
        (settings, "SYS: {}", ["settings.yaml", "encryptionKey"]),
        (
            settings,
            "SYS: {encryptionKey: ''}",
            ["settings.yaml", "encryptionKey"],
        ),
        (
            settings,
            "SYS: {encryptionKey: a}\nSERVER: {maxRequestSize: 0}",
            ["settings.yaml", "maxRequestSize"],
        ),
        (
            "typo3conf/system/additional.yaml",
            "- set: {path: [A], value: 1}\n- nothing: {}",
            ["additional.yaml", "entry 2"],
        ),
        (
            localconf,
            "- nothing: {}",
            ["EXT:my_ext/ext_localconf.yaml", "entry 1"],
        ),
        (
            localconf,
            "- addService: {extKey: my_ext, serviceType: auth, serviceKey: mine, info: {title: '', subtype: '', available: true, priority: 1, quality: 1, className: Mine}}",
            ["my_ext", "authentication service"],
        ),
        (
            "extensions/my_ext/ext_localconf.php",
            "<?php",
            ["EXT:my_ext/ext_localconf.php", "YAML"],
        ),
        (
            "extensions/my_ext/Configuration/TCA/a.yaml",
            "ctrl: [",
            ["EXT:my_ext/Configuration/TCA/a.yaml", ""],
        ),
    ] {
        let message = error(&[(file, content)]).unwrap_err();
        for part in parts {
            assert!(message.contains(part), "{file} {content}: {message}");
        }
    }
}

#[test]
fn the_request_size_is_a_setting() {
    let directory = instance(DEMO);
    let config = config(&directory);
    migrate(&config, &[]).unwrap();
    let sizes = |environment: Json| {
        json!([
            environment["maxRequestSize"],
            environment["maxUploadFileSize"]
        ])
    };
    assert_eq!(
        sizes(assemble(&config).unwrap().unwrap()),
        json!([16 * 1024 * 1024, 16 * 1024])
    );
    let path = directory.path().join("typo3conf/system/settings.yaml");
    let settings = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, settings + "SERVER:\n  maxRequestSize: 2\n").unwrap();
    assert_eq!(
        sizes(assemble(&config).unwrap().unwrap()),
        json!([2 * 1024 * 1024, 2 * 1024])
    );
    assert!(Path::new(&path).is_file());
}
