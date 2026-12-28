//! `Mvc\Configuration`: the YAML configuration of all extensions (`FormYamlCollector`,
//! `YamlSource`, `ConfigurationManager`, `TypoScriptService`).

use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use typo3_core::{Environment, PackageManager};
use typo3_extbase::configuration::to_typoscript_array;
use typo3_extbase::{Error, Extbase, Result};
use typo3_fluid_typo3::context::Request;
use typo3_fluid_typo3::link::site_array_to_php;
use typo3_fluid_typo3::php::{to_int, value_to_string};
use typo3_page_renderer::page_title::convert_typoscript_array_to_plain_array;
use typo3_page_renderer::util::merge_recursive_with_overrule;
use typo3_php::array::ArrayPath;
use typo3_php::standard::array_replace_recursive;
use typo3_php::{Array, Key, Value};
use typo3_site::yaml_loader::{PROCESS_IMPORTS, PROCESS_PLACEHOLDERS, YamlFileLoader};

use crate::array::{
    convert_boolean_strings, isset, key_string, remove_null_values, sort_integer_keys,
    sort_integer_keys_recursive,
};
use crate::{class, inheritance};

/// `FormYamlConfiguration`: a form set of an extension.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormSet {
    /// "EXT:my_extension/Configuration/Form/MySet/config.yaml"
    pub path: String,
    /// Sets with a lower priority are loaded earlier.
    pub priority: i64,
    /// The "name" in the file, empty without one.
    pub name: String,
}

/// The form sets and the merged configuration by the files it comes from, until the instance
/// boots again.
#[derive(Default)]
pub(crate) struct Cache {
    sets: OnceCell<Vec<FormSet>>,
    configurations: RefCell<HashMap<Vec<String>, Array>>,
    /// The build of the HTML sanitizer by preset of the rich text editor.
    sanitizer_builds: RefCell<HashMap<String, Option<String>>>,
}

/// What a preset of the rich text editor wants the HTML sanitizer to do.
pub(crate) fn sanitizer_build(extbase: &Extbase, preset: &str) -> Result<Option<String>> {
    let cache = cache(extbase)?;
    if let Some(build) = cache.sanitizer_builds.borrow().get(preset) {
        return Ok(build.clone());
    }
    let build = crate::conversion::sanitizer_build(extbase, preset)?;
    let mut builds = cache.sanitizer_builds.borrow_mut();
    builds.insert(preset.to_owned(), build.clone());
    Ok(build)
}

/// `FormYamlCollectorConfigurator`: the sets in `Configuration/Form/` of the active packages, in
/// loading order. Files that are no YAML mapping are left out, as in the original.
pub fn form_sets(
    environment: &Environment,
    packages: &PackageManager,
    configuration_variables: &Array,
) -> Vec<FormSet> {
    let disabled = match configuration_variables.at(&["EXTENSIONS", "form", "disabledSets"]) {
        Some(Value::Array(disabled)) => disabled.values().cloned().collect(),
        Some(Value::Null) | None => Vec::new(),
        Some(name) => vec![name.clone()],
    };
    let mut sets = Vec::new();
    for package in &packages.active {
        let base = format!("{}Configuration/Form", package.path);
        let mut files: Vec<String> = environment
            .scandir(&base)
            .into_iter()
            .filter(|name| !name.starts_with('.'))
            .map(|name| format!("{name}/config.yaml"))
            .filter(|file| environment.is_file(&format!("{base}/{file}")))
            .collect();
        files.sort();
        for file in files {
            let content = environment
                .read(&format!("{base}/{file}"))
                .unwrap_or_default();
            let configuration = match typo3_site::yaml::parse(&content, false) {
                Ok(typo3_site::Value::Null) => Array::new(),
                Ok(typo3_site::Value::Array(configuration)) => site_array_to_php(&configuration),
                _ => continue,
            };
            let name = isset(&configuration, "name")
                .and_then(|name| value_to_string(name).ok())
                .unwrap_or_default();
            if !name.is_empty() && disabled.iter().any(|set| set.as_str() == Some(&name)) {
                continue;
            }
            sets.push(FormSet {
                path: format!("EXT:{}/Configuration/Form/{file}", package.key),
                priority: isset(&configuration, "priority").map_or(100, to_int),
                name,
            });
        }
    }
    sets
}

fn cache(extbase: &Extbase) -> Result<Rc<Cache>> {
    let mut caches = extbase.registry().provided::<Cache>();
    caches
        .next()
        .ok_or_else(|| Error::unsupported("forms without the Rust classes of EXT:form"))
}

/// `FormYamlCollector::getPaths()`.
fn paths(extbase: &Extbase, cache: &Cache) -> Vec<String> {
    let sets = cache.sets.get_or_init(|| {
        let fluid = extbase.services().fluid();
        let services = fluid.services();
        form_sets(
            &services.environment,
            &services.packages,
            &extbase.services().configuration_variables(),
        )
    });
    let mut sorted: Vec<&FormSet> = sets.iter().collect();
    sorted.sort_by_key(|set| set.priority);
    sorted.into_iter().map(|set| set.path.clone()).collect()
}

/// A file of `YamlSource::load()`.
pub(crate) enum Source<'a> {
    /// A path the `YamlFileLoader` resolves, with imports and placeholders.
    Path(&'a str),
    /// The identifier and content of a file of FAL.
    File(&'a str, &'a str),
}

fn parse_error(code: i64, file: &str, message: &str) -> Error {
    Error::new(
        class!("Mvc\\Configuration\\Exception\\ParseErrorException"),
        code,
        format!("An error occurred while parsing file \"{file}\": {message}"),
    )
}

/// `YamlSource::load()`.
pub(crate) fn load_yaml(extbase: &Extbase, sources: &[Source<'_>]) -> Result<Array> {
    let mut configuration = Array::new();
    for source in sources {
        let loaded = match source {
            Source::Path(path) => {
                let loaded = load_path(extbase, path, PROCESS_PLACEHOLDERS | PROCESS_IMPORTS)?;
                without_vendor_namespace(loaded)?
            }
            Source::File(identifier, content) => {
                match typo3_site::yaml::parse(content, false)
                    .map_err(|error| parse_error(1574422322, identifier, &error.message))?
                {
                    typo3_site::Value::Array(loaded) => site_array_to_php(&loaded),
                    other => {
                        return Err(Error::new(
                            typo3_php::Error::TYPE_ERROR,
                            0,
                            format!(
                                "{}: Return value must be of type array, {} returned",
                                class!("Mvc\\Configuration\\YamlSource::loadFromFile()"),
                                type_name(&other)
                            ),
                        ));
                    }
                }
            }
        };
        configuration = array_replace_recursive(&configuration, &loaded);
    }
    Ok(convert_boolean_strings(&configuration))
}

fn type_name(value: &typo3_site::Value) -> &'static str {
    match value.gettype() {
        "NULL" => "null",
        "boolean" => "bool",
        "integer" => "int",
        "double" => "float",
        other => other,
    }
}

pub(crate) fn load_path(extbase: &Extbase, path: &str, flags: u32) -> Result<Array> {
    let fluid = extbase.services().fluid();
    let services = fluid.services();
    let context = typo3_site::Context {
        environment: services.environment.clone(),
        packages: services.packages.clone(),
        sites_path: String::new(),
        env: std::env::vars_os()
            .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
            .collect(),
    };
    let loader = YamlFileLoader { context: &context };
    match loader.load(path, flags) {
        Ok(loaded) => Ok(site_array_to_php(&loaded)),
        Err(error) if error.class == typo3_php::Error::TYPE_ERROR => {
            Err(Error::new(error.class, error.code, error.message))
        }
        Err(error) => Err(parse_error(1480195405, path, &error.message)),
    }
}

/// Moves the configuration below `TYPO3.CMS.Form` to the top.
fn without_vendor_namespace(mut loaded: Array) -> Result<Array> {
    let namespaced = match loaded.at(&["TYPO3", "CMS", "Form"]) {
        None | Some(Value::Null) => return Ok(loaded),
        Some(Value::Array(namespaced)) => namespaced.clone(),
        Some(_) => {
            return Err(Error::new(
                typo3_php::Error::TYPE_ERROR,
                0,
                "array_replace_recursive(): Argument #1 ($array) must be of type array",
            ));
        }
    };
    loaded.remove(&"TYPO3".into());
    Ok(array_replace_recursive(&namespaced, &loaded))
}

/// `ConfigurationManager::getYamlConfiguration()`. `typoscript_settings` are the settings of
/// "tx_form"; the site settings of the request count when there is one.
pub fn yaml_configuration(
    extbase: &Extbase,
    typoscript_settings: &Array,
    is_frontend: bool,
    request: Option<&Request>,
) -> Result<Array> {
    let cache = cache(extbase)?;
    let mut paths = paths(extbase, &cache);
    if let Some(Value::Array(legacy)) = isset(typoscript_settings, "yamlConfigurations") {
        let discovered = paths.len();
        for path in sort_integer_keys(legacy).values() {
            let path = value_to_string(path)?;
            if !paths[..discovered].contains(&path) {
                paths.push(path);
            }
        }
    }
    let cached = cache.configurations.borrow().get(&paths).cloned();
    let mut settings = match cached {
        Some(settings) => settings,
        None => {
            let sources: Vec<Source> = paths.iter().map(|path| Source::Path(path)).collect();
            let settings = inheritance::resolve(&load_yaml(extbase, &sources)?)?;
            let settings = sort_integer_keys_recursive(&remove_null_values(&settings));
            let settings = migrate(settings);
            cache
                .configurations
                .borrow_mut()
                .insert(paths, settings.clone());
            settings
        }
    };
    apply_site_settings(&mut settings, request);
    if let Some(Value::Array(overrides)) = typoscript_settings.at(&["yamlSettingsOverrides"])
        && !overrides.is_empty()
    {
        if is_frontend {
            if request.is_none() {
                return Err(Error::new(
                    "RuntimeException",
                    1760451538,
                    "Frontend rendering an ext:form requires the request being hand over",
                ));
            }
            let overrides = resolve_typoscript(extbase, overrides)?;
            merge_recursive_with_overrule(&mut settings, &overrides);
        } else {
            merge_recursive_with_overrule(&mut settings, overrides);
        }
    }
    Ok(settings)
}

/// `applySiteSettingsOverrides()`.
fn apply_site_settings(settings: &mut Array, request: Option<&Request>) {
    let Some(site) = request.and_then(|request| request.site.as_ref()) else {
        return;
    };
    let mut options = Array::new();
    for (setting, path) in [
        (
            "form.templates.templateRootPath",
            &["templateRootPaths"][..],
        ),
        ("form.templates.partialRootPath", &["partialRootPaths"]),
        ("form.templates.layoutRootPath", &["layoutRootPaths"]),
        (
            "form.translation.translationFile",
            &["translation", "translationFiles"],
        ),
    ] {
        let value = site
            .settings
            .get(setting)
            .map(|value| value.to_php_string());
        if let Some(value) = value.filter(|value| !value.is_empty()) {
            options.set_at(&[path, &["20"]].concat(), value);
        }
    }
    if !options.is_empty() {
        let mut overrides = Array::new();
        overrides.set_at(
            &[
                "prototypes",
                "standard",
                "formElementsDefinition",
                "Form",
                "renderingOptions",
            ],
            options,
        );
        merge_recursive_with_overrule(settings, &overrides);
    }
}

/// `TypoScriptService::resolvePossibleTypoScriptConfiguration()`.
pub(crate) fn resolve_typoscript(extbase: &Extbase, configuration: &Array) -> Result<Array> {
    let typoscript = to_typoscript_array(configuration);
    let resolved = resolve_content_objects(extbase, typoscript)?;
    Ok(convert_typoscript_array_to_plain_array(&resolved))
}

/// `resolveTypoScriptConfiguration()`: `key` and `key.` are a content object.
fn resolve_content_objects(extbase: &Extbase, configuration: Array) -> Result<Array> {
    let mut result = configuration.clone();
    for (key, value) in configuration.iter() {
        let name = key_string(key);
        let name = name.trim_end_matches('.');
        let (plain, dotted) = (Key::from(name), Key::from(format!("{name}.")));
        let get = |key: &Key| result.get(key).filter(|value| !value.is_null()).cloned();
        if let Some(properties) = get(&dotted) {
            let resolved = match (get(&plain), properties, value) {
                (Some(object), Value::Array(properties), _) => extbase
                    .services()
                    .page_content_object(&value_to_string(&object)?, &properties, name)?
                    .into(),
                (None, _, Value::Array(nested)) => {
                    Value::Array(resolve_content_objects(extbase, nested.clone())?)
                }
                _ => return Err(Error::unsupported(format!("TypoScript in \"{name}\""))),
            };
            result.insert(plain, resolved);
        }
        result.remove(&dotted);
    }
    Ok(result)
}

/// `FormDefinitionMigrationService::migrate()`: "fieldExplanationText" is now "description".
fn migrate(mut configuration: Array) -> Array {
    let Some(Value::Array(prototypes)) = isset(&configuration, "prototypes").cloned() else {
        return configuration;
    };
    for (prototype, definition) in prototypes.iter() {
        let prototype = key_string(prototype);
        let Value::Array(definition) = definition else {
            continue;
        };
        let elements = definition.array_at(&["formElementsDefinition"]);
        for (name, element) in elements.into_iter().flat_map(Array::iter) {
            if let Value::Array(element) = element
                && let Some(Value::Array(editor)) = isset(element, "formEditor")
            {
                configuration.set_at(
                    &[
                        "prototypes",
                        &prototype,
                        "formElementsDefinition",
                        &key_string(name),
                        "formEditor",
                    ],
                    migrate_editor(editor),
                );
            }
        }
    }
    configuration
}

fn migrate_editor(editor: &Array) -> Array {
    let old = Key::from("fieldExplanationText");
    let mut result = Array::new();
    for (key, value) in editor.iter() {
        if *key == old {
            result.insert("description", value.clone());
        } else if let Value::Array(nested) = value {
            result.insert(key.clone(), migrate_editor(nested));
        } else {
            result.insert(key.clone(), value.clone());
        }
    }
    result
}
