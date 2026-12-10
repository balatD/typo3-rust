//! `TYPO3\CMS\Extbase\Utility\LocalizationUtility::translate()`, which `f:translate` uses, with
//! the TypoScript label overrides (`plugin.tx_<ext>._LOCAL_LANG`).

use typo3_php::standard::array_replace_recursive;
use typo3_php::{Array, Key, Value};

use crate::factory::{LocaleArgument, Localization};
use crate::util::camel_case_to_lower_case_underscored;
use crate::{Error, domain};

/// The request parts `translate()` reads: the frontend TypoScript setup array and the Extbase
/// plugin name.
#[derive(Debug, Clone, Copy)]
pub struct TypoScriptRequest<'a> {
    /// `frontend.typoscript` → `getSetupArray()`; `None` when the request has no TypoScript.
    pub setup: Option<&'a Array>,
    /// `Extbase\Mvc\Request::getPluginName()`, "" for other requests.
    pub plugin_name: &'a str,
}

fn php_empty(value: Option<&str>) -> bool {
    matches!(value, None | Some("" | "0"))
}

fn extension_name_from_domain(domain: &str) -> Option<String> {
    let (extension, file_part) = domain.split_once('.')?;
    (file_part == "messages").then(|| extension.to_string())
}

/// `LocalizationUtility::translate()`: the label `key` (a short key with an extension name or
/// domain, "LLL:EXT:…:key", "domain:key" or "LLL:domain:key") in the given locale, formatted with
/// `vsprintf()`. A locale given as `Key` is created by `Locales`; the request locale (site
/// language or backend user) has to be resolved by the caller.
pub fn translate(
    localization: &Localization,
    key: &str,
    extension_name: Option<&str>,
    arguments: Option<&Array>,
    locale: LocaleArgument,
    request: Option<TypoScriptRequest>,
) -> Result<Option<String>, Error> {
    if key.is_empty() {
        return Ok(None);
    }
    let mut key = key.to_string();
    let mut extension_name = extension_name.map(str::to_string);
    let mut language_file = None;
    if key.starts_with("LLL:EXT:") {
        let mut parts: Vec<&str> = key.split(':').skip(1).collect();
        let last = parts.pop().unwrap_or_default().to_string();
        language_file = Some(parts.join(":"));
        key = last;
    } else if !php_empty(extension_name.as_deref()) {
        let name = extension_name.clone().unwrap_or_default();
        if name.contains('.') {
            extension_name = extension_name_from_domain(&name);
            language_file = Some(name);
        } else {
            language_file = Some(format!(
                "{}.messages",
                camel_case_to_lower_case_underscored(&name)
            ));
        }
    } else if key.contains(':') {
        let stripped = key.strip_prefix("LLL:").unwrap_or(&key).to_string();
        let (possible_domain, possible_id) = stripped.split_once(':').unwrap_or((&stripped, ""));
        if domain::is_valid_domain_name(possible_domain)
            && localization.map_domain_to_file_name(possible_domain) != possible_domain
        {
            language_file = Some(possible_domain.to_string());
            extension_name = extension_name_from_domain(possible_domain);
            key = String::from_utf8_lossy(typo3_php::string::trim(possible_id.as_bytes()))
                .into_owned();
        } else {
            extension_name = None;
            key = stripped;
        }
    }
    let Some(language_file) = language_file.filter(|_| !key.is_empty()) else {
        return Err(Error::exception(
            "InvalidArgumentException",
            1498144052,
            "Parameter $extensionName cannot be empty if a fully-qualified key is not specified.",
        ));
    };
    let locale = match locale {
        LocaleArgument::Key(key) => localization.locales.create_locale(key, None),
        LocaleArgument::Locale(locale) => locale.clone(),
        LocaleArgument::None => localization.locales.create_locale("en", None),
    };
    let mut language_service =
        localization.create_language_service(LocaleArgument::Locale(&locale));
    if let Some(extension_name) = extension_name.filter(|name| !php_empty(Some(name)))
        && let Some(TypoScriptRequest {
            setup: Some(setup),
            plugin_name,
        }) = request
    {
        let labels = load_typoscript_labels_from_extension(
            localization,
            &extension_name,
            setup,
            &plugin_name.to_ascii_lowercase(),
        );
        if !labels.is_empty() {
            language_service.override_labels(&language_file, &labels);
        }
    }
    let no_arguments = Array::new();
    let arguments = arguments.unwrap_or(&no_arguments);
    match language_service.translate(&key, &language_file, arguments, None) {
        Err(Error::Exception {
            class: "ValueError",
            message,
            ..
        }) => Ok(Some(format!(
            "Error: could not translate key \"{key}\" with value \"{message}\" and {} argument(s)!",
            arguments.len()
        ))),
        other => other,
    }
}

fn path<'v>(array: &'v Array, keys: &[&str]) -> Option<&'v Array> {
    let mut current = array;
    for key in keys {
        match current.get(&Key::from(*key)) {
            Some(Value::Array(next)) => current = next,
            _ => return None,
        }
    }
    Some(current)
}

/// `LanguageService::loadTypoScriptLabelsFromExtension()`: language → label key → label.
pub fn load_typoscript_labels_from_extension(
    localization: &Localization,
    extension_name: &str,
    setup: &Array,
    plugin_name: &str,
) -> Array {
    let extension = extension_name.replace('_', "").to_ascii_lowercase();
    let plugin = format!("tx_{extension}.");
    let mut all = path(setup, &["plugin.", &plugin, "_LOCAL_LANG."])
        .cloned()
        .unwrap_or_default();
    if !plugin_name.is_empty() {
        let plugin = format!("tx_{extension}_{}.", plugin_name.to_ascii_lowercase());
        all = array_replace_recursive(
            &all,
            &path(setup, &["plugin.", &plugin, "_LOCAL_LANG."])
                .cloned()
                .unwrap_or_default(),
        );
    }
    let all = convert_typoscript_array_to_plain_array(&all);
    let mut result = Array::new();
    for (language, labels) in all.iter() {
        let labels = match labels {
            Value::Array(labels) => labels,
            Value::Null => continue,
            other => {
                localization.warn(format!(
                    "foreach() argument must be of type array|object, {} given",
                    typo3_php::php::type_name(other)
                ));
                continue;
            }
        };
        for (label_key, value) in labels.iter() {
            match value {
                Value::String(_) => {
                    insert_label(&mut result, language, label_key.clone(), value.clone())
                }
                Value::Array(nested) => {
                    for (flat_key, flat_value) in
                        flatten_typoscript_label_array(nested, &key_string(label_key)).iter()
                    {
                        insert_label(&mut result, language, flat_key.clone(), flat_value.clone());
                    }
                }
                _ => {}
            }
        }
    }
    result
}

fn insert_label(result: &mut Array, language: &Key, key: Key, value: Value) {
    let mut labels = match result.get(language) {
        Some(Value::Array(labels)) => labels.clone(),
        _ => Array::new(),
    };
    labels.insert(key, value);
    result.insert(language.clone(), Value::Array(labels));
}

fn key_string(key: &Key) -> String {
    match key {
        Key::Int(i) => i.to_string(),
        Key::String(s) => String::from_utf8_lossy(s).into_owned(),
    }
}

/// `TypoScriptService::convertTypoScriptArrayToPlainArray()`.
pub fn convert_typoscript_array_to_plain_array(typoscript: &Array) -> Array {
    let mut result = typoscript.clone();
    for (key, value) in typoscript.iter() {
        let key_text = key_string(key);
        let Some(without_dot) = key_text.strip_suffix('.') else {
            continue;
        };
        let plain_key = Key::from(without_dot);
        let node_value = result
            .get(&plain_key)
            .filter(|value| !value.is_null())
            .cloned();
        if let Value::Array(children) = value {
            let mut converted = convert_typoscript_array_to_plain_array(children);
            if let Some(node_value) = node_value {
                converted.insert("_typoScriptNodeValue", node_value);
            }
            result.insert(plain_key, Value::Array(converted));
            result.remove(key);
        } else {
            result.insert(plain_key, Value::Null);
        }
    }
    result
}

/// `TypoScriptService::flattenTypoScriptLabelArray()`.
pub fn flatten_typoscript_label_array(labels: &Array, parent_key: &str) -> Array {
    let mut result = Array::new();
    for (key, value) in labels.iter() {
        let mut key = key.clone();
        if !php_empty(Some(parent_key)) {
            key = if key == Key::from("_typoScriptNodeValue") {
                Key::from(parent_key)
            } else {
                Key::from(format!("{parent_key}.{}", key_string(&key)))
            };
        }
        if let Value::Array(nested) = value {
            let flattened = flatten_typoscript_label_array(nested, &key_string(&key));
            result = typo3_php::array::array_merge(&[&result, &flattened]);
        } else {
            result.insert(key, value.clone());
        }
    }
    result
}
