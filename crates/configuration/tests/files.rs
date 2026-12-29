//! Every converted file of the system extensions has the value its PHP file returns, and an
//! extension brings its files itself. Recorded by `oracle/convert.php`.

mod common;

use common::{difference, json, package};
use typo3_configuration::{list, load};

#[test]
fn converted_files_have_the_values_of_the_php_files() {
    let files: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/files.json")).expect("valid JSON");
    let files = files.as_object().unwrap();
    assert_eq!(files.len(), 222);
    for (file, expected) in files {
        let (extension, name) = file.split_once('/').unwrap();
        let value = load(&package(extension, "/missing/"), name)
            .unwrap()
            .unwrap_or_else(|| panic!("{file} is missing"));
        if let Some(difference) = difference(&value, &json(expected)) {
            panic!("{file}{difference}");
        }
    }
}

#[test]
fn an_extension_brings_its_own_files() {
    let directory = tempfile::tempdir().unwrap();
    let path = format!("{}/", directory.path().display());
    std::fs::create_dir_all(directory.path().join("Configuration/Backend")).unwrap();
    let write =
        |name: &str, content: &str| std::fs::write(directory.path().join(name), content).unwrap();
    write("Configuration/Backend/Routes.yaml", "a: 1\n");
    write("Configuration/Backend/Modules.php", "<?php return [];");
    write("Configuration/Invalid.yaml", "a: 'x\n");
    let package = package("my_extension", &path);

    assert_eq!(
        load(&package, "Configuration/Backend/Routes")
            .unwrap()
            .unwrap(),
        json(&serde_json::json!({"a": 1}))
    );
    assert_eq!(load(&package, "Configuration/Icons"), Ok(None));
    assert_eq!(
        load(&package, "Configuration/Backend/Modules")
            .unwrap_err()
            .message,
        "unsupported: EXT:my_extension/Configuration/Backend/Modules.php has no YAML file"
    );
    let message = load(&package, "Configuration/Invalid").unwrap_err().message;
    assert!(
        message.starts_with("EXT:my_extension/Configuration/Invalid.yaml: "),
        "{message}"
    );
    assert_eq!(
        list(&package, "Configuration/Backend").unwrap(),
        [
            "Configuration/Backend/Modules",
            "Configuration/Backend/Routes"
        ]
    );

    for content in [
        "- when: {extension: missing}\n  operations:\n    - $unfinished: {line: 7, reason: why, source: x}\n",
        "$unfinished:\n  - {line: 7, reason: why, source: x}\n",
    ] {
        write("Configuration/Icons.yaml", content);
        assert_eq!(
            load(&package, "Configuration/Icons").unwrap_err().message,
            "EXT:my_extension/Configuration/Icons.yaml: unfinished, line 7 of the PHP file has no counterpart: why"
        );
    }
}

#[test]
fn fluid_namespaces_of_extensions() {
    let directory = tempfile::tempdir().unwrap();
    let packages = ["one", "two"].map(|key| {
        let path = directory.path().join(key);
        std::fs::create_dir_all(path.join("Configuration/Fluid")).unwrap();
        let content = format!("shared: ['My\\{key}']\n{key}: ['My\\{key}']\n");
        std::fs::write(path.join("Configuration/Fluid/Namespaces.yaml"), content).unwrap();
        package(key, &format!("{}/", path.display()))
    });
    let configured = json(&serde_json::json!({"shared": ["Configured"], "own": "Single"}));
    let configured = configured.as_array().unwrap().clone();
    let merged = typo3_configuration::merge::fluid_namespaces(&packages, configured).unwrap();
    let expected = json(&serde_json::json!({
        "shared": ["My\\one", "My\\two", "Configured"],
        "one": ["My\\one"],
        "two": ["My\\two"],
        "own": ["Single"],
    }));
    assert_eq!(difference(&merged.into(), &expected), None);
}
