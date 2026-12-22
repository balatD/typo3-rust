//! `InlineStackProcessor`: the structure of nested inline levels (`stable` levels with table,
//! uid, field and configuration, the `unstable` level being created or opened) and the form
//! names and DOM ids derived from it.

use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use super::FormEngine;
use crate::Error;
use crate::php::to_string;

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

/// `getStructureItemNameFromStructure()` of levels without flex form parts (inline fields in flex
/// forms are not ported).
fn item_name(level: &Array, attribute_name: bool) -> String {
    let string = |key: &str| level.get(&Key::from(key)).map(to_string).unwrap_or_default();
    let field = string("field");
    let mut parts = vec![string("table"), string("uid")];
    if !field.is_empty() && field != "0" {
        parts.push(field);
    }
    if attribute_name {
        format!("[{}]", parts.join("]["))
    } else {
        parts.join("-")
    }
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
                if !stable.is_empty() {
                    return Err(Error::unsupported(
                        "nested inline levels (TSconfig of the inner levels)",
                    ));
                }
                let table = unstable
                    .get(&Key::from("table"))
                    .map(to_string)
                    .unwrap_or_default();
                let field = unstable
                    .get(&Key::from("field"))
                    .map(to_string)
                    .unwrap_or_default();
                if field.contains(':') {
                    return Err(Error::unsupported("inline fields in flex forms"));
                }
                let config = self
                    .tca(&table)
                    .and_then(|tca| tca.array_at(&["columns", &field, "config"]).cloned())
                    .unwrap_or_default();
                unstable.insert("config", config);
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
}
