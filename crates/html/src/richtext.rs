//! `TYPO3\CMS\Core\Configuration\Richtext::getConfiguration()`: the preset of a field
//! (`RTE.config.<table>.<field>[.types.<type>].preset`, TCA `richtextConfiguration`,
//! `RTE.default.preset`) overlaid with the `RTE.` page TSconfig; `processing` of the preset
//! becomes `proc.`.
//!
//! The `AfterRichtextConfigurationPreparedEvent` listener of rte_ckeditor (the CKEditor 4 to 5
//! migration of the `editor` part) is not ported; it does not touch `proc.`.

use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::value::{get, get_array, string};

/// The RTE presets of `$GLOBALS['TYPO3_CONF_VARS']['RTE']['Presets']`.
pub trait PresetLoader {
    /// The preset loaded with the `YamlFileLoader` (imports and placeholders processed), `None`
    /// for a preset that is not registered.
    fn load(&self, name: &[u8]) -> Result<Option<Array>, Error>;
}

/// `Richtext::getConfiguration($table, $field, $pid, $recordType, $tcaFieldConf)` with the
/// `RTE.` part of the page TSconfig of `$pid`.
pub fn get_configuration(
    table: &str,
    field: &str,
    record_type: &str,
    tca_field_conf: &Array,
    rte_page_ts_config: &Array,
    presets: &dyn PresetLoader,
) -> Result<Array, Error> {
    let mut page_ts = page_ts_configuration(table, field, record_type, rte_page_ts_config);
    let preset = [
        get(&page_ts, "fieldSpecificPreset"),
        get(tca_field_conf, "richtextConfiguration"),
        get(&page_ts, "generalPreset"),
    ]
    .into_iter()
    .flatten()
    .find(|value| !value.is_null())
    .cloned()
    .unwrap_or(Value::from("default"));
    page_ts.insert("preset", preset.clone());
    page_ts.remove(&Key::from("fieldSpecificPreset"));
    page_ts.remove(&Key::from("generalPreset"));
    let preset_name = match &preset {
        Value::String(name) => name.clone(),
        other => {
            return Err(Error::type_error(format!(
                "Richtext::loadConfigurationFromPreset(): Argument #1 ($presetName) must be of type string, {} given",
                typo3_php::php::type_name(other)
            )));
        }
    };
    let mut configuration = load_configuration_from_preset(&preset_name, presets)?;
    let flattened = add_flattened_page_ts_config(&page_ts)?;
    merge_recursive_with_overrule(&mut configuration, &flattened);
    let proc = get_array(&configuration, "proc.").cloned();
    let has_mode = proc.as_ref().is_some_and(|proc| {
        get(proc, "mode").is_some_and(|v| !v.is_null())
            || get(proc, "overruleMode").is_some_and(|v| !v.is_null())
    });
    if !has_mode {
        let mut proc = match get(&configuration, "proc.") {
            Some(Value::Array(proc)) => proc.clone(),
            None | Some(Value::Null) => Array::new(),
            Some(_) => {
                return Err(Error::unsupported(
                    "proc. of the RTE configuration that is not an array",
                ));
            }
        };
        proc.insert("overruleMode", "default");
        configuration.insert("proc.", Value::Array(proc));
    }
    Ok(configuration)
}

fn load_configuration_from_preset(name: &[u8], presets: &dyn PresetLoader) -> Result<Array, Error> {
    if !Value::String(name.to_vec()).to_bool() {
        return Ok(Array::new());
    }
    let Some(mut configuration) = presets.load(name)? else {
        return Ok(Array::new());
    };
    if let Some(processing) = get_array(&configuration, "processing") {
        let proc = convert_plain_array_to_typoscript_array(processing);
        configuration.insert("proc.", Value::Array(proc));
    }
    Ok(configuration)
}

/// `getPageTsConfiguration()`: `RTE.*` overlaid with `RTE.default.*`, then
/// `RTE.config.<table>.<field>.*` and its `types.<type>.*`.
fn page_ts_configuration(table: &str, field: &str, record_type: &str, rte: &Array) -> Array {
    let mut full = rte.clone();
    let mut default_overrides = match get(&full, "default.") {
        Some(Value::Array(defaults)) => defaults.clone(),
        _ => Array::new(),
    };
    let general_preset = get_array(&full, "default.")
        .and_then(|defaults| get(defaults, "preset"))
        .cloned()
        .unwrap_or(Value::Null);
    default_overrides.insert("generalPreset", general_preset);
    let field_specific = get_array(&full, "config.")
        .and_then(|config| get_array(config, &format!("{table}.")))
        .and_then(|table| get(table, &format!("{field}.")))
        .cloned();
    full.remove(&Key::from("default."));
    full.remove(&Key::from("config."));
    let mut configuration = full;
    merge_recursive_with_overrule(&mut configuration, &default_overrides);
    let field_array = match &field_specific {
        Some(Value::Array(field_array)) => Some(field_array.clone()),
        _ => None,
    };
    let type_key = format!("{record_type}.");
    let type_specific = field_array
        .as_ref()
        .and_then(|field| get_array(field, "types."))
        .and_then(|types| get(types, &type_key))
        .cloned();
    let field_preset = type_specific
        .as_ref()
        .and_then(|types| match types {
            Value::Array(types) => get(types, "preset").cloned(),
            _ => None,
        })
        .filter(|preset| !preset.is_null())
        .or_else(|| {
            field_array
                .as_ref()
                .and_then(|field| get(field, "preset").cloned())
                .filter(|preset| !preset.is_null())
        })
        .unwrap_or(Value::Null);
    configuration.insert("fieldSpecificPreset", field_preset);
    if let Some(field_array) = &field_array {
        let mut without_types = field_array.clone();
        without_types.remove(&Key::from("types."));
        merge_recursive_with_overrule(&mut configuration, &without_types);
        if Value::from(record_type).to_bool()
            && let Some(Value::Array(type_configuration)) = &type_specific
        {
            merge_recursive_with_overrule(&mut configuration, type_configuration);
        }
    }
    configuration.remove(&Key::from("preset"));
    configuration
}

/// `convertPlainArrayToTypoScriptArray()`: arrays become `key = 1` and `key.`.
pub fn convert_plain_array_to_typoscript_array(plain: &Array) -> Array {
    let mut typoscript = Array::new();
    for (key, value) in plain.iter() {
        if let Value::Array(nested) = value {
            if typoscript.get(key).is_none_or(Value::is_null) {
                typoscript.insert(key.clone(), Value::Int(1));
            }
            let mut dotted = string(&key.to_value());
            dotted.push(b'.');
            typoscript.insert(
                Key::from_bytes(&dotted),
                Value::Array(convert_plain_array_to_typoscript_array(nested)),
            );
        } else {
            let value = if value.is_null() {
                Value::from("")
            } else {
                value.clone()
            };
            typoscript.insert(key.clone(), value);
        }
    }
    typoscript
}

/// `addFlattenedPageTsConfig()`: every `key.` also as `key` without dots.
fn add_flattened_page_ts_config(typoscript: &Array) -> Result<Array, Error> {
    let mut result = typoscript.clone();
    for (key, data) in typoscript.iter() {
        let Key::String(name) = key else {
            return Err(Error::type_error(
                "str_ends_with(): Argument #1 ($haystack) must be of type string, int given",
            ));
        };
        if !name.ends_with(b".") {
            continue;
        }
        let Value::Array(data) = data else {
            return Err(Error::type_error(
                "TypoScriptService::convertTypoScriptArrayToPlainArray(): Argument #1 ($typoScriptArray) must be of type array",
            ));
        };
        result.insert(
            Key::from_bytes(&name[..name.len() - 1]),
            Value::Array(convert_typoscript_array_to_plain_array(data)),
        );
    }
    Ok(result)
}

/// `TypoScriptService::convertTypoScriptArrayToPlainArray()`.
pub fn convert_typoscript_array_to_plain_array(typoscript: &Array) -> Array {
    let mut result = typoscript.clone();
    for (key, value) in typoscript.iter() {
        let name = string(&key.to_value());
        if !name.ends_with(b".") {
            continue;
        }
        let without_dot = Key::from_bytes(&name[..name.len() - 1]);
        let node_value = result
            .get(&without_dot)
            .cloned()
            .filter(|value| !value.is_null());
        if let Value::Array(nested) = value {
            let mut converted = convert_typoscript_array_to_plain_array(nested);
            if let Some(node_value) = node_value {
                converted.insert("_typoScriptNodeValue", node_value);
            }
            result.insert(without_dot, Value::Array(converted));
            result.remove(key);
        } else {
            result.insert(without_dot, Value::Null);
        }
    }
    result
}

/// `ArrayUtility::mergeRecursiveWithOverrule($original, $overrule)` with the defaults: keys are
/// added, empty values included, `__UNSET` removes.
pub fn merge_recursive_with_overrule(original: &mut Array, overrule: &Array) {
    for (key, value) in overrule.iter() {
        if matches!(value, Value::String(s) if s == b"__UNSET") {
            original.remove(key);
            continue;
        }
        match original.get(key) {
            Some(Value::Array(existing)) => {
                if let Value::Array(overrule_nested) = value {
                    let mut merged = existing.clone();
                    merge_recursive_with_overrule(&mut merged, overrule_nested);
                    original.insert(key.clone(), Value::Array(merged));
                }
            }
            _ => original.insert(key.clone(), value.clone()),
        }
    }
}
