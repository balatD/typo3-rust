//! Instances from a JSON snapshot of a PHP instance, as the oracles and the demo instance
//! record it: packages, TCA, `TYPO3_CONF_VARS`, paths and backend data.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use serde_json::Value as Json;
use typo3_configuration::uncalled::Registration;
use typo3_core::{Environment, Package, Tca};
use typo3_database::Connection;
use typo3_frontend::InstanceConfiguration;

use crate::instance::{BackendConfiguration, SystemInformation};

/// A JSON value as PHP value: lists keep integer keys, numeric object keys become integers.
pub fn php_value(json: &Json) -> typo3_php::Value {
    match json {
        Json::Null => typo3_php::Value::Null,
        Json::Bool(b) => typo3_php::Value::Bool(*b),
        Json::Number(n) => n.as_i64().map_or_else(
            || typo3_php::Value::Float(n.as_f64().unwrap_or(0.0)),
            typo3_php::Value::Int,
        ),
        Json::String(s) => typo3_php::Value::from(s.as_str()),
        Json::Array(list) => typo3_php::Value::Array(list.iter().map(php_value).collect()),
        Json::Object(object) => typo3_php::Value::Array(php_array(object)),
    }
}

/// A JSON object as PHP array.
pub fn php_array(object: &serde_json::Map<String, Json>) -> typo3_php::Array {
    object
        .iter()
        .map(|(key, value)| (typo3_php::Key::from_bytes(key.as_bytes()), php_value(value)))
        .collect()
}

fn object_array(json: &Json) -> typo3_php::Array {
    json.as_object().map(php_array).unwrap_or_default()
}

fn string(json: &Json) -> String {
    json.as_str().unwrap_or_default().to_string()
}

/// `array_replace_recursive()` of JSON objects.
pub fn replace_recursive(base: &mut Json, replacement: &Json) {
    match (base, replacement) {
        (Json::Object(base), Json::Object(replacement)) => {
            for (key, value) in replacement {
                match base.get_mut(key) {
                    Some(existing) if existing.is_object() && value.is_object() => {
                        replace_recursive(existing, value)
                    }
                    _ => {
                        base.insert(key.clone(), value.clone());
                    }
                }
            }
        }
        (_, Json::Array(list)) if list.is_empty() => {}
        (base, replacement) => *base = replacement.clone(),
    }
}

/// The configurations of an instance whose paths the snapshot names `/instance` (mapped to
/// `instance_directory`) and `/repository` (mapped to `repository`).
pub fn configurations(
    environment: &Json,
    repository: &Path,
    instance_directory: &Path,
    connection: Connection,
    boot_time: i64,
) -> (InstanceConfiguration, BackendConfiguration) {
    let root = repository.to_string_lossy().into_owned();
    let mut mounts = vec![("/instance/".to_string(), instance_directory.to_path_buf())];
    let mut packages = Vec::new();
    let mut javascript_modules = HashMap::new();
    let mut package_versions = HashMap::new();
    for package in environment["packages"].as_array().into_iter().flatten() {
        let path = string(&package["path"]);
        let real = string(&package["realPath"]);
        let real = match real.strip_prefix("/repository") {
            Some(rest) => format!("{root}{rest}"),
            None => match real.strip_prefix("/instance") {
                Some(rest) => format!("{}{rest}", instance_directory.to_string_lossy()),
                None => real,
            },
        };
        mounts.push((path.clone(), PathBuf::from(real)));
        let key = string(&package["key"]);
        if let Some(modules) = package["javaScriptModules"].as_object() {
            javascript_modules.insert(key.clone(), php_array(modules));
        }
        package_versions.insert(key.clone(), string(&package["version"]));
        packages.push(Package {
            key,
            composer_name: package["composerName"].as_str().map(str::to_string),
            path,
        });
    }
    mounts.sort_by_key(|mount| std::cmp::Reverse(mount.0.len()));
    // the times a recording names for files of the repository and of the instance
    let mtimes = environment["mtimes"].as_object().into_iter().flatten();
    let mtimes = mtimes
        .filter_map(|(path, mtime)| {
            let real = match path.strip_prefix("/repository/") {
                Some(rest) => repository.join(rest),
                None => instance_directory.join(path.strip_prefix("/instance/")?),
            };
            Some((real, mtime.as_u64()?))
        })
        .collect();
    let conf = &environment["confVars"];
    let instance = InstanceConfiguration {
        environment: Environment {
            project_path: string(&environment["projectPath"]),
            public_path: string(&environment["publicPath"]),
            mounts,
            mtimes: std::sync::Arc::new(mtimes),
        },
        application_context: string(&environment["context"]),
        packages,
        tca: Tca::new(environment["tca"].as_object().cloned().unwrap_or_default()),
        connection,
        frontend: object_array(&conf["FE"]),
        system: object_array(&conf["SYS"]),
        backend: object_array(&conf["BE"]),
        env: HashMap::new(),
        boot_time,
    };
    let import_maps = environment["importMaps"].as_object().map(|maps| {
        maps.iter()
            .map(|(package, map)| (package.clone(), object_array(map)))
            .collect()
    });
    let backend = BackendConfiguration {
        cli: false,
        graphics: object_array(&conf["GFX"]),
        case_sensitive_file_system: false,
        items_processors: HashMap::new(),
        http_client: None,
        uncalled: uncalled(environment),
        missing_processor: None,
        backend: object_array(&conf["BE"]),
        extensions: object_array(&conf["EXTENSIONS"]),
        extconf: object_array(&conf["EXTCONF"]),
        lang: object_array(&conf["LANG"]),
        rte: object_array(&conf["RTE"]),
        code_editor: object_array(&environment["codeEditor"]),
        max_upload_file_size: environment["maxUploadFileSize"].as_i64().unwrap_or(0),
        labels_path: string(&environment["labelsPath"]),
        routes: object_array(&environment["routes"]),
        javascript_modules,
        package_versions,
        import_maps,
        backend_icons_cache_identifier: string(&environment["backendIconsCacheIdentifier"]),
        javascript_language_domain_cache_identifier: string(
            &environment["javaScriptLanguageDomainCacheIdentifier"],
        ),
        modules: environment["modules"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(identifier, configuration)| (identifier.clone(), object_array(configuration)))
            .collect(),
        site_tca: Tca::new(
            environment["siteTca"]
                .as_object()
                .cloned()
                .unwrap_or_default(),
        ),
        system_information: SystemInformation {
            timezone: match conf["SYS"]["phpTimeZone"].as_str().unwrap_or_default() {
                "" => "UTC".into(),
                timezone => timezone.to_string(),
            },
            ..system_information(&environment["systemInformation"])
        },
    };
    (instance, backend)
}

/// What extensions register and no Rust code calls, `None` in a recording of PHP.
pub fn uncalled(environment: &Json) -> Option<Vec<Registration>> {
    let registrations = environment["uncalled"].as_array()?.iter();
    let holders = holders(environment);
    let registrations = registrations.map(|registration| {
        let mut registration = Registration {
            extension: string(&registration["extension"]),
            kind: string(&registration["kind"]),
            class: string(&registration["class"]),
            is_check: registration["isCheck"].as_bool().unwrap_or(true),
            holds: Vec::new(),
        };
        if registration.may_hold() {
            let columns = holders.get(&registration.extension);
            registration.holds = columns.cloned().unwrap_or_default();
        }
        registration
    });
    Some(registrations.collect())
}

/// Table and column, by extension, in which a record names the one it belongs to.
pub fn holders(environment: &Json) -> BTreeMap<String, Vec<(String, String)>> {
    serde_json::from_value(environment["holders"].clone()).unwrap_or_default()
}

/// The extensions and plugin registrations of a snapshot for [`Instance::set_extbase`].
///
/// [`Instance::set_extbase`]: typo3_frontend::Instance::set_extbase
pub fn extbase(
    environment: &Json,
    extensions: impl IntoIterator<Item = typo3_extbase::Extension>,
) -> typo3_frontend::ExtbaseSettings {
    let variables = &environment["confVars"];
    let mut settings = typo3_frontend::ExtbaseSettings::new(
        extensions,
        object_array(&variables["EXTCONF"]),
        object_array(&environment["persistenceClasses"]),
    );
    for section in ["MAIL", "EXTENSIONS", "RTE"] {
        if variables[section].is_object() {
            let configuration = object_array(&variables[section]);
            settings.other_configuration.insert(section, configuration);
        }
    }
    // Only what tasks need: neither the connections nor other hooks
    for section in ["SC_OPTIONS", "DB"] {
        if environment["taskConfiguration"][section].is_object() {
            let configuration = object_array(&environment["taskConfiguration"][section]);
            settings.other_configuration.insert(section, configuration);
        }
    }
    let hooks = environment["metaTagHooks"].as_array().into_iter().flatten();
    settings.page_renderer_hooks =
        serde_json::from_value(environment["pageRendererHooks"].clone()).unwrap_or_default();
    settings.meta_tag_hooks = hooks.filter_map(Json::as_str).map(str::to_string).collect();
    let registry = settings.registry.clone();
    let hooks = |list: &str| {
        let classes = environment["dataHandlerHooks"][list].as_array();
        let classes = classes.into_iter().flatten().filter_map(Json::as_str);
        classes
            .filter_map(|class| registry.data_handler_hook(class))
            .collect()
    };
    let section = |name: &str| match settings.other_configuration.get(&name.into()) {
        Some(typo3_php::Value::Array(section)) => section.clone(),
        _ => typo3_php::Array::new(),
    };
    let instance = typo3_datahandler::HookInstance {
        options: section("SC_OPTIONS"),
        extensions: section("EXTENSIONS"),
        registry: Some(registry.clone()),
    };
    let mut cmdmap: Vec<_> = hooks("processCmdmapClass");
    // It sees the commands the others leave
    cmdmap.extend(crate::records_together::guard(environment, &registry));
    settings.data_handler_hooks = typo3_extbase::DataHandlerHooks {
        instance,
        datamap: hooks("processDatamapClass"),
        cmdmap,
        access_list: hooks("checkModifyAccessList"),
        clear_cache: hooks("clearCachePostProc"),
        evaluations: registry
            .evaluations()
            .iter()
            .filter(|(class, _)| environment["evaluations"][class].is_string())
            .cloned()
            .collect(),
    };
    // The resolver has the innermost middleware first; recordings of PHP may have no classes
    let middlewares = environment["middlewares"]["frontend"].as_object();
    let middlewares = middlewares.into_iter().flatten().rev();
    settings.middlewares = middlewares
        .map(|(identifier, class)| (identifier.clone(), string(class)))
        .collect();
    settings
}

/// The recorded `systemInformation`, the port's own values when the snapshot has none.
fn system_information(json: &Json) -> SystemInformation {
    if !json.is_object() {
        return SystemInformation::default();
    }
    SystemInformation {
        php_version: string(&json["phpVersion"]),
        operating_system: string(&json["operatingSystem"]),
        operating_system_family: string(&json["operatingSystemFamily"]),
        web_server: string(&json["webServer"]),
        debuggers: json["debuggers"]
            .as_array()
            .into_iter()
            .flatten()
            .map(string)
            .collect(),
        databases: json["databases"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(name, version)| (name.clone(), string(version)))
            .collect(),
        composer_mode: json["composerMode"].as_bool().unwrap_or(false),
        timezone: "UTC".to_string(),
    }
}
