//! What an instance consists of, computed from its files: `typo3conf/system/` and the YAML
//! configuration of the active extensions. It has the form of the `instance.json` that PHP
//! records, with `/instance` for the directory of the instance.

use std::collections::HashMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use serde_json::{Map, Value as Json, json};
use typo3_backend::module::{ModuleRegistry, configurations_from_array};
use typo3_configuration::localconf::{self, Site};
use typo3_configuration::packages::{self, Extension};
use typo3_configuration::system::{self, CacheIdentifier};
use typo3_configuration::{
    Array, Instance, TimeZone, Value, load, merge, settings, site_tca, tca, uncalled,
};
use typo3_core::{Package, PackageManager};
use typo3_database::ConnectionParameters;

use crate::{Config, Error, now};

/// The active extensions of an instance, below `typo3conf/system/`: a list of extension keys.
pub const EXTENSIONS_FILE: &str = "typo3conf/system/extensions.yaml";

const INSTANCE: &str = "/instance";

/// The groups of `TYPO3_CONF_VARS` the server reads.
const GROUPS: [&str; 9] = [
    "FE",
    "BE",
    "GFX",
    "SYS",
    "MAIL",
    "EXTENSIONS",
    "EXTCONF",
    "LANG",
    "RTE",
];

fn failed(error: typo3_configuration::Error) -> Error {
    Error(error.message)
}

/// The keys in the list of active extensions, `None` without the file.
pub fn extension_keys(instance: &Path) -> Result<Option<Vec<String>>, Error> {
    let path = instance.join(EXTENSIONS_FILE);
    let failed = |message: &dyn std::fmt::Display| Error(format!("{}: {message}", path.display()));
    let content = match std::fs::read_to_string(&path) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        content => content.map_err(|error| failed(&error))?,
    };
    let value = typo3_site::yaml::parse(&content, false).map_err(|error| failed(&error.message))?;
    let is_key = |key: &&str| {
        !key.is_empty()
            && key
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    };
    let keys = match &value {
        Value::Null => Some(Vec::new()),
        Value::Array(list) if list.is_list() => list
            .values()
            .map(|key| key.as_str().filter(is_key).map(str::to_string))
            .collect(),
        _ => None,
    };
    keys.map(Some)
        .ok_or_else(|| failed(&"expected a list of extension keys"))
}

/// The directories of extensions that are no system extensions, with one directory for each key.
fn other_extensions(config: &Config) -> [PathBuf; 2] {
    [
        config.extensions.clone(),
        config.instance.join("typo3conf/ext"),
    ]
}

/// The active extensions in loading order.
fn activate(config: &Config, keys: &[String]) -> Result<Vec<Extension>, Error> {
    let system = config.repository.join("typo3/sysext");
    let others = other_extensions(config);
    packages::activate(&system, &others.each_ref().map(PathBuf::as_path), keys).map_err(failed)
}

/// The directory of an active extension, `None` if there is none.
pub fn extension_directory(config: &Config, key: &str) -> Option<PathBuf> {
    std::iter::once(config.repository.join("typo3/sysext"))
        .chain(other_extensions(config))
        .map(|directory| directory.join(key))
        .find(|directory| directory.join("composer.json").is_file())
}

/// The directories of the active extensions.
pub fn package_directories(config: &Config) -> Result<Vec<PathBuf>, Error> {
    let environment = load_environment(config)?;
    let packages = environment_packages(&environment).active.into_iter();
    Ok(packages.map(|package| package.path.into()).collect())
}

/// The locales of the system, asked once.
fn locales() -> &'static [String] {
    static LOCALES: OnceLock<Vec<String>> = OnceLock::new();
    LOCALES.get_or_init(|| match Command::new("locale").arg("-a").output() {
        Ok(output) if output.status.success() => {
            system::system_locales(&String::from_utf8_lossy(&output.stdout))
        }
        _ => Vec::new(),
    })
}

/// The path of a package as the instance names it.
fn virtual_path(config: &Config, package: &Package) -> String {
    let system = config.repository.join("typo3/sysext");
    let directory = match Path::new(&package.path).starts_with(system) {
        true => "typo3/sysext",
        false => "typo3conf/ext",
    };
    format!("{INSTANCE}/{directory}/{}/", package.key)
}

/// `Environment::getContext()`.
fn context() -> String {
    std::env::var("TYPO3_CONTEXT")
        .ok()
        .filter(|context| !context.is_empty())
        .unwrap_or_else(|| "Production".into())
}

/// The environment of an instance, from its files or the recording of PHP.
/// The environment of an instance and the parameters of its database.
pub fn load_with_database(config: &Config) -> Result<(Json, ConnectionParameters), Error> {
    match extension_keys(&config.instance)? {
        Some(keys) => assemble_parts(config, &keys),
        None => Ok((
            crate::read_snapshot(config)?,
            crate::database::parameters_of(config, None)?,
        )),
    }
}

pub fn load_environment(config: &Config) -> Result<Json, Error> {
    if let Some(environment) = assemble(config)? {
        return Ok(environment);
    }
    crate::read_snapshot(config)
}

/// The environment of an instance with `typo3conf/system/extensions.yaml`, `None` without.
pub fn assemble(config: &Config) -> Result<Option<Json>, Error> {
    let Some(keys) = extension_keys(&config.instance)? else {
        return Ok(None);
    };
    assemble_with(config, &keys).map(Some)
}

/// `assemble()` with these extensions instead of those in the list.
pub fn assemble_with(config: &Config, keys: &[String]) -> Result<Json, Error> {
    Ok(assemble_parts(config, keys)?.0)
}

/// The columns of an extension in which a record names one other record of its table, such as
/// `tx_container_parent`. Pages are left out: DataHandler copies and deletes what is on them.
fn holding_columns(tca: &Json, extension: &str) -> Vec<(String, String)> {
    let prefix = format!("tx_{}_", extension.replace('_', "").to_lowercase());
    let mut found = Vec::new();
    for (table, definition) in tca.as_object().into_iter().flatten() {
        let columns = definition["columns"].as_object();
        for (name, column) in columns.into_iter().flatten() {
            let config = &column["config"];
            let refers = |key: &str| config[key].as_str() == Some(table);
            let is_single = config["renderType"] == "selectSingle"
                || config["maxitems"] == 1
                || config["maxitems"] == "1";
            let is_relation = config["MM"].is_null()
                && match config["type"].as_str() {
                    Some("select") => refers("foreign_table"),
                    Some("group") => refers("allowed"),
                    _ => false,
                };
            if table != "pages" && name.starts_with(&prefix) && is_relation && is_single {
                found.push((table.clone(), name.clone()));
            }
        }
    }
    found
}

/// The environment, and beside it the database of the settings: its credentials are no part
/// of what the environment hands on.
pub fn assemble_parts(
    config: &Config,
    keys: &[String],
) -> Result<(Json, ConnectionParameters), Error> {
    let extensions = activate(config, keys).map_err(|error| {
        let file = config.instance.join(EXTENSIONS_FILE);
        Error(format!("{}: {error}", file.display()))
    })?;
    let manager = package_manager(&extensions);
    let packages = &manager.active;
    let env: HashMap<String, String> = std::env::vars_os()
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
        .collect();
    let context = context();
    let config_path = config.instance.join("typo3conf");
    let localconf = localconf::create(Site {
        packages: &manager,
        config_path: &config_path.to_string_lossy(),
        context: &context,
        env: &env,
        now: now(),
    })
    .map_err(failed)?;
    localconf.check_authentication_services().map_err(failed)?;
    let uncalled = uncalled::registrations(packages, &localconf).map_err(failed)?;
    let hooks: Map<String, Json> = uncalled::data_handler_hooks(&localconf.conf)
        .into_iter()
        .map(|(hook, classes)| (hook.to_string(), classes.into()))
        .collect();
    let mut conf = localconf.conf;
    let system = config.repository.join("typo3/sysext");
    // `typo3-fluid-typo3` knows those of the system extensions
    let others: Vec<Package> = packages
        .iter()
        .filter(|package| !Path::new(&package.path).starts_with(&system))
        .cloned()
        .collect();
    let namespaces = ["SYS", "fluid", "namespaces"];
    let configured = typo3_configuration::array::at(&conf, &namespaces);
    let configured = configured.and_then(Value::as_array).cloned();
    let merged =
        merge::fluid_namespaces(&others, configured.unwrap_or_default()).map_err(failed)?;
    if !merged.is_empty() {
        typo3_configuration::array::set_at(&mut conf, &namespaces, merged).map_err(failed)?;
    }
    let at = |path: &[&str]| typo3_configuration::array::at(&conf, path).map(to_json);
    let mut tasks = Map::new();
    if let Some(scheduler) = at(&["SC_OPTIONS", "scheduler"]) {
        tasks.insert("SC_OPTIONS".into(), json!({"scheduler": scheduler}));
    }
    // Never the connections, which have the passwords
    if let Some(mapping) = at(&["DB", "TableMapping"]) {
        tasks.insert("DB".into(), json!({"TableMapping": mapping}));
    }
    let meta_tag_hooks: Vec<String> = uncalled::meta_tag_hooks(&conf);
    let page_renderer_hooks = uncalled::page_renderer_hooks(&conf);
    let evaluations = typo3_configuration::array::at(&conf, &["SC_OPTIONS", "tce", "formevals"]);
    let evaluations = evaluations.map_or_else(|| json!({}), to_json);
    require_encryption_key(&conf, &config_path)?;
    let database = typo3_configuration::array::at(&conf, &["DB", "Connections", "Default"]);
    let database = crate::database::parameters_of(config, database.map(to_json).as_ref())?;
    let instance = Instance {
        packages: &manager,
        conf: &conf,
        now: now(),
        timezone: time_zone(&conf)?,
        locales: locales(),
        env: &env,
        context: &context,
    };

    let paths: Vec<String> = packages
        .iter()
        .map(|package| virtual_path(config, package))
        .collect();
    let list = extensions
        .iter()
        .zip(&paths)
        .map(|(extension, path)| {
            let package = &extension.package;
            let modules = load(package, "Configuration/JavaScriptModules").map_err(failed)?;
            Ok(json!({
                "key": package.key,
                "composerName": package.composer_name,
                "version": extension.version,
                "path": path,
                "realPath": package.path,
                "javaScriptModules": to_json(&modules.unwrap_or(Value::Null)),
            }))
        })
        .collect::<Result<Vec<_>, Error>>()?;

    let tca = to_json(&tca::create(instance).map_err(failed)?.into());
    let uncalled: Vec<Json> = uncalled
        .iter()
        .map(|registration| {
            json!({
                "extension": registration.extension,
                "kind": registration.kind,
                "class": registration.class,
                "isCheck": registration.is_check,
            })
        })
        .collect();
    let holders: Map<String, Json> = packages
        .iter()
        .map(|package| (package.key.clone(), holding_columns(&tca, &package.key)))
        .filter(|(_, columns)| !columns.is_empty())
        .map(|(key, columns)| (key, json!(columns)))
        .collect();
    let modules = modules(packages, &paths)?;
    let mut routes = php_array(&merge::routes(packages).map_err(failed)?);
    ModuleRegistry::new(&configurations_from_array(&php_array(&modules)))
        .add_routes(&mut routes)
        .map_err(|error| Error(format!("backend modules: {error}")))?;
    let middlewares: Map<String, Json> = merge::middlewares(packages)
        .map_err(failed)?
        .iter()
        .map(|(stack, middlewares)| (stack.to_php_string(), to_json(middlewares)))
        .collect();
    let identifier =
        system::packages_identifier(extensions.iter().zip(&paths).map(|(extension, path)| {
            (&*extension.package.key, &*extension.version, path.as_str())
        }));
    let identifier = CacheIdentifier {
        project_path: INSTANCE,
        packages: &identifier,
    };
    let mut environment = json!({
        "projectPath": INSTANCE,
        "publicPath": INSTANCE,
        "labelsPath": system::labels_path(INSTANCE),
        "context": context,
        "packages": list,
        "middlewares": middlewares,
        "routes": php_json(&typo3_php::Value::Array(routes)),
        "modules": to_json(&modules.into()),
        "backendIconsCacheIdentifier": identifier.backend_icons(),
        "javaScriptLanguageDomainCacheIdentifier": identifier.javascript_language_domain(),
        "tca": tca,
        "siteTca": to_json(&site_tca(instance).map_err(failed)?.into()),
        "confVars": conf_vars(&conf),
        "codeEditor": to_json(&merge::code_editor(packages).map_err(failed)?.into()),
        "persistenceClasses":
            to_json(&merge::persistence_classes(packages).map_err(failed)?.into()),
        "maxUploadFileSize": max_request_size(&conf)? / 1024,
        "maxRequestSize": max_request_size(&conf)?,
        "uncalled": uncalled,
        "dataHandlerHooks": hooks,
        "metaTagHooks": meta_tag_hooks,
        "evaluations": evaluations,
    });
    if !tasks.is_empty() {
        environment["taskConfiguration"] = tasks.into();
    }
    if page_renderer_hooks.iter().any(|hooks| !hooks.is_empty()) {
        environment["pageRendererHooks"] = json!(page_renderer_hooks);
    }
    if !holders.is_empty() {
        environment["holders"] = holders.into();
    }
    if skips_unsupported_content(&conf)? {
        environment["skipUnsupportedContent"] = true.into();
    }
    Ok((environment, database))
}

/// The active packages of an environment, with their real directories.
pub fn environment_packages(environment: &Json) -> PackageManager {
    let packages = environment["packages"].as_array().into_iter().flatten();
    PackageManager {
        active: packages
            .map(|package| Package {
                key: package["key"].as_str().unwrap_or_default().to_string(),
                composer_name: package["composerName"].as_str().map(str::to_string),
                path: package["realPath"].as_str().unwrap_or_default().to_string(),
            })
            .collect(),
    }
}

fn package_manager(extensions: &[Extension]) -> PackageManager {
    PackageManager {
        active: extensions
            .iter()
            .map(|extension| extension.package.clone())
            .collect(),
    }
}

/// Without a key everybody could sign tokens and sessions.
fn require_encryption_key(conf: &Array, config_path: &Path) -> Result<(), Error> {
    let key = conf
        .get("SYS")
        .and_then(|system| system.get("encryptionKey"));
    match key {
        Some(Value::String(key)) if !key.is_empty() => Ok(()),
        _ => Err(Error(format!(
            "{}/system/settings.yaml: SYS.encryptionKey is missing",
            config_path.display()
        ))),
    }
}

/// `date_default_timezone_get()`.
fn time_zone(conf: &Array) -> Result<TimeZone, Error> {
    let name = conf
        .get("SYS")
        .and_then(|system| system.get("phpTimeZone"))
        .map(Value::to_php_string)
        .filter(|name| !name.is_empty());
    let name = name.unwrap_or_default();
    typo3_php::datetime::configured_timezone(&name).ok_or_else(|| {
        Error(format!(
            "SYS.phpTimeZone \"{name}\" is no time zone; \"Europe/Berlin\" would be one"
        ))
    })
}

/// The setting `SERVER.maxRequestSize` in MiB as bytes.
fn max_request_size(conf: &Array) -> Result<usize, Error> {
    let size = conf
        .get("SERVER")
        .and_then(|server| server.get("maxRequestSize"));
    match size {
        None => Ok(crate::MAX_REQUEST_SIZE),
        Some(Value::Int(size @ 1..=4096)) => Ok(*size as usize * 1024 * 1024),
        Some(_) => Err(Error(
            "settings.yaml: SERVER.maxRequestSize is a number of MiB from 1 to 4096".into(),
        )),
    }
}

/// `SERVER.skipUnsupportedContent`: whether content elements that need PHP code are left out,
/// instead of pages with them.
fn skips_unsupported_content(conf: &Array) -> Result<bool, Error> {
    let server = conf.get("SERVER");
    match server.and_then(|server| server.get("skipUnsupportedContent")) {
        None => Ok(false),
        Some(Value::Bool(skips)) => Ok(*skips),
        Some(_) => Err(Error(
            "settings.yaml: SERVER.skipUnsupportedContent is true or false".into(),
        )),
    }
}

fn modules(packages: &[Package], paths: &[String]) -> Result<Array, Error> {
    let modules = merge::modules(packages).map_err(failed)?;
    Ok(modules
        .into_iter()
        .map(|(identifier, mut module)| {
            if let Value::Array(module) = &mut module
                && let Some(position) = packages.iter().position(|package| {
                    module.get("absolutePackagePath").and_then(Value::as_str) == Some(&package.path)
                })
            {
                module.insert("absolutePackagePath", paths[position].as_str().into());
            }
            (identifier, module)
        })
        .collect())
}

fn conf_vars(conf: &Array) -> Json {
    GROUPS
        .into_iter()
        .map(|group| {
            let value = conf.get(group).map_or(json!([]), to_json);
            (group.to_string(), value)
        })
        .collect::<Map<_, _>>()
        .into()
}

/// A value of the configuration as JSON.
pub fn to_json(value: &Value) -> Json {
    match value {
        Value::Null => Json::Null,
        Value::Bool(value) => (*value).into(),
        Value::Int(value) => (*value).into(),
        Value::Float(value) => (*value).into(),
        Value::String(value) => value.as_str().into(),
        Value::Array(array) if array.is_list() => array.values().map(to_json).collect(),
        Value::Array(array) | Value::Object(array) => array
            .iter()
            .map(|(key, value)| (key.to_php_string(), to_json(value)))
            .collect::<Map<_, _>>()
            .into(),
    }
}

fn php_array(array: &Array) -> typo3_php::Array {
    array
        .iter()
        .map(|(key, value)| {
            let value = typo3_backend::snapshot::php_value(&to_json(value));
            (typo3_php::Key::from(key.to_php_string()), value)
        })
        .collect()
}

fn php_json(value: &typo3_php::Value) -> Json {
    use typo3_php::Value;
    match value {
        Value::Null | Value::Object(_) => Json::Null,
        Value::Bool(value) => (*value).into(),
        Value::Int(value) => (*value).into(),
        Value::Float(value) => (*value).into(),
        Value::String(value) => String::from_utf8_lossy(value).into(),
        Value::Array(array) if typo3_php::standard::array_is_list(array) => {
            array.values().map(php_json).collect()
        }
        Value::Array(array) => array
            .iter()
            .map(|(key, value)| (key_string(key), php_json(value)))
            .collect::<Map<_, _>>()
            .into(),
    }
}

fn key_string(key: &typo3_php::Key) -> String {
    match key {
        typo3_php::Key::Int(key) => key.to_string(),
        typo3_php::Key::String(key) => String::from_utf8_lossy(key).into_owned(),
    }
}

/// Gives an instance that has only the `instance.json` of PHP the files this module reads:
/// `settings.yaml` with the encryption key, links to extensions that lie elsewhere in the checkout,
/// and at last the list of extensions, after which `instance.json` is not used any more. It stays.
/// `known` are the keys below `config.extensions`. Returns false when there is nothing to do.
pub fn migrate(config: &Config, known: &[String]) -> Result<bool, Error> {
    if extension_keys(&config.instance)?.is_some() {
        return Ok(false);
    }
    let snapshot = crate::read_snapshot(config)?;
    let mut keys = Vec::new();
    for package in snapshot["packages"].as_array().into_iter().flatten() {
        let text = |name: &str| package[name].as_str().unwrap_or_default();
        let key = text("key");
        if packages::REQUIRED.contains(&key) {
            continue;
        }
        keys.push(key.to_string());
        let is_system = config.repository.join("typo3/sysext").join(key).is_dir();
        if !is_system && !known.iter().any(|other| other == key) {
            link_extension(config, key, Path::new(text("realPath")))?;
        }
    }
    let extensions = activate(config, &keys)?;
    let site_context = snapshot["context"].as_str().unwrap_or("Production");
    settings::write(
        Site {
            packages: &package_manager(&extensions),
            config_path: &config.instance.join("typo3conf").to_string_lossy(),
            context: site_context,
            env: &HashMap::new(),
            now: now(),
        },
        &snapshot["confVars"],
    )
    .map_err(failed)?;
    // Only an instance that works leaves the recording
    assemble_with(config, &keys)?;
    write_extension_keys(&config.instance, &keys)?;
    Ok(true)
}

fn link_extension(config: &Config, key: &str, target: &Path) -> Result<(), Error> {
    let directory = config.instance.join("typo3conf/ext");
    let link = directory.join(key);
    if link.exists() {
        return Ok(());
    }
    let error = |error: std::io::Error| Error(format!("{}: {error}", link.display()));
    let target = target
        .canonicalize()
        .map_err(|error| Error(format!("{}: {error}", target.display())))?;
    std::fs::create_dir_all(&directory).map_err(error)?;
    std::os::unix::fs::symlink(target, &link).map_err(error)
}

/// Writes the list of active extensions.
pub fn write_extension_keys(instance: &Path, keys: &[String]) -> Result<(), Error> {
    let path = instance.join(EXTENSIONS_FILE);
    let error = |error: std::io::Error| Error(format!("{}: {error}", path.display()));
    let mut content = String::from(
        "# The active extensions. core, backend, frontend, extbase, fluid and the system extensions\n# others require are always active.\n",
    );
    if keys.is_empty() {
        content += "[]\n";
    }
    for key in keys {
        content += &format!("- {key}\n");
    }
    std::fs::create_dir_all(path.parent().unwrap_or(instance)).map_err(error)?;
    let new = path.with_extension("yaml.new");
    std::fs::write(&new, content).map_err(error)?;
    std::fs::rename(&new, &path).map_err(error)
}
