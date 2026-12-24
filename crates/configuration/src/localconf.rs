//! `TYPO3_CONF_VARS` as `Bootstrap::init()` builds it.

use std::collections::HashMap;

use typo3_core::{Package, PackageManager};
use typo3_php::datetime::TimeZone;
use typo3_php::error::Warnings;
use typo3_site::value::merge_recursive_with_overrule;
use typo3_typoscript::{ArrayValue, TypoScriptArray};

use crate::file::load_path;
use crate::operation::{Context, evaluate, run};
use crate::{Array, Error, Instance, Key, Value, load, system};

/// What `ext_localconf` changes.
#[derive(Debug, Clone, Default)]
pub struct Localconf {
    /// `TYPO3_CONF_VARS`.
    pub conf: Array,
    /// `$GLOBALS['T3_SERVICES']`.
    pub services: Array,
}

/// The final `TYPO3_CONF_VARS`: the default configuration, `system/settings.yaml` and
/// `system/additional.yaml` in the configuration directory of the instance, the settings of
/// `ext_conf_template.txt`, and `ext_localconf` of the active packages.
pub fn create(
    packages: &PackageManager,
    config_path: &str,
    env: &HashMap<String, String>,
    now: i64,
) -> Result<Localconf, Error> {
    let core = packages
        .get("core")
        .ok_or_else(|| Error::new("The extension core is not active."))?;
    let conf = Array::new();
    let mut context = Context {
        instance: Instance {
            packages,
            conf: &conf,
            now,
            timezone: TimeZone::Utc,
            locales: &[],
            env,
        },
        tca: Array::new(),
        localconf: Some(Localconf::default()),
    };

    let path = format!("{config_path}/system/settings");
    let settings = load_path(&path)?.unwrap_or(Value::Array(Array::new()));
    let settings = evaluate(&context, &settings).and_then(|settings| match settings {
        Value::Array(settings) => Ok(settings),
        Value::Null => Ok(Array::new()),
        _ => Err(Error::new("expected a mapping")),
    });
    let settings = settings.map_err(|error| error.at(format!("{path}.yaml")))?;
    context.localconf = Some(Localconf {
        conf: system::configuration(core, &settings)?,
        services: Array::new(),
    });

    let path = format!("{config_path}/system/additional");
    if let Some(operations) = load_path(&path)? {
        run(&mut context, &operations).map_err(|error| error.at(format!("{path}.yaml")))?;
    }

    if let Some(localconf) = &mut context.localconf {
        synchronize_extension_configuration(packages, &mut localconf.conf)?;
    }

    for package in &packages.active {
        if let Some(operations) = load(package, "ext_localconf")? {
            run(&mut context, &operations)
                .map_err(|error| error.at(format!("EXT:{}/ext_localconf.yaml", package.key)))?;
        }
    }
    Ok(context.localconf.unwrap_or_default())
}

/// `ExtensionConfiguration::synchronizeExtConfTemplateWithLocalConfigurationOfAllExtensions()`:
/// only extensions with an `ext_conf_template.txt` keep their settings, unless all are equal.
fn synchronize_extension_configuration(
    packages: &PackageManager,
    conf: &mut Array,
) -> Result<(), Error> {
    let current = match conf.get("EXTENSIONS") {
        Some(Value::Array(current)) => current.clone(),
        _ => Array::new(),
    };
    let mut extensions = Array::new();
    for package in &packages.active {
        let Some(mut settings) = template_settings(package)? else {
            continue;
        };
        match current.get(package.key.as_str()) {
            Some(Value::Array(current)) => merge_recursive_with_overrule(&mut settings, current),
            None | Some(Value::Null) => {}
            Some(_) => {
                return Err(Error::new(format!(
                    "EXTENSIONS/{} is not an array",
                    package.key
                )));
            }
        }
        if !settings.is_empty() {
            extensions.insert(package.key.as_str(), settings.into());
        }
    }
    let (new, old) = (
        php_value(&extensions.clone().into()),
        php_value(&current.into()),
    );
    if !typo3_php::compare::equals(&new, &old, &mut Warnings(&mut Vec::new())) {
        conf.insert("EXTENSIONS", extensions.into());
    }
    Ok(())
}

/// The default values in the `ext_conf_template.txt` of an extension.
fn template_settings(package: &Package) -> Result<Option<Array>, Error> {
    let path = format!("{}ext_conf_template.txt", package.path);
    if !std::path::Path::new(&path).is_file() {
        return Ok(None);
    }
    let error = |error: String| Error::new(format!("{path}: {error}"));
    let source = std::fs::read_to_string(&path).map_err(|e| error(e.to_string()))?;
    let tree = typo3_typoscript::parse(&source, &HashMap::new())
        .map_err(|e| error(e.message.to_string()))?;
    Ok(Some(without_dots(&tree.to_array())))
}

/// `GeneralUtility::removeDotsFromTS()`.
fn without_dots(array: &TypoScriptArray) -> Array {
    array
        .iter()
        .map(|(key, value)| match value {
            ArrayValue::Value(value) => (Key::from(key.as_str()), value.as_str().into()),
            ArrayValue::Array(nested) => (
                Key::from(key.trim_end_matches('.')),
                without_dots(nested).into(),
            ),
        })
        .collect()
}

fn php_value(value: &Value) -> typo3_php::Value {
    match value {
        Value::Null => typo3_php::Value::Null,
        Value::Bool(value) => (*value).into(),
        Value::Int(value) => (*value).into(),
        Value::Float(value) => (*value).into(),
        Value::String(value) => value.as_str().into(),
        Value::Array(array) | Value::Object(array) => typo3_php::Value::Array(
            array
                .iter()
                .map(|(key, value)| (typo3_php::Key::from(key.to_php_string()), php_value(value)))
                .collect(),
        ),
    }
}
