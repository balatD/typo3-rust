//! `TYPO3\CMS\Core\Configuration\Tca\TcaPreparation`.

use typo3_core::php::{trim_explode, trim_explode_limit};

use crate::array::{at, entry, get, set_at, string_at, writable};
use crate::extension_management::replace_strings;
use crate::{Array, Error, Key, Value};

/// `prepare()`; `conf` is `TYPO3_CONF_VARS`.
pub fn prepare(mut tca: Array, is_flex_form: bool, conf: &Array) -> Result<Array, Error> {
    configure_category_relations(&mut tca, is_flex_form)?;
    configure_file_references(&mut tca, is_flex_form, conf)?;
    each_config(&mut tca, |config| {
        match config.get("type").and_then(Value::as_str) {
            Some("email") => config.insert("softref", "email[subst]".into()),
            Some("link") => config.insert("softref", "typolink".into()),
            Some("select")
                if config.get("renderType").and_then(Value::as_str) == Some("selectSingle")
                    && config.isset("foreign_table")
                    && !config.isset("relationship") =>
            {
                let relationship = if config.isset("MM") {
                    "manyToMany"
                } else {
                    "manyToOne"
                };
                config.insert("relationship", relationship.into());
            }
            _ => {}
        }
        let to_one = matches!(
            config.get("relationship").and_then(Value::as_str),
            Some("oneToOne" | "manyToOne")
        );
        if to_one
            && let Some("select" | "inline" | "group" | "folder" | "file") =
                config.get("type").and_then(Value::as_str)
        {
            config.insert("maxitems", Value::Int(1));
        }
    });
    if tca.isset("tt_content") {
        add_system_fields_to_showitem_types(&mut tca)?;
    }
    add_ignored_page_type_restriction_records(&mut tca)?;
    Ok(tca)
}

/// Calls the function with the `config` of every column.
fn each_config(tca: &mut Array, function: impl Fn(&mut Array)) {
    let tables: Vec<Key> = tca.keys().cloned().collect();
    for table in tables {
        let columns = tca
            .get_mut(table)
            .and_then(Value::as_array_mut)
            .and_then(|table| table.get_mut("columns"))
            .and_then(Value::as_array_mut);
        let Some(columns) = columns else { continue };
        for field in columns.keys().cloned().collect::<Vec<_>>() {
            let config = columns
                .get_mut(field)
                .and_then(Value::as_array_mut)
                .and_then(|field| field.get_mut("config"))
                .and_then(Value::as_array_mut);
            if let Some(config) = config {
                function(config);
            }
        }
    }
}

/// The tables and their columns as keys, as far as they are arrays.
fn columns(tca: &Array) -> Vec<(Key, Vec<Key>)> {
    tca.iter()
        .filter_map(|(table, definition)| {
            let columns = definition.get("columns")?.as_array()?;
            Some((table.clone(), columns.keys().cloned().collect()))
        })
        .collect()
}

fn configure_category_relations(tca: &mut Array, is_flex_form: bool) -> Result<(), Error> {
    for (table, fields) in columns(tca) {
        for field_key in fields {
            let path = [table.clone(), Key::from("columns"), field_key.clone()];
            let (table, field) = (table.to_php_string(), field_key.to_php_string());
            let Some(Value::Array(definition)) = get(tca, &path) else {
                continue;
            };
            if at(definition, &["config", "type"]).and_then(Value::as_str) != Some("category") {
                continue;
            }
            let mut definition = definition.clone();
            if !definition.isset("label") {
                let label = "LLL:EXT:core/Resources/Private/Language/locallang_tca.xlf:sys_category.categories";
                definition.insert("label", label.into());
            }
            let config = writable(definition.get_mut("config").expect("has a type"))?;
            config.insert("foreign_table", "sys_category".into());
            if !config.isset("size") {
                config.insert("size", Value::Int(20));
            }
            if !config.isset("foreign_table_where") {
                let condition = " AND {#sys_category}.{#sys_language_uid} IN (-1, 0)";
                config.insert("foreign_table_where", condition.into());
            }
            if !config.get("relationship").is_some_and(Value::truthy) {
                let relationship = if is_flex_form {
                    "oneToMany"
                } else {
                    "manyToMany"
                };
                config.insert("relationship", relationship.into());
            }
            let relationship = string_at(config, &["relationship"]);
            if is_flex_form && !["oneToOne", "oneToMany"].contains(&relationship.as_str()) {
                return Err(Error::with_code(
                    format!(
                        "\"relationship\" must be one of \"oneToOne\" or \"oneToMany\", \"manyToMany\" is not supported as \"relationship\" for field {field} of type \"category\" in flexform."
                    ),
                    1627640208,
                ));
            }
            if !["oneToOne", "oneToMany", "manyToMany"].contains(&relationship.as_str()) {
                return Err(Error::with_code(
                    format!(
                        "{field} of table {table} is defined as type category with relationship \"{relationship}\", but only \"oneToOne\", \"oneToMany\" and \"manyToMany\" are allowed."
                    ),
                    1627898896,
                ));
            }
            let max_items = config.get("maxitems").cloned().unwrap_or(Value::Null);
            if relationship == "oneToOne" {
                if max_items.to_int() > 1 {
                    return Err(Error::with_code(
                        format!(
                            "{field} of table {table} is defined as type category with an oneToOne relationship. Therefore maxitems must be 1. Otherwise, use oneToMany or manyToMany as relationship instead."
                        ),
                        1627335016,
                    ));
                }
                config.insert("maxitems", Value::Int(1));
            } else if !max_items.truthy() {
                config.insert("maxitems", Value::Int(99999));
            } else if relationship == "oneToMany" && max_items.to_int() == 1 {
                return Err(Error::with_code(
                    format!(
                        "{field} of table {table} is defined as type category with a {relationship} relationship. Therefore, maxitems can not be set to 1. Use oneToOne as relationship instead."
                    ),
                    1627335017,
                ));
            }
            if !config.isset("default") && relationship != "oneToMany" {
                config.insert("default", Value::Int(0));
            }
            if relationship == "manyToMany" && table != "sys_category" {
                replace_strings(
                    config,
                    &[
                        ("MM", "sys_category_record_mm"),
                        ("MM_opposite_field", "items"),
                    ],
                );
                let mut match_fields = match config.get("MM_match_fields") {
                    Some(Value::Array(fields)) => fields.clone(),
                    _ => Array::new(),
                };
                match_fields.insert("tablenames", table.as_str().into());
                match_fields.insert("fieldname", field_key.clone().into_value());
                config.insert("MM_match_fields", match_fields.into());
                let usage = [
                    "sys_category",
                    "columns",
                    "items",
                    "config",
                    "MM_oppositeUsage",
                    &table,
                ];
                let usage = entry(tca, &usage.map(Key::from))?;
                if !usage.truthy() {
                    *usage = Array::new().into();
                }
                let usage = writable(usage)?;
                let field = field_key.into_value();
                if !usage.values().any(|existing| *existing == field) {
                    usage.push(field);
                }
                if !definition.isset("exclude") {
                    definition.insert("exclude", Value::Bool(true));
                }
            }
            *entry(tca, &path)? = definition.into();
        }
    }
    Ok(())
}

/// `$key` as value.
trait IntoValue {
    fn into_value(self) -> Value;
}

impl IntoValue for Key {
    fn into_value(self) -> Value {
        match self {
            Key::Int(int) => Value::Int(int),
            Key::String(string) => Value::String(string),
        }
    }
}

fn configure_file_references(
    tca: &mut Array,
    is_flex_form: bool,
    conf: &Array,
) -> Result<(), Error> {
    for (table_key, fields) in columns(tca) {
        for field in fields {
            let path = [
                table_key.clone(),
                Key::from("columns"),
                field.clone(),
                Key::from("config"),
            ];
            if !matches!(get(tca, &path), Some(Value::Array(_))) {
                continue;
            }
            let config = writable(entry(tca, &path)?)?;
            if config.get("type").and_then(Value::as_str) == Some("file") {
                replace_strings(
                    config,
                    &[
                        ("foreign_table", "sys_file_reference"),
                        ("foreign_field", "uid_foreign"),
                        ("foreign_sortby", "sorting_foreign"),
                        ("foreign_table_field", "tablenames"),
                        ("foreign_label", "uid_local"),
                        ("foreign_selector", "uid_local"),
                    ],
                );
                if at(config, &["foreign_match_fields", "fieldname"]).is_none() {
                    set_at(
                        config,
                        &["foreign_match_fields", "fieldname"],
                        field.into_value(),
                    )?;
                }
                if !is_flex_form {
                    let table = table_key.clone().into_value();
                    set_at(config, &["foreign_match_fields", "tablenames"], table)?;
                }
                configure_file_extensions(config, conf);
            }
            configure_override_child_tca(config, conf);
        }
        let types = tca
            .get_mut(table_key)
            .and_then(Value::as_array_mut)
            .and_then(|table| table.get_mut("types"));
        each_array(types, |definition| {
            each_array(definition.get_mut("columnsOverrides"), |column| {
                if let Some(Value::Array(config)) = column.get_mut("config") {
                    configure_file_extensions(config, conf);
                    configure_override_child_tca(config, conf);
                }
            });
        });
    }
    Ok(())
}

/// Calls the function with every value of an array that is an array itself.
fn each_array(value: Option<&mut Value>, mut function: impl FnMut(&mut Array)) {
    let Some(Value::Array(array)) = value else {
        return;
    };
    for key in array.keys().cloned().collect::<Vec<_>>() {
        if let Some(Value::Array(value)) = array.get_mut(key) {
            function(value);
        }
    }
}

/// `configureAllowedDisallowedInOverrideChildTca()`.
fn configure_override_child_tca(config: &mut Array, conf: &Array) {
    let Some(Value::Array(child)) = config.get_mut("overrideChildTca") else {
        return;
    };
    for part in ["columns", "types"] {
        each_array(child.get_mut(part), |definition| {
            if let Some(Value::Array(config)) = definition.get_mut("config") {
                configure_file_extensions(config, conf);
            }
        });
    }
}

/// `configureAllowedDisallowedFileExtensions()`.
fn configure_file_extensions(config: &mut Array, conf: &Array) {
    for option in ["allowed", "disallowed"] {
        let extensions = match config.get(option) {
            Some(value) if !value.truthy() => continue,
            None => continue,
            Some(Value::Array(list)) => list
                .values()
                .map(Value::to_php_string)
                .collect::<Vec<_>>()
                .join(","),
            Some(value) => value.to_php_string(),
        };
        config.insert(option, prepare_file_extensions(extensions, conf).into());
    }
}

/// `prepareFileExtensions()`.
fn prepare_file_extensions(mut extensions: String, conf: &Array) -> String {
    for (placeholder, path) in [
        ("common-image-types", ["GFX", "imagefile_ext"]),
        ("common-text-types", ["SYS", "textfile_ext"]),
        ("common-media-types", ["SYS", "mediafile_ext"]),
    ] {
        if extensions.contains(placeholder) {
            extensions = extensions.replace(placeholder, &string_at(conf, &path));
        }
    }
    let mut unique: Vec<&str> = Vec::new();
    for extension in trim_explode(",", &extensions, true) {
        if !unique.contains(&extension) {
            unique.push(extension);
        }
    }
    unique.join(",")
}

const TABS: &str = "LLL:EXT:core/Resources/Private/Language/Form/locallang_tabs.xlf:";

/// `addSystemFieldsToShowitemTypes()`.
fn add_system_fields_to_showitem_types(tca: &mut Array) -> Result<(), Error> {
    let table = writable(entry(tca, &[Key::from("tt_content")])?)?;
    let type_field = string_at(table, &["ctrl", "type"]);
    if type_field.is_empty() {
        return Ok(());
    }
    let mut removed: Vec<String> = Vec::new();
    for tab in ["general", "language", "access", "notes"] {
        removed.push(format!("--div--;core.form.tabs:{tab}"));
        removed.push(format!("--div--;{TABS}{tab}"));
    }
    removed.extend(
        ["general", "language", "access", "hidden"]
            .map(|palette| format!("--palette--;;{palette}")),
    );
    removed.extend(["colPos".to_string(), type_field.clone()]);
    let [language_field, pointer_field, editlock, description] = [
        "languageField",
        "transOrigPointerField",
        "editlock",
        "descriptionColumn",
    ]
    .map(|setting| string_at(table, &["ctrl", setting]));
    let enable_columns = match at(table, &["ctrl", "enablecolumns"]) {
        Some(Value::Array(columns)) => columns.clone(),
        _ => Array::new(),
    };
    removed.extend(
        [&language_field, &pointer_field]
            .into_iter()
            .filter(|field| !field.is_empty())
            .cloned(),
    );
    removed.extend(enable_columns.values().map(Value::to_php_string));
    removed.extend(
        [&editlock, &description]
            .into_iter()
            .filter(|field| !field.is_empty())
            .cloned(),
    );

    each_entry(table, "palettes", |name, palette| {
        if !["general", "language", "access", "hidden"].contains(&name) {
            let fields: Vec<String> =
                without_system_fields(&string_at(palette, &["showitem"]), &removed)
                    .into_iter()
                    .map(|(_, field)| field)
                    .collect();
            palette.insert("showitem", fields.join(",").into());
        }
    });

    let palette =
        |name: &str| split_showitem(&string_at(table, &["palettes", name, "showitem"]), &removed);
    let (general, language, hidden, access) = (
        palette("general"),
        palette("language"),
        palette("hidden"),
        palette("access"),
    );
    let truthy = |value: &str| !value.is_empty() && value != "0";

    let first = if general.contains(&type_field) && general.iter().any(|field| field == "colPos") {
        vec!["--palette--;;general".to_string()]
    } else {
        vec![type_field, "colPos".to_string()]
    };
    let mut last: Vec<String> = Vec::new();
    if !language_field.is_empty() {
        last.push("--div--;core.form.tabs:language".to_string());
        if language.contains(&language_field)
            && (pointer_field.is_empty() || language.contains(&pointer_field))
        {
            last.push("--palette--;;language".to_string());
        } else {
            last.push(language_field);
            if truthy(&pointer_field) {
                last.push(pointer_field);
            }
        }
    }
    if !enable_columns.is_empty() || !editlock.is_empty() {
        last.push("--div--;core.form.tabs:access".to_string());
        let column = |name: &str| {
            enable_columns
                .isset(name)
                .then(|| string_at(&enable_columns, &[name]))
        };
        if let Some(disabled) = column("disabled") {
            last.push(if hidden.contains(&disabled) {
                "--palette--;;hidden".to_string()
            } else {
                disabled
            });
        }
        let mut restrictions: Vec<String> = ["starttime", "endtime", "fe_group"]
            .into_iter()
            .filter_map(column)
            .collect();
        restrictions.extend(truthy(&editlock).then(|| editlock.clone()));
        if !restrictions.is_empty() {
            if restrictions.iter().all(|field| access.contains(field)) {
                last.push("--palette--;;access".to_string());
            } else {
                last.extend(restrictions);
            }
        }
    }
    if !description.is_empty() {
        last.push(format!("--div--;core.form.tabs:notes,{description}"));
    }

    each_entry(table, "types", |_, definition| {
        let fields = without_system_fields(&string_at(definition, &["showitem"]), &removed);
        let (mut fields, extended) = extract_extended_parts(fields);
        let mut parts = first.clone();
        // Only when the first field of the original list is still there
        if fields
            .first()
            .is_some_and(|(index, field)| *index == 0 && field.starts_with("--div--"))
        {
            parts.insert(0, fields.remove(0).1);
        }
        parts.extend(fields.into_iter().map(|(_, field)| field));
        parts.extend(last.iter().cloned());
        parts.extend(extended);
        definition.insert("showitem", parts.join(",").trim_matches(',').into());
    });
    Ok(())
}

/// Calls the function with every entry of `$table[$part]` that is an array.
fn each_entry(table: &mut Array, part: &str, mut function: impl FnMut(&str, &mut Array)) {
    let Some(Value::Array(entries)) = table.get_mut(part) else {
        return;
    };
    for key in entries.keys().cloned().collect::<Vec<_>>() {
        if let Some(Value::Array(entry)) = entries.get_mut(key.clone()) {
            function(&key.to_php_string(), entry);
        }
    }
}

/// `removeCustomFieldLabels()` for the parts of a showitem string.
fn split_showitem(showitem: &str, system_fields: &[String]) -> Vec<String> {
    let is_system_field = |field: &String| system_fields.contains(field);
    trim_explode(",", showitem, true)
        .into_iter()
        .map(|item| {
            if item.starts_with("--div--") {
                return item.to_string();
            }
            let without_label = if item.starts_with("--palette--") {
                let parts = trim_explode_limit(";", item, true, 3);
                (parts.len() == 3).then(|| format!("--palette--;;{}", parts[2]))
            } else {
                trim_explode_limit(";", item, true, 2).into_iter().next()
            };
            without_label
                .filter(is_system_field)
                .unwrap_or_else(|| item.to_string())
        })
        .collect()
}

/// The parts of a showitem string that are no system fields, with their original index.
fn without_system_fields(showitem: &str, system_fields: &[String]) -> Vec<(usize, String)> {
    split_showitem(showitem, system_fields)
        .into_iter()
        .enumerate()
        .filter(|(_, field)| !system_fields.contains(field))
        .collect()
}

/// `extractExtendedParts()`: the tab "extended" and its fields are moved to the end.
fn extract_extended_parts(fields: Vec<(usize, String)>) -> (Vec<(usize, String)>, Vec<String>) {
    let is_extended = |field: &str| {
        field == "--div--;core.form.tabs:extended"
            || field.strip_prefix("--div--;") == Some(&format!("{TABS}extended"))
    };
    let mut remaining = Vec::new();
    let mut extended = Vec::new();
    let mut in_tab = false;
    let mut fields = fields.into_iter();
    for (index, field) in fields.by_ref() {
        if is_extended(&field) {
            in_tab = true;
            extended.push(field);
        } else if !in_tab {
            remaining.push((index, field));
        } else if field.starts_with("--div--") {
            remaining.push((index, field));
            break;
        } else {
            extended.push(field);
        }
    }
    remaining.extend(fields);
    (remaining, extended)
}

/// `addIgnoredPageTypeRestrictionRecords()`.
fn add_ignored_page_type_restriction_records(tca: &mut Array) -> Result<(), Error> {
    let tables: Vec<Value> = tca
        .iter()
        .filter(|(_, definition)| {
            definition
                .as_array()
                .and_then(|definition| {
                    at(
                        definition,
                        &["ctrl", "security", "ignorePageTypeRestriction"],
                    )
                })
                .is_some_and(Value::truthy)
        })
        .map(|(table, _)| table.clone().into_value())
        .collect();
    if tables.is_empty() {
        return Ok(());
    }
    let path = ["pages", "ctrl", "defaultAllowedRecordTypes"];
    let existing = at(tca, &path)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let merged = crate::array::merge(&existing, &Array::list(tables));
    // `array_unique()` keeps the keys
    let mut seen: Vec<String> = Vec::new();
    let mut unique = Array::new();
    for (key, value) in merged {
        let text = value.to_php_string();
        if !seen.contains(&text) {
            seen.push(text);
            unique.insert(key, value);
        }
    }
    set_at(tca, &path, unique)
}
