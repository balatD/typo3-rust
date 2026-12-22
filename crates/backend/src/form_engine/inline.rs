//! `InlineStackProcessor`: the structure of nested inline levels (`stable` levels with table,
//! uid, field and configuration, the `unstable` level being created or opened) and the form
//! names and DOM ids derived from it.

use typo3_backend_utility::php::can_be_interpreted_as_integer;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use super::FormEngine;
use super::render::override_field_conf;
use crate::Error;
use crate::php::{to_int, to_string};

/// `getStructureLevelFromStructure($structure, $level)`: negative levels count from the end.
pub(crate) fn structure_level(structure: &Array, level: i64) -> Option<Array> {
    let stable = structure.array_at(&["stable"]).cloned().unwrap_or_default();
    let index = if level < 0 {
        stable.len() as i64 + level
    } else {
        level
    };
    match stable.get(&Key::Int(index)) {
        Some(Value::Array(item)) => Some(item.clone()),
        _ => None,
    }
}

/// `getUnstableStructureFromStructure()`.
pub(crate) fn unstable_structure(structure: &Array) -> Result<Array, Error> {
    match structure.get(&Key::from("unstable")) {
        Some(Value::Array(unstable)) => Ok(unstable.clone()),
        _ => Err(Error::exception(
            "RuntimeException",
            1428582655,
            "No unstable inline structure found",
        )),
    }
}

/// `addAjaxConfigurationToStructure()`.
pub(crate) fn add_ajax_configuration(mut structure: Array, config: &Array) -> Array {
    let count = structure
        .array_at(&["stable"])
        .map(|stable| stable.len())
        .unwrap_or(0);
    if config.is_empty() || count == 0 {
        return structure;
    }
    structure.set_at(
        &["stable", &(count - 1).to_string(), "config"],
        config.clone(),
    );
    structure
}

/// `getFormPrefixFromStructure()`, e.g. `data[tt_content][1][assets]`.
pub(crate) fn form_prefix(structure: &Array) -> String {
    match structure_level(structure, -1) {
        Some(current) => format!("data{}", item_name(&current, true)),
        None => String::new(),
    }
}

/// `getDomObjectIdPrefixFromStructure()`, e.g. `data-1-tt_content-1-assets`.
pub(crate) fn dom_object_id_prefix(structure: &Array, inline_first_pid: &str) -> String {
    if structure_level(structure, -1).is_none() {
        return String::new();
    }
    let count = structure
        .array_at(&["stable"])
        .map(|stable| stable.len())
        .unwrap_or(0) as i64;
    let mut levels = Vec::new();
    for index in 1..=count {
        let level = structure_level(structure, -index).unwrap_or_default();
        levels.insert(0, item_name(&level, false));
    }
    format!("data-{inline_first_pid}-{}", levels.join("-"))
}

/// `getStructureItemNameFromStructure()`; levels of inline fields in flex forms have the path of
/// the field in `flexform`.
fn item_name(level: &Array, attribute_name: bool) -> String {
    let string = |key: &str| {
        level
            .get(&Key::from(key))
            .map(to_string)
            .unwrap_or_default()
    };
    let field = string("field");
    let mut parts = vec![string("table"), string("uid")];
    let mut flex_form: Vec<String> = Vec::new();
    if !field.is_empty() && field != "0" {
        parts.push(field);
        flex_form = level
            .array_at(&["flexform"])
            .map(|path| path.values().map(to_string).collect())
            .unwrap_or_default();
    }
    if attribute_name {
        parts.extend(flex_form);
        format!("[{}]", parts.join("]["))
    } else {
        flex_form.insert(0, parts.join("-"));
        flex_form.join("---")
    }
}

/// `extractFlexFormParts()` of the inline and file containers: the path of a field in a flex form
/// from its form name.
pub(crate) fn flex_form_parts(element_name: &str) -> Option<Array> {
    let inner = element_name.strip_prefix("data[")?.strip_suffix(']')?;
    let parts: Vec<&str> = inner.split("][").collect();
    if parts.len() < 8 || parts[3] != "data" || parts.iter().any(|part| part.is_empty()) {
        return None;
    }
    Some(
        parts[3..]
            .iter()
            .map(|part| Value::from(part.trim()))
            .collect(),
    )
}

/// `getInlineFirstPidFromDomObjectId()` of the AJAX controllers.
pub(crate) fn inline_first_pid_from_dom_object_id(dom_object_id: &str) -> Option<String> {
    let id = dom_object_id.replace("---", ":");
    let rest = id.strip_prefix("data-")?;
    // `/^data-(.+?)-(.+)$/`: the shortest non-empty first part followed by a non-empty rest
    let bytes = rest.as_bytes();
    (1..bytes.len().saturating_sub(1))
        .find(|&index| bytes[index] == b'-')
        .map(|index| rest[..index].to_string())
}

impl FormEngine<'_, '_, '_> {
    /// `getStructureFromString($domObjectId)`: the stable levels get the configuration of their
    /// field from the TCA.
    pub(crate) fn structure_from_string(&self, dom_object_id: &str) -> Result<Array, Error> {
        let mut structure = Array::new();
        let id = dom_object_id.replace("---", ":");
        let Some(first_pid) = inline_first_pid_from_dom_object_id(dom_object_id) else {
            return Ok(structure);
        };
        let rest = &id["data-".len() + first_pid.len() + 1..];
        let parts: Vec<&str> = rest.split('-').collect();
        let vector = ["table", "uid", "field"];
        let mut stable = Array::new();
        let mut unstable = Array::new();
        for (index, part) in parts.iter().enumerate() {
            if index > 0 && index % 3 == 0 {
                let string = |key: &str| {
                    unstable
                        .get(&Key::from(key))
                        .map(to_string)
                        .unwrap_or_default()
                };
                let (table, uid, field) = (string("table"), string("uid"), string("field"));
                let config = self
                    .tca(&table)
                    .and_then(|tca| tca.array_at(&["columns", &field, "config"]).cloned())
                    .unwrap_or_default();
                unstable.insert(
                    "config",
                    self.override_config_by_ts_config(config, &table, &uid, &field, &first_pid)?,
                );
                let mut field_parts = field.split(':');
                if let Some(name) = field_parts.next()
                    && field.contains(':')
                {
                    unstable.insert("field", name);
                    let path: Array = field_parts.map(Value::from).collect();
                    if path.get(&Key::Int(0)).map(to_string).as_deref() == Some("data") {
                        unstable.insert("flexform", path);
                    }
                }
                stable.push(std::mem::take(&mut unstable));
            }
            unstable.insert(vector[index % 3], *part);
        }
        if !stable.is_empty() {
            structure.insert("stable", stable);
        }
        structure.insert("unstable", unstable);
        Ok(structure)
    }
    /// `FormEngineUtility::getTSconfigForTableRow()` with `overrideFieldConf()`.
    fn override_config_by_ts_config(
        &self,
        config: Array,
        table: &str,
        uid: &str,
        field: &str,
        first_pid: &str,
    ) -> Result<Value, Error> {
        let is_page = table == "pages" && can_be_interpreted_as_integer(&Value::from(uid));
        let page = Value::from(if is_page { uid } else { first_pid });
        if !can_be_interpreted_as_integer(&page) {
            return Ok(Value::Array(config));
        }
        let ts_config =
            typo3_backend_utility::tsconfig::pages_ts_config(&self.utility, to_int(&page))?;
        let Some(field_ts_config) =
            ts_config.array_at(&["TCEFORM.", &format!("{table}."), &format!("{field}.")])
        else {
            return Ok(Value::Array(config));
        };
        if field_ts_config.contains_key(&Key::from("types.")) {
            return Err(Error::unsupported(
                "TCEFORM settings by record type of nested inline fields",
            ));
        }
        if field_ts_config
            .get(&Key::from("disabled"))
            .is_some_and(Value::to_bool)
        {
            return Ok(Value::Array(config));
        }
        Ok(override_field_conf(Value::Array(config), field_ts_config))
    }
}
