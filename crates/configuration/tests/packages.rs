//! The packages, versions and the loading order the PackageManager has for directories of
//! extensions, recorded by `PackageOrderOracleTest.php`.

use std::path::Path;

use typo3_configuration::packages::{activate, scan, sort};

#[test]
fn loading_order() {
    let recorded: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/package_order.json")).unwrap();
    let recorded = recorded.as_object().unwrap();
    assert_eq!(recorded.len(), 117);
    let system = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../typo3/sysext");
    let mut failures = Vec::new();
    for (name, case) in recorded {
        let directory = tempfile::tempdir().unwrap();
        for (extension, manifest) in case["extensions"].as_object().unwrap() {
            let directory = directory.path().join(extension);
            std::fs::create_dir(&directory).unwrap();
            let manifest = manifest
                .as_str()
                .map_or_else(|| manifest.to_string(), str::to_string);
            std::fs::write(directory.join("composer.json"), manifest).unwrap();
        }
        let actual = scan(&[directory.path(), &system])
            .and_then(|mut extensions| {
                extensions.retain(|extension| {
                    !Path::new(&extension.package.path).starts_with(&system)
                        || ["core", "backend", "frontend"].contains(&extension.package.key.as_str())
                });
                sort(extensions)
            })
            .map(|extensions| {
                serde_json::json!(
                    extensions
                        .iter()
                        .map(|extension| {
                            let directory = Path::new(&extension.package.path).file_name().unwrap();
                            [
                                extension.package.key.as_str(),
                                &extension.version,
                                directory.to_str().unwrap(),
                            ]
                        })
                        .collect::<Vec<_>>()
                )
            })
            .map_err(|error| error.message);
        let same = match &actual {
            Ok(packages) => *packages == case["packages"],
            Err(message) => case["exception"][2]
                .as_str()
                .is_some_and(|expected| message.ends_with(expected)),
        };
        if !same {
            failures.push(format!(
                "{name}: {actual:?}, expected {} {}",
                case["packages"], case["exception"]
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn ext_emconf_needs_php() {
    let directory = tempfile::tempdir().unwrap();
    let extension = directory.path().join("old");
    std::fs::create_dir(&extension).unwrap();
    let manifest = r#"{"name": "a/old", "type": "typo3-cms-extension", "extra": {"typo3/cms": {"extension-key": "old"}}}"#;
    std::fs::write(extension.join("composer.json"), manifest).unwrap();
    assert_eq!(scan(&[directory.path()]).unwrap().len(), 1);
    std::fs::write(extension.join("ext_emconf.php"), "<?php").unwrap();
    let message = scan(&[directory.path()]).unwrap_err().message;
    assert!(
        message.starts_with("unsupported: EXT:old/ext_emconf.php"),
        "{message}"
    );
}

#[test]
fn active_extensions_bring_the_system_extensions_they_require() {
    let system = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../typo3/sysext");
    let others = tempfile::tempdir().unwrap();
    let write = |directory: &str, key: &str, require: &str| {
        let directory = others.path().join(directory);
        std::fs::create_dir_all(&directory).unwrap();
        let manifest = serde_json::json!({
            "name": format!("a/{key}"), "type": "typo3-cms-extension", "require": {require: "*"},
            "extra": {"typo3/cms": {"extension-key": key}},
        });
        std::fs::write(directory.join("composer.json"), manifest.to_string()).unwrap();
    };
    write("mine", "mine", "typo3/cms-adminpanel");
    write("wrong", "right", "typo3/cms-core");
    write("needy", "needy", "a/missing");
    // Never replaces a system extension
    write("info", "info", "typo3/cms-core");
    let keys = |keys: &[&str]| {
        let keys: Vec<String> = keys.iter().map(|key| key.to_string()).collect();
        activate(&system, &[others.path()], &keys)
            .map(|extensions| {
                let keys = extensions.into_iter().map(|e| e.package.key);
                keys.collect::<Vec<_>>()
            })
            .map_err(|error| error.message)
    };
    assert_eq!(
        keys(&[]).unwrap(),
        ["core", "extbase", "fluid", "backend", "frontend"]
    );
    assert_eq!(
        keys(&["mine", "core"]).unwrap(),
        [
            "core",
            "extbase",
            "fluid",
            "backend",
            "frontend",
            "adminpanel",
            "mine"
        ]
    );
    assert_eq!(
        keys(&["nothing"]).unwrap_err(),
        "The extension nothing does not exist."
    );
    assert!(
        keys(&["wrong"])
            .unwrap_err()
            .contains("has the extension key right")
    );
    assert!(
        keys(&["needy"])
            .unwrap_err()
            .contains("depends on \"a/missing\"")
    );
    let info = activate(&system, &[others.path()], &["info".into()]).unwrap();
    let info = info
        .iter()
        .find(|extension| extension.package.key == "info");
    assert!(info.unwrap().package.path.contains("typo3/sysext"));
}
