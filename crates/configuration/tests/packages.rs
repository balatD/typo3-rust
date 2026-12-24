//! The packages, versions and the loading order the PackageManager has for directories of
//! extensions, recorded by `PackageOrderOracleTest.php`.

use std::path::Path;

use typo3_configuration::packages::{scan, sort};

#[test]
fn loading_order() {
    let recorded: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/package_order.json")).unwrap();
    let recorded = recorded.as_object().unwrap();
    assert_eq!(recorded.len(), 114);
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
