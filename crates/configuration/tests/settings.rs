//! `settings.yaml` written from the snapshot of an instance gives the same configuration.
//!
//! The fixtures are parts of the instances the server uses:
//! `Build/Scripts/rustFunctionalOracle.sh crates/server/demo/DemoInstanceTest.php`, then
//! `jq -c '{context, packages: [.packages[] | {key, realPath}], confVars}' var/demo-instance/instance.json`,
//! the same with `CaminoInstanceTest.php`.

mod common;

use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;

use common::{difference, json, package};
use serde_json::{Value as Json, json as object};
use tempfile::TempDir;
use typo3_configuration::localconf::{Site, create};
use typo3_configuration::{Array, Error, Key, Value, settings};
use typo3_core::PackageManager;

struct Instance {
    directory: TempDir,
    packages: PackageManager,
    context: String,
    env: HashMap<String, String>,
    conf_vars: Json,
}

impl Instance {
    fn new(snapshot: &str) -> Self {
        let snapshot: Json = serde_json::from_str(snapshot).unwrap();
        let repository = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
        let packages = snapshot["packages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| {
                let path = entry["realPath"].as_str().unwrap();
                let path = path.replace("/repository", repository);
                package(entry["key"].as_str().unwrap(), &path)
            });
        Self {
            directory: tempfile::tempdir().unwrap(),
            packages: PackageManager {
                active: packages.collect(),
            },
            context: snapshot["context"].as_str().unwrap().to_string(),
            env: HashMap::new(),
            conf_vars: snapshot["confVars"].clone(),
        }
    }

    fn demo() -> Self {
        Self::new(include_str!("fixtures/instance_demo.json"))
    }

    fn site(&self) -> Site<'_> {
        Site {
            packages: &self.packages,
            config_path: self.directory.path().to_str().unwrap(),
            context: &self.context,
            env: &self.env,
            now: 0,
        }
    }

    fn write(&self) -> Result<bool, Error> {
        settings::write(self.site(), &self.conf_vars)
    }

    fn files(&self) -> Vec<String> {
        let system = self.directory.path().join("system");
        let Ok(entries) = std::fs::read_dir(system) else {
            return Vec::new();
        };
        entries
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect()
    }

    fn settings(&self) -> String {
        std::fs::read_to_string(self.directory.path().join("system/settings.yaml")).unwrap()
    }

    /// `confVars` as `InstanceSnapshotTrait.php` writes it.
    fn computed(&self) -> Array {
        let conf = create(self.site()).unwrap().conf;
        let mut result = Array::new();
        for (group, recorded) in json(&self.conf_vars).as_array().unwrap().iter() {
            let mut value = conf.get(group.clone()).cloned().unwrap();
            match group.as_str().unwrap() {
                "SYS" => {
                    let forced = json(&object!({"displayErrors": 0, "debugExceptionHandler": ""}));
                    let mut system = forced.as_array().cloned().unwrap();
                    for (key, value) in value.as_array().unwrap().iter() {
                        if !system.contains_key(key.clone()) {
                            system.insert(key.clone(), value.clone());
                        }
                    }
                    value = system.into();
                }
                "EXTCONF" => {
                    let keys = ["backend", "extbase"].map(Key::from);
                    let entry = |key: Key| {
                        let empty = || Array::new().into();
                        (key.clone(), value.get(key).cloned().unwrap_or_else(empty))
                    };
                    value = Value::Array(keys.into_iter().map(entry).collect());
                }
                // PHP fills this when it is used, after the snapshot
                "EXTENSIONS" => {
                    assert_eq!(recorded, &Value::Array(Array::new()));
                    let extensions = value.as_array().unwrap();
                    assert_eq!(
                        extensions.keys().collect::<Vec<_>>(),
                        [&Key::from("backend")]
                    );
                    assert!(
                        extensions
                            .get("backend")
                            .unwrap()
                            .as_array()
                            .unwrap()
                            .values()
                            .all(|value| value.as_str() == Some(""))
                    );
                    value = Array::new().into();
                }
                _ => {}
            }
            result.insert(group.clone(), as_json(value));
        }
        result
    }
}

/// `json_encode()` writes 1.0 as 1.
fn as_json(value: Value) -> Value {
    match value {
        Value::Float(float) if float.fract() == 0.0 => Value::Int(float as i64),
        Value::Array(array) => Value::Array(
            array
                .into_iter()
                .map(|(key, value)| (key, as_json(value)))
                .collect(),
        ),
        value => value,
    }
}

#[test]
fn settings_of_the_demo_instances_give_the_recorded_configuration() {
    for (name, snapshot) in [
        ("demo", include_str!("fixtures/instance_demo.json")),
        ("camino", include_str!("fixtures/instance_camino.json")),
    ] {
        let instance = Instance::new(snapshot);
        assert_eq!(instance.write(), Ok(true), "{name}");
        let settings = typo3_site::yaml::parse(&instance.settings(), false).unwrap();
        let system = settings.get("SYS").unwrap();
        let recorded = &instance.conf_vars["SYS"];
        for key in ["encryptionKey", "sitename"] {
            assert_eq!(
                system.get(key),
                Some(&json(&recorded[key])),
                "{name}: {key}"
            );
        }
        let difference = difference(&instance.computed().into(), &json(&instance.conf_vars));
        assert_eq!(difference, None, "{name}");
    }
}

#[test]
fn the_file_is_private_and_never_replaced() {
    let mut instance = Instance::demo();
    instance.write().unwrap();
    assert_eq!(instance.files(), ["settings.yaml"]);
    let path = instance.directory.path().join("system/settings.yaml");
    let mode = path.metadata().unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);

    let key = instance.conf_vars["SYS"]["encryptionKey"].clone();
    let key = key.as_str().unwrap();
    // Would be lost, but only a new file has to keep it
    instance.conf_vars["SYS"]["features"] = "none".into();
    let own = format!("SYS: {{encryptionKey: '{key}', sitename: Own}}\n");
    std::fs::write(&path, &own).unwrap();
    assert_eq!(instance.write(), Ok(false));
    assert_eq!(instance.settings(), own);

    for other in ["SYS: {sitename: Own}\n", "SYS: {encryptionKey: other}\n"] {
        std::fs::write(&path, other).unwrap();
        let message = instance.write().unwrap_err().message;
        assert!(
            message.ends_with("settings.yaml has another encryption key than instance.json"),
            "{message}"
        );
        assert_eq!(instance.settings(), other);
    }
}

#[test]
fn changed_added_and_removed_values_are_kept() {
    let mut instance = Instance::demo();
    let conf = &mut instance.conf_vars;
    conf["SYS"]["encryptionKey"] = "0123456789".into();
    conf["SYS"]["sitename"] = "a: 'b' #c".into();
    conf["SYS"]["own"] = object!({"list": [1, null, true, "x"], "7": 1.5});
    conf["SYS"]["features"]
        .as_object_mut()
        .unwrap()
        .shift_remove("redirects.hitCount");
    conf["GFX"]["processor_stripColorProfileParameters"] = object!(["+profile", "-strip"]);
    conf["RTE"]["Presets"]["default"] = "EXT:my/Own.yaml".into();
    conf["EXTENSIONS"] = object!({"backend": {"loginLogo": "x.svg"}});
    instance.write().unwrap();
    let computed = create(instance.site()).unwrap().conf;
    let expected = json(&instance.conf_vars);
    for path in [
        &["SYS", "encryptionKey"][..],
        &["SYS", "sitename"],
        &["SYS", "own"],
        &["SYS", "features"],
        &["GFX", "processor_stripColorProfileParameters"],
        &["RTE", "Presets"],
        &["EXTENSIONS", "backend", "loginLogo"],
    ] {
        let get = |root: &Value| {
            path.iter()
                .try_fold(root.clone(), |value, key| value.get(*key).cloned())
        };
        assert_eq!(get(&computed.clone().into()), get(&expected), "{path:?}");
    }
}

#[test]
fn nothing_is_written_when_a_value_would_be_lost() {
    let mut instance = Instance::demo();
    // Set by ext_localconf.yaml, after the settings
    instance.conf_vars["FE"]["eID_include"]["dumpFile"] = "Own::action".into();
    instance.conf_vars["SYS"]["features"] = "none".into();
    assert_eq!(
        instance.write().unwrap_err().message,
        "settings.yaml cannot keep these values of instance.json, write it by hand: \
         FE/eID_include/dumpFile, SYS/features"
    );
    assert!(instance.files().is_empty());

    for key in [Json::Null, "".into()] {
        let mut instance = Instance::demo();
        instance.conf_vars["SYS"]["encryptionKey"] = key;
        let message = instance.write().unwrap_err().message;
        assert_eq!(message, "confVars has no encryption key");
        assert!(instance.files().is_empty());
    }
}
