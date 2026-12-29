//! What `InstanceOracleTest.php` recorded of instances with different extensions, computed from
//! the YAML files.

mod common;

use std::path::{Path, PathBuf};

use common::{difference, json};
use typo3_configuration::packages::{self, Extension};
use typo3_configuration::system::{self, CacheIdentifier};
use typo3_configuration::{Array, Error, Key, TimeZone, Value, load, merge, site_tca};
use typo3_core::{Environment, Package, PackageManager};
use typo3_page_renderer::javascript::{compute_import_maps, import_map_bust};
use typo3_page_renderer::resource::VersionNumberInFilename;

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

struct Instance {
    name: String,
    recorded: serde_json::Value,
}

impl Instance {
    /// The recorded entry, references replaced by the values.
    fn expected(&self, values: &[Value], path: &[&str]) -> Value {
        let mut references = &self.recorded;
        for name in path {
            references = &references[name];
        }
        let references = references.as_array().unwrap();
        Value::Array(
            references
                .iter()
                .map(|reference| {
                    let index = reference[1].as_u64().unwrap() as usize;
                    let key = match &reference[0] {
                        serde_json::Value::Number(key) => Key::from(key.as_i64().unwrap()),
                        key => Key::from(key.as_str().unwrap()),
                    };
                    (key, values[index].clone())
                })
                .collect(),
        )
    }

    /// The extensions of the instance in another order than recorded.
    fn extensions(&self, values: &[Value]) -> Vec<Extension> {
        let Value::Array(packages) = self.expected(values, &["packages"]) else {
            unreachable!()
        };
        let mut extensions: Vec<Extension> = packages
            .values()
            .map(|package| {
                let path = package.get("realPath").unwrap().to_php_string();
                let path = path.strip_prefix("/repository/").unwrap();
                packages::read(repository().join(path.trim_end_matches('/')).as_path())
                    .unwrap()
                    .unwrap()
            })
            .collect();
        extensions.reverse();
        extensions
    }
}

fn instances() -> (Vec<Instance>, Vec<Value>) {
    let recorded: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/instances.json")).unwrap();
    let instances = recorded["instances"].as_object().unwrap();
    assert_eq!(instances.len(), 41);
    let values = recorded["values"].as_array().unwrap();
    (
        instances
            .iter()
            .map(|(name, recorded)| Instance {
                name: name.clone(),
                recorded: recorded.clone(),
            })
            .collect(),
        values.iter().map(json).collect(),
    )
}

fn assert_same(name: &str, actual: &Value, expected: &Value) {
    if let Some(difference) = difference(actual, expected) {
        panic!("{name}{difference}");
    }
}

/// Compares a value of all instances.
fn compare(path: &[&str], compute: impl Fn(&[Package]) -> Result<Array, Error>) {
    let (instances, values) = instances();
    for instance in &instances {
        let packages = sorted(instance, &values);
        let actual = compute(&packages)
            .unwrap_or_else(|error| panic!("{} {path:?}: {error}", instance.name));
        let name = format!("{} {}", instance.name, path.join("/"));
        assert_same(
            &name,
            &Value::Array(actual),
            &instance.expected(&values, path),
        );
    }
}

fn sorted(instance: &Instance, values: &[Value]) -> Vec<Package> {
    packages::sort(instance.extensions(values))
        .unwrap()
        .into_iter()
        .map(|extension| extension.package)
        .collect()
}

fn member(array: Array, key: &str) -> Array {
    match array.get(key) {
        Some(Value::Array(member)) => member.clone(),
        _ => Array::new(),
    }
}

#[test]
fn packages_have_the_versions_and_the_order_of_the_package_manager() {
    let (instances, values) = instances();
    for instance in &instances {
        let extensions = packages::sort(instance.extensions(&values)).unwrap();
        let actual = extensions
            .iter()
            .map(|extension| {
                let name = extension.package.composer_name.as_deref();
                let description = [
                    ("composerName", name.map_or(Value::Null, Value::from)),
                    ("version", Value::from(extension.version.as_str())),
                ];
                let description = description
                    .into_iter()
                    .map(|(key, value)| (Key::from(key), value))
                    .collect();
                (
                    Key::from(extension.package.key.as_str()),
                    Value::Array(description),
                )
            })
            .collect();
        let Value::Array(expected) = instance.expected(&values, &["packages"]) else {
            unreachable!()
        };
        let expected = expected
            .into_iter()
            .map(|(key, mut package)| {
                let package_values = package.as_array_mut().unwrap();
                package_values.remove("path");
                package_values.remove("realPath");
                (key, package)
            })
            .collect();
        assert_same(
            &instance.name,
            &Value::Array(actual),
            &Value::Array(expected),
        );
        let order: Vec<&str> = extensions
            .iter()
            .map(|extension| extension.package.key.as_str())
            .collect();
        assert_eq!(
            serde_json::json!(order),
            instance.recorded["packageManagerOrder"],
            "{}",
            instance.name
        );
    }
}

#[test]
fn middlewares() {
    let (instances, values) = instances();
    for instance in &instances {
        let stacks = merge::middlewares(&sorted(instance, &values)).unwrap();
        let recorded = instance.recorded["middlewares"].as_object().unwrap();
        let names: Vec<String> = stacks.keys().map(Key::to_php_string).collect();
        assert!(
            names.iter().eq(recorded.keys()),
            "{}: {names:?}",
            instance.name
        );
        for (stack, middlewares) in stacks.iter() {
            let stack = stack.to_php_string();
            assert_same(
                &format!("{} {stack}", instance.name),
                middlewares,
                &instance.expected(&values, &["middlewares", &stack]),
            );
        }
    }
}

#[test]
fn modules() {
    let (instances, values) = instances();
    for instance in &instances {
        let packages = sorted(instance, &values);
        let recorded = instance.expected(&values, &["packages"]);
        let modules = merge::modules(&packages)
            .unwrap()
            .into_iter()
            .map(|(identifier, mut module)| {
                // The instance has links to the packages
                let module_values = module.as_array_mut().unwrap();
                let path = module_values.get("absolutePackagePath").unwrap();
                let package = packages
                    .iter()
                    .find(|package| Some(package.path.as_str()) == path.as_str())
                    .unwrap();
                let path = recorded.get(package.key.as_str()).unwrap().get("path");
                module_values.insert("absolutePackagePath", path.unwrap().clone());
                (identifier, module)
            })
            .collect();
        assert_same(
            &instance.name,
            &Value::Array(modules),
            &instance.expected(&values, &["modules"]),
        );
    }
}

#[test]
fn code_editor() {
    for key in ["modes", "addons"] {
        compare(&["codeEditor", key], |packages| {
            merge::code_editor(packages).map(|configuration| member(configuration, key))
        });
    }
}

#[test]
fn persistence_classes() {
    compare(&["persistenceClasses"], merge::persistence_classes);
}

#[test]
fn content_security_policies() {
    compare(
        &["contentSecurityPolicies"],
        merge::content_security_policies,
    );
}

#[test]
fn site_configuration_tables() {
    let (instances, values) = instances();
    // The container of the recording has no command "locale"
    let locales = system::system_locales("");
    for instance in &instances {
        let mut active = sorted(instance, &values);
        for package in &mut active {
            // The test extensions of the backend have no YAML files
            if package.key.starts_with("test_configoverride_") {
                package.path = format!(
                    "{}/tests/fixtures/Extensions/{}/",
                    env!("CARGO_MANIFEST_DIR"),
                    package.key
                );
            }
        }
        let tca = site_tca(typo3_configuration::Instance {
            packages: &PackageManager { active },
            conf: &Array::new(),
            now: 0,
            timezone: TimeZone::Utc,
            locales: &locales,
            env: &Default::default(),
            context: "Production",
        })
        .unwrap();
        assert_same(
            &instance.name,
            &Value::Array(tca),
            &instance.expected(&values, &["siteTca"]),
        );
    }
}

fn php_value(value: &Value) -> typo3_php::Value {
    match value {
        Value::Null => typo3_php::Value::Null,
        Value::Bool(value) => typo3_php::Value::Bool(*value),
        Value::Int(value) => typo3_php::Value::Int(*value),
        Value::Float(value) => typo3_php::Value::Float(*value),
        Value::String(value) => typo3_php::Value::from(value.as_str()),
        Value::Array(array) | Value::Object(array) => typo3_php::Value::Array(php_array(array)),
    }
}

fn php_array(array: &Array) -> typo3_php::Array {
    array
        .iter()
        .map(|(key, value)| {
            let key = typo3_php::Key::from(key.to_php_string().as_str());
            (key, php_value(value))
        })
        .collect()
}

#[test]
fn import_maps() {
    let (instances, values) = instances();
    for instance in &instances {
        let mut environment = Environment {
            project_path: "/instance".into(),
            public_path: "/instance".into(),
            mounts: Vec::new(),
            mtimes: Default::default(),
        };
        let recorded = instance.expected(&values, &["packages"]);
        let extensions = packages::sort(instance.extensions(&values)).unwrap();
        let packages = extensions
            .iter()
            .map(|extension| {
                let package = &extension.package;
                let recorded = recorded.get(package.key.as_str()).unwrap();
                let path = recorded.get("path").unwrap().to_php_string();
                environment
                    .mounts
                    .push((path.clone(), PathBuf::from(&package.path)));
                let mut result = typo3_page_renderer::resource::Package::extension(
                    &package.key,
                    package.composer_name.as_deref(),
                    &path,
                    &extension.version,
                    &environment,
                );
                result.javascript_modules = load(package, "Configuration/JavaScriptModules")
                    .unwrap()
                    .map(|modules| php_array(modules.as_array().unwrap()));
                result
            })
            .collect();
        let resources = typo3_page_renderer::SystemResources {
            environment,
            packages,
            files: Default::default(),
            storages: Vec::new(),
            fileadmin_dir: "fileadmin/".into(),
            version_number_in_filename: VersionNumberInFilename {
                frontend: false,
                backend: false,
            },
        };
        let bust = import_map_bust(&resources, b"i-am-not-a-secure-encryption-key", None);
        assert_eq!(
            bust, instance.recorded["importMapBust"],
            "{}",
            instance.name
        );
        let actual = compute_import_maps(&resources, Some("{bust}"))
            .into_iter()
            .map(|(key, map)| (typo3_php::Key::from(key), typo3_php::Value::Array(map)))
            .collect();
        let expected = php_value(&instance.expected(&values, &["importMaps"]));
        let actual = typo3_php::Value::Array(actual);
        assert!(
            format!("{actual:?}") == format!("{expected:?}"),
            "{}",
            instance.name
        );
    }
}

#[test]
fn cache_identifiers() {
    for instance in instances().0 {
        let recorded = &instance.recorded["identifiers"];
        let packages = recorded["packages"].as_str().unwrap();
        assert_eq!(
            system::labels_path("/instance"),
            instance.recorded["labelsPath"]
        );
        let identifier = CacheIdentifier {
            project_path: "/instance",
            packages,
        };
        assert_eq!(identifier.backend_icons(), recorded["backendIcons"]);
        assert_eq!(
            identifier.javascript_language_domain(),
            recorded["javaScriptLanguageDomain"]
        );
    }
}

fn recorded_system() -> serde_json::Value {
    serde_json::from_str(include_str!("fixtures/system.json")).unwrap()
}

#[test]
fn configuration_of_the_system() {
    let recorded = recorded_system();
    let core = common::package("core", "/missing/");
    for case in recorded["configurations"].as_array().unwrap() {
        let Value::Array(settings) = json(&case["settings"]) else {
            unreachable!()
        };
        let actual = system::configuration(&core, &settings).unwrap();
        assert_same(
            case["name"].as_str().unwrap(),
            &Value::Array(actual),
            &json(&case["configuration"]),
        );
    }
}

#[test]
fn locales_of_the_system() {
    for case in recorded_system()["locales"].as_array().unwrap() {
        let output = case["output"].as_str().unwrap_or_default();
        let expected: Vec<&str> = case["locales"]
            .as_array()
            .unwrap()
            .iter()
            .map(|locale| locale.as_str().unwrap())
            .collect();
        assert_eq!(system::system_locales(output), expected, "{output:?}");
    }
}

#[test]
fn the_identifier_of_the_packages_depends_on_each_part() {
    let identifiers = [
        vec![("a", "1", "/a/")],
        vec![("b", "1", "/a/")],
        vec![("a", "2", "/a/")],
        vec![("a", "1", "/b/")],
        vec![("a", "1", "/a/"), ("b", "1", "/b/")],
        vec![("b", "1", "/b/"), ("a", "1", "/a/")],
    ]
    .map(system::packages_identifier);
    for (position, identifier) in identifiers.iter().enumerate() {
        assert!(!identifiers[..position].contains(identifier));
    }
}
