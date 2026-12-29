//! Finds TCA that `TcaMigration` of TYPO3 would change. The migration itself is PHP code, which the
//! converter runs. Something may be named here that needs no change, but not the other way round.

use crate::array::at;
use crate::{Array, Key, Value};

/// Options that are gone, or whose name or value has changed.
const CONTROL: [&str; 7] = [
    "selicon_field_path",
    "setToDefaultOnCopy",
    "shadowColumnsForNewPlaceholders",
    "shadowColumnsForMovePlaceholders",
    "cruser_id",
    "is_static",
    "searchFields",
];
const FIELD: [&str; 12] = [
    "enableMultiSelectFilterTextfield",
    "special",
    "fileFolder",
    "internal_type",
    "authMode_enforce",
    "pass_content",
    "MM_insert_fields",
    "MM_hasUidField",
    "search",
    "customControls",
    "treeConfig.rootUid",
    "valuePicker.mode",
];
const APPEARANCE: [&str; 6] = [
    "showRemovedLocalizationRecords",
    "elementBrowserType",
    "elementBrowserAllowed",
    "headerThumbnail",
    "fileUploadAllowed",
    "fileByUrlAllowed",
];
const EVALUATIONS: [&str; 8] = [
    "required",
    "null",
    "email",
    "password",
    "saltedPassword",
    "int",
    "double2",
    "year",
];
const RENDER_TYPES: [&str; 4] = ["inputLink", "inputDateTime", "colorpicker", "t3editor"];
const TYPES: [&str; 3] = [
    "subtype_value_field",
    "subtypes_addlist",
    "subtypes_excludelist",
];

/// What is outdated in the tables of an extension, such as `tx_shop_item.price: eval "int"`.
pub fn outdated(tables: &Array) -> Vec<String> {
    let mut found = Vec::new();
    for (name, table) in tables.iter() {
        let name = name.to_php_string();
        let mut add = |what: String| found.push(format!("{name}{what}"));
        if name == "pages_language_overlay" {
            add(": the table does not exist any more".into());
        }
        if name == "sys_redirect"
            && table
                .get("types")
                .is_some_and(|types| types.get(1).is_some())
        {
            add(": type 1".into());
        }
        let Some(table) = table.as_array() else {
            add(": no array".into());
            continue;
        };
        let control = |option: &str| at(table, &["ctrl", option]);
        for option in CONTROL
            .into_iter()
            .filter(|option| control(option).is_some())
        {
            add(format!(": ctrl.{option}"));
        }
        if control("versioningWS").is_some_and(Value::truthy)
            && control("versioningWS_alwaysAllowLiveEdit").is_some()
        {
            add(": ctrl.versioningWS_alwaysAllowLiveEdit".into());
        }
        if table.contains_key("interface") {
            add(": interface".into());
        }
        let columns = table.get("columns").and_then(Value::as_array);
        let column = |option: &str| {
            let name = control(option)?.to_php_string();
            Some((columns?.get(name.as_str())?, name))
        };
        if let Some((column, name)) = column("transOrigPointerField")
            && column.get("exclude").is_some()
        {
            add(format!(".{name}: exclude"));
        }
        if let Some((column, name)) = column("languageField")
            && text(column.get("config"), "type") != "language"
        {
            add(format!(".{name}: not of the type language"));
        }
        for (name, column) in columns.into_iter().flat_map(Array::iter) {
            let what = match column.get("config").and_then(Value::as_array) {
                Some(config) => {
                    let mut what = field(config);
                    if is_child_without_workspaces(tables, table, config) {
                        what.push("the child table has no versioningWS".into());
                    }
                    if !config.isset("type") || text(column.get("config"), "type").is_empty() {
                        what.push("no type".into());
                    }
                    what
                }
                None => vec!["no config".into()],
            };
            for what in what {
                add(format!(".{}: {what}", name.to_php_string()));
            }
        }
        let types = table.get("types").and_then(Value::as_array);
        for (name, definition) in types.into_iter().flat_map(Array::iter) {
            let name = name.to_php_string();
            for option in TYPES
                .into_iter()
                .filter(|key| definition.get(*key).is_some())
            {
                add(format!(": types.{name}.{option}"));
            }
            let overrides = definition.get("columnsOverrides").and_then(Value::as_array);
            for (column, definition) in overrides.into_iter().flat_map(Array::iter) {
                let config = definition.get("config").and_then(Value::as_array);
                let Some(config) = config else { continue };
                let mut what = field(config);
                if at(config, &["behaviour", "allowLanguageSynchronization"]).is_some() {
                    what.push("behaviour.allowLanguageSynchronization".into());
                }
                let column = column.to_php_string();
                for what in what {
                    add(format!(": types.{name}.columnsOverrides.{column}: {what}"));
                }
            }
        }
    }
    found
}

fn text(value: Option<&Value>, key: &str) -> String {
    let value = value.and_then(|value| value.get(key));
    value.map_or(String::new(), Value::to_php_string)
}

fn field(config: &Array) -> Vec<String> {
    let mut found = Vec::new();
    let text = |key: &str| config.get(key).map_or(String::new(), Value::to_php_string);
    for option in FIELD {
        let mut keys = option.split('.');
        let value = config.get(keys.next().unwrap_or_default());
        let value = keys.fold(value, |value, key| value?.get(key));
        if value.is_some() {
            found.push(option.to_string());
        }
    }
    for option in APPEARANCE {
        // Files have some of them still
        if text("type") != "file" && at(config, &["appearance", option]).is_some() {
            found.push(format!("appearance.{option}"));
        }
    }
    let position = at(config, &["appearance", "levelLinksPosition"]);
    if position.is_some_and(|position| position.as_str() == Some("none")) {
        found.push("appearance.levelLinksPosition".into());
    }
    for evaluation in text("eval").split(',').map(str::trim) {
        if EVALUATIONS.contains(&evaluation) {
            found.push(format!("eval \"{evaluation}\""));
        }
    }
    let render_type = text("renderType");
    if RENDER_TYPES.contains(&render_type.as_str()) {
        found.push(format!("renderType \"{render_type}\""));
    }
    if config.contains_key("authMode") && text("authMode") != "explicitAllow" {
        found.push("authMode".into());
    }
    if text("type") == "inline" && text("foreign_table") == "sys_file_reference" {
        found.push("files as type \"inline\"".into());
    }
    let picker = at(config, &["valuePicker", "items"]);
    for items in [config.get("items"), picker].into_iter().flatten() {
        let mut items = items.as_array().into_iter().flat_map(Array::values);
        let is_old = |item: &Array| item.keys().any(|key| matches!(key, Key::Int(_)));
        if items.any(|item| item.as_array().is_some_and(is_old)) {
            found.push("items without keys".into());
        }
    }
    if text("type") == "none" && config.contains_key("cols") {
        found.push("cols".into());
    }
    if text("type") == "flex" && matches!(config.get("ds"), Some(Value::Array(_))) {
        found.push("ds as array".into());
    }
    found
}

/// Whether a table with workspaces has records of a table of the same extension without them.
/// Tables of others are not known here.
fn is_child_without_workspaces(tables: &Array, table: &Array, config: &Array) -> bool {
    let has_workspaces = |table: &Array| {
        let option = at(table, &["ctrl", "versioningWS"]);
        option.is_some_and(Value::truthy)
    };
    let child = config.get("foreign_table").and_then(Value::as_str);
    let child = child.and_then(|child| tables.get(child)?.as_array());
    config.get("type").and_then(Value::as_str) == Some("inline")
        && has_workspaces(table)
        && child.is_some_and(|child| !has_workspaces(child))
}
