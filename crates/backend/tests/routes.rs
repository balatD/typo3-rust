//! The routes of the packages and their modules, computed from the YAML files, are those
//! `crates/configuration/oracle/InstanceOracleTest.php` recorded of the `Router`.

use std::path::Path;

use serde_json::Value as Json;
use typo3_backend::module::{ModuleRegistry, configurations_from_array};
use typo3_backend::snapshot::php_value;
use typo3_configuration::{merge, packages};
use typo3_php::{Array, Key, Value};

fn php(value: &typo3_configuration::Value) -> Value {
    use typo3_configuration::Value as Site;
    match value {
        Site::Null => Value::Null,
        Site::Bool(value) => Value::Bool(*value),
        Site::Int(value) => Value::Int(*value),
        Site::Float(value) => Value::Float(*value),
        Site::String(value) => Value::from(value.as_str()),
        Site::Array(array) | Site::Object(array) => Value::Array(php_array(array)),
    }
}

fn php_array(array: &typo3_configuration::Array) -> Array {
    array
        .iter()
        .map(|(key, value)| (Key::from(key.to_php_string().as_str()), php(value)))
        .collect()
}

#[test]
fn routes_of_the_packages_and_modules() {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let recorded = std::fs::read_to_string(
        repository.join("crates/configuration/tests/fixtures/instances.json"),
    )
    .unwrap();
    let recorded: Json = serde_json::from_str(&recorded).unwrap();
    let value = |reference: &Json| &recorded["values"][reference[1].as_u64().unwrap() as usize];
    let instances = recorded["instances"].as_object().unwrap();
    assert_eq!(instances.len(), 41);
    for (name, instance) in instances {
        let extensions = instance["packages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|package| {
                let path = value(package)["realPath"].as_str().unwrap();
                let path = repository.join(path.trim_start_matches("/repository/"));
                packages::read(&path).unwrap().unwrap()
            });
        let packages: Vec<_> = packages::sort(extensions.collect())
            .unwrap()
            .into_iter()
            .map(|extension| extension.package)
            .collect();
        let mut routes = php_array(&merge::routes(&packages).unwrap());
        let modules = php_array(&merge::modules(&packages).unwrap());
        ModuleRegistry::new(&configurations_from_array(&modules))
            .add_routes(&mut routes)
            .unwrap();
        let expected = instance["routes"].as_array().unwrap();
        for (position, (identifier, route)) in routes.iter().enumerate() {
            let expected = &expected[position];
            assert_eq!(
                typo3_page_renderer::util::to_string(&identifier.to_value()),
                expected[0].as_str().unwrap(),
                "{name}: position {position}"
            );
            assert_eq!(
                format!("{route:?}"),
                format!("{:?}", php_value(value(expected))),
                "{name}: {}",
                expected[0]
            );
        }
        assert_eq!(routes.len(), expected.len(), "{name}");
    }
}
