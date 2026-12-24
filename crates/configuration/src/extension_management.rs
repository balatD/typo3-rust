//! `TYPO3\CMS\Core\Utility\ExtensionManagementUtility` and
//! `TYPO3\CMS\Extbase\Utility\ExtensionUtility`, working on a given TCA or `TYPO3_CONF_VARS`.

use typo3_core::php::{trim, trim_explode, trim_explode_limit};
use typo3_php::pcre::{preg_match, preg_match_all, preg_quote, preg_replace, preg_split};

use crate::array::{at, entry, merge, replace_recursive, set_at, writable};
use crate::localconf::Localconf;
use crate::{Array, Error, Key, Value};

fn keys(path: &[&str]) -> Vec<Key> {
    path.iter().map(|key| Key::from(*key)).collect()
}

fn text(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes)
        .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned())
}

/// The patterns are built from quoted names, so they only fail when PCRE hits a limit.
fn pattern_error<T>(result: Result<T, typo3_php::pcre::PregError>) -> Result<T, Error> {
    result.map_err(|error| Error::new(format!("{error:?}")))
}

/// `addTCAcolumns()`.
pub fn add_tca_columns(tca: &mut Array, table: &str, columns: &Array) {
    if let Some(Value::Array(existing)) = tca
        .get_mut(table)
        .and_then(Value::as_array_mut)
        .and_then(|table| table.get_mut("columns"))
    {
        *existing = merge(existing, columns);
    }
}

/// The names of the palettes in a "showitem" string as `addToAllTCAtypes()` finds them.
fn palette_names(showitem: &str) -> Result<Vec<String>, Error> {
    let pattern = r"/(?:^|,)
        (?:
            \s*\-\-palette\-\-;[^;]*;([^,$]*)|
            \s*\b[^;,]+\b(?:;[^;]*;([^;,]+))?[^,]*
        )/x";
    let matches = pattern_error(preg_match_all(pattern.as_bytes(), showitem.as_bytes()))?;
    Ok([1, 2]
        .into_iter()
        .flat_map(|group| {
            matches
                .iter()
                .map(move |found| found.get(group).unwrap_or_default().to_vec())
        })
        .map(text)
        .filter(|name| !name.is_empty() && name != "0")
        .collect())
}

/// `addToAllTCAtypes()`.
pub fn add_to_all_tca_types(
    tca: &mut Array,
    table: &str,
    new_fields: &str,
    type_list: &str,
    position: &str,
) -> Result<(), Error> {
    let new_fields = trim(new_fields);
    let Some(Value::Array(types)) = at(tca, &[table, "types"]) else {
        return Ok(());
    };
    if new_fields.is_empty() {
        return Ok(());
    }
    let types: Vec<Key> = types.keys().cloned().collect();
    let (position_identifier, entity) = position_parts(position);
    let entity_pattern = [
        b"/\\b",
        preg_quote(entity.as_bytes(), Some(b'/')).as_slice(),
        b"\\b/",
    ]
    .concat();
    let mut palettes_changed: Vec<String> = Vec::new();
    let type_list_items = trim_explode(",", type_list, true);
    for type_name in types {
        let type_name = type_name.to_php_string();
        if !type_list.is_empty() && !type_list_items.contains(&type_name.as_str()) {
            continue;
        }
        let Some(showitem) = at(tca, &[table, "types", &type_name, "showitem"]) else {
            continue;
        };
        let showitem = showitem.to_php_string();
        if trim_explode(",", &showitem, true).contains(&new_fields) {
            continue;
        }
        let mut field_exists = false;
        let mut new_position = String::new();
        if matches!(at(tca, &[table, "palettes"]), Some(Value::Array(_))) {
            for palette in palette_names(&showitem)? {
                if at(tca, &[table, "palettes", &palette]).is_none() {
                    continue;
                }
                let contains_entity = |tca: &Array| {
                    let palette =
                        crate::array::string_at(tca, &[table, "palettes", &palette, "showitem"]);
                    pattern_error(preg_match(&entity_pattern, palette.as_bytes()))
                        .map(|found| found.is_some())
                };
                match position_identifier.as_str() {
                    "after" | "before" => {
                        if contains_entity(tca)? || entity == format!("palette:{palette}") {
                            new_position = format!("{position_identifier}:--palette--;;{palette}");
                        }
                    }
                    "replace" => {
                        // Another type may use the same palette
                        if palettes_changed.contains(&palette) {
                            field_exists = true;
                        } else if contains_entity(tca)? {
                            add_fields_to_palette(tca, table, &palette, new_fields, position)?;
                            palettes_changed.push(palette);
                            field_exists = true;
                        }
                    }
                    _ => {}
                }
            }
        }
        if !field_exists {
            let position = if new_position.is_empty() {
                position
            } else {
                &new_position
            };
            let showitem = execute_positioned_string_insertion(&showitem, new_fields, position)?;
            set_at(tca, &[table, "types", &type_name, "showitem"], showitem)?;
        }
    }
    Ok(())
}

/// "after:field" as location and name.
fn position_parts(position: &str) -> (String, String) {
    let mut parts = trim_explode_limit(":", position, false, 2).into_iter();
    (
        parts.next().unwrap_or_default(),
        parts.next().unwrap_or_default(),
    )
}

/// `addFieldsToPalette()`.
pub fn add_fields_to_palette(
    tca: &mut Array,
    table: &str,
    palette: &str,
    fields: &str,
    position: &str,
) -> Result<(), Error> {
    if at(tca, &[table]).is_none() {
        return Ok(());
    }
    let data = entry(tca, &keys(&[table, "palettes", palette]))?;
    let showitem = match data {
        Value::Array(data) => {
            let existing = data
                .get("showitem")
                .map_or(String::new(), Value::to_php_string);
            execute_positioned_string_insertion(&existing, fields, position)?
        }
        _ => remove_duplicates_for_insertion(fields, "")?,
    };
    writable(data)?.insert("showitem", showitem.into());
    Ok(())
}

/// The key of the first item that is or contains the value (`ArrayUtility::filterByValueRecursive()`).
fn find_item(items: &Array, needle: &str) -> Option<usize> {
    fn contains(value: &Value, needle: &str) -> bool {
        match value {
            Value::Array(array) => array.values().any(|value| contains(value, needle)),
            value => value.as_str() == Some(needle),
        }
    }
    items.values().position(|item| contains(item, needle))
}

/// `addTcaSelectItem()`.
pub fn add_tca_select_item(
    tca: &mut Array,
    table: &str,
    field: &str,
    mut item: Array,
    relative_to_field: &str,
    relative_position: &str,
) -> Result<(), Error> {
    if table == "tt_content" && field == "CType" && !item.isset("group") {
        item.insert("group", "default".into());
    }
    if !["", "before", "after", "replace"].contains(&relative_position) {
        return Err(Error::with_code(
            "Relative position must be either empty or one of \"before\", \"after\", \"replace\".",
            1303236967,
        ));
    }
    let path = [table, "columns", field, "config", "items"];
    let Some(Value::Array(items)) = at(tca, &path) else {
        return Err(Error::with_code(
            "Given select field item list was not found.",
            1303237468,
        ));
    };
    let mut items: Vec<Value> = items.values().cloned().collect();
    let position = if relative_position.is_empty() {
        None
    } else {
        find_item(&Array::list(items.iter().cloned()), relative_to_field)
    };
    match (position, relative_position) {
        (Some(position), "replace") => items[position] = item.into(),
        (Some(position), "before") => items.insert(position, item.into()),
        (Some(position), _) => items.insert(position + 1, item.into()),
        (None, _) => items.push(item.into()),
    }
    set_at(tca, &path, Array::list(items))
}

/// `addTcaSelectItemGroup()`.
pub fn add_tca_select_item_group(
    tca: &mut Array,
    table: &str,
    field: &str,
    group: &str,
    label: &str,
    position: &str,
) -> Result<(), Error> {
    if !matches!(
        at(tca, &[table, "columns", field, "config"]),
        Some(Value::Array(_))
    ) {
        return Err(Error::with_code(
            "Given select field item list was not found.",
            1586728563,
        ));
    }
    let path = [table, "columns", field, "config", "itemGroups"];
    let mut groups = at(tca, &path)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if groups.isset(group) {
        return Ok(());
    }
    let (mut position, position_group) = position.split_once(':').unwrap_or((position, ""));
    if ["before", "after"].contains(&position) && !groups.isset(position_group) {
        position = "bottom";
    }
    match position {
        "before" | "after" => {
            let mut result = Array::new();
            for (existing, existing_label) in groups.iter() {
                // Compared strictly, so a numeric group is never found
                let found = existing.as_str() == Some(position_group);
                if found && position == "before" {
                    result.insert(group, label.into());
                }
                result.insert(existing.clone(), existing_label.clone());
                if found && position == "after" {
                    result.insert(group, label.into());
                }
            }
            groups = result;
        }
        "top" => {
            groups = merge(
                &[(Key::from(group), label.into())].into_iter().collect(),
                &groups,
            )
        }
        _ => groups.insert(group, label.into()),
    }
    set_at(tca, &path, groups)
}

/// `addUserSetting()`.
pub fn add_user_setting(
    tca: &mut Array,
    field: &str,
    configuration: Array,
    position: &str,
) -> Result<(), Error> {
    let settings = ["be_users", "columns", "user_settings"];
    set_at(
        tca,
        &[&settings[..], &["columns", field]].concat(),
        configuration,
    )?;
    let path = [&settings[..], &["showitem"]].concat();
    let showitem = crate::array::string_at(tca, &path);
    let showitem = execute_positioned_string_insertion(&showitem, field, position)?;
    set_at(tca, &path, showitem)
}

/// `executePositionedStringInsertion()`.
pub fn execute_positioned_string_insertion(
    list: &str,
    insertion: &str,
    position: &str,
) -> Result<String, Error> {
    let list = list.trim_matches([',', ' ', '\t', '\n', '\r', '\0', '\x0B']);
    let (location, name) = position_parts(position);
    let insertion = if location == "replace" {
        insertion.to_string()
    } else {
        remove_duplicates_for_insertion(insertion, list)?
    };
    if insertion.is_empty() {
        return Ok(list.to_string());
    }
    if list.is_empty() {
        return Ok(insertion);
    }
    if position.is_empty() {
        return Ok(format!("{list}, {insertion}"));
    }
    // "after:--palette--;;title" also finds a palette with a label
    let name = text(preg_quote(name.as_bytes(), Some(b'/'))).replace(";;", ";[^;]*;");
    let pattern = format!("/(^|,\\s*)({name})(;[^,$]+)?(,|$)/");
    let replacement = match location.as_str() {
        "after" => format!("$1$2$3, {insertion}$4"),
        "before" => format!("$1{insertion}, $2$3$4"),
        "replace" => format!("$1{insertion}$4"),
        _ => return Ok(format!("{list}, {insertion}")),
    };
    let result = preg_replace(
        pattern.as_bytes(),
        replacement.as_bytes(),
        list.as_bytes(),
        -1,
    );
    let result = text(pattern_error(result)?);
    if result == list {
        return Ok(format!("{list}, {insertion}"));
    }
    Ok(result)
}

/// `removeDuplicatesForInsertion()`.
pub fn remove_duplicates_for_insertion(insertion: &str, list: &str) -> Result<String, Error> {
    let mut existing: Vec<String> = Vec::new();
    if !list.is_empty() {
        let matches = pattern_error(preg_match_all(
            b"/(?:^|,)\\s*\\b([^;,]+)\\b[^,]*/",
            list.as_bytes(),
        ))?;
        existing.extend(
            matches
                .iter()
                .map(|found| text(found.get(1).unwrap_or_default().to_vec())),
        );
    }
    let mut result: Vec<String> = Vec::new();
    for field in pattern_error(preg_split(b"/\\s*,\\s*/", insertion.as_bytes(), -1, 0))? {
        let field = text(field);
        let name = field.split(';').next().unwrap_or_default().to_string();
        if name == "--linebreak--" || !result.contains(&name) && !existing.contains(&name) {
            result.push(field);
        }
    }
    Ok(result.join(", "))
}

/// A `Schema\Struct\SelectItem` of type "select".
struct SelectItem {
    label: String,
    value: Value,
    icon: Option<String>,
    group: Option<String>,
    description: Value,
    icon_overlay: Option<String>,
}

impl SelectItem {
    /// `SelectItem::fromTcaItemArray()`.
    fn from_tca(item: &Array) -> Result<Self, Error> {
        let get = |name: &str, index: i64| {
            [Key::from(name), Key::Int(index)]
                .into_iter()
                .find_map(|key| item.get(key).filter(|value| !value.is_null()))
        };
        let nullable_string = |name: &str, value: Option<&Value>| match value {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(value)) => Ok(Some(value.clone())),
            Some(value) => Err(Error::new(format!(
                "\"{name}\" of an item is of type {}",
                value.gettype()
            ))),
        };
        let value = get("value", 1).cloned().unwrap_or(Value::Null);
        if !matches!(value, Value::Null | Value::Int(_) | Value::String(_)) {
            return Err(Error::new(format!(
                "\"value\" of an item is of type {}",
                value.gettype()
            )));
        }
        Ok(Self {
            label: get("label", 0).map_or(String::new(), Value::to_php_string),
            value,
            icon: nullable_string("icon", get("icon", 2))?,
            group: get("group", 3).map(Value::to_php_string),
            description: get("description", 4).cloned().unwrap_or(Value::Null),
            icon_overlay: nullable_string("iconOverlay", item.get("iconOverlay"))?,
        })
    }

    /// The icon if it is truthy.
    fn icon(&self) -> Option<&str> {
        self.icon
            .as_deref()
            .filter(|icon| !icon.is_empty() && *icon != "0")
    }

    fn with_default_group(mut self, group: &str) -> Self {
        self.group.get_or_insert_with(|| group.to_string());
        self
    }

    fn to_array(&self) -> Array {
        let nullable = |value: &Option<String>| value.as_deref().map_or(Value::Null, Value::from);
        [
            ("label", self.label.as_str().into()),
            ("value", self.value.clone()),
            ("icon", nullable(&self.icon)),
            ("iconOverlay", nullable(&self.icon_overlay)),
            ("group", nullable(&self.group)),
            ("description", self.description.clone()),
        ]
        .into_iter()
        .map(|(key, value)| (Key::from(key), value))
        .collect()
    }
}

const EXTENDED_TABS: [&str; 2] = [
    "--div--;core.form.tabs:extended",
    "--div--;LLL:EXT:core/Resources/Private/Language/Form/locallang_tabs.xlf:extended",
];

/// `addRecordType()`.
pub fn add_record_type(
    tca: &mut Array,
    item: &Array,
    showitem: &str,
    mut type_information: Array,
    position: &str,
    table: &str,
) -> Result<(), Error> {
    let item = SelectItem::from_tca(item)?;
    let value = item.value.to_php_string();
    let Some(type_field) = at(tca, &[table, "ctrl", "type"]).map(Value::to_php_string) else {
        return Err(Error::with_code(
            format!(
                "Cannot add record type \"{value}\" for TCA table \"{table}\" without type field defined."
            ),
            1725997543,
        ));
    };
    if let Some(icon) = item.icon() {
        set_at(tca, &[table, "ctrl", "typeicon_classes", &value], icon)?;
    }
    let item = item.with_default_group("default");
    let mut relative = trim_explode_limit(":", position, true, 2).into_iter();
    let relative_position = relative.next().unwrap_or_default();
    add_tca_select_item(
        tca,
        table,
        &type_field,
        item.to_array(),
        &relative.next().unwrap_or_default(),
        &relative_position,
    )?;
    let mut showitem = showitem.trim_matches([',', ' ']).to_string();
    if !showitem.is_empty() {
        if !EXTENDED_TABS.iter().any(|tab| showitem.contains(tab)) {
            showitem = format!("{showitem},{}", EXTENDED_TABS[0]);
        }
        showitem.push(',');
    }
    type_information.insert("showitem", showitem.into());
    set_at(tca, &[table, "types", &value], type_information)
}

/// `addPlugin()`.
pub fn add_plugin(tca: &mut Array, item: &Array, flex_form: &str) -> Result<(), Error> {
    add_plugin_item(tca, SelectItem::from_tca(item)?, flex_form)
}

fn add_plugin_item(tca: &mut Array, item: SelectItem, flex_form: &str) -> Result<(), Error> {
    let is_string = item.value.as_str().is_some();
    let value = item.value.to_php_string();
    let icon_path = ["tt_content", "ctrl", "typeicon_classes", &value];
    if let Some(icon) = item.icon()
        && at(tca, &icon_path).is_none()
    {
        set_at(tca, &icon_path, icon)?;
    }
    let item = item.with_default_group("plugins").to_array();
    let items = entry(
        tca,
        &keys(&["tt_content", "columns", "CType", "config", "items"]),
    )?;
    let items = writable(items)?;
    let existing = items
        .iter()
        .find(|(_, item)| {
            item.get("value")
                .map_or(String::new(), Value::to_php_string)
                == value
        })
        .map(|(index, _)| index.clone());
    if let Some(index) = existing {
        items.insert(index, item.into());
        return Ok(());
    }
    items.push(item.into());
    let header = at(tca, &["tt_content", "types", "header"]).cloned();
    if at(tca, &["tt_content", "types", &value]).is_none()
        && let Some(header) = header
    {
        set_at(tca, &["tt_content", "types", &value], header)?;
    }
    if !flex_form.is_empty() {
        if !is_string {
            return Err(Error::new(
                "a plugin with a FlexForm needs a string as \"value\"",
            ));
        }
        let overrides = ["columnsOverrides", "pi_flexform", "config", "ds"];
        set_at(
            tca,
            &[&["tt_content", "types", &value][..], &overrides].concat(),
            flex_form,
        )?;
        add_to_all_tca_types(
            tca,
            "tt_content",
            "--div--;core.form.tabs:plugin, pi_flexform",
            &value,
            "after:palette:headers",
        )?;
    }
    Ok(())
}

/// `checkPluginNameFormat()` and `checkExtensionNameFormat()`.
fn check_plugin_names(extension: &str, plugin: &str) -> Result<(), Error> {
    let empty = |value: &str| value.is_empty() || value == "0";
    if empty(plugin) {
        return Err(Error::with_code(
            "The plugin name must not be empty",
            1239891988,
        ));
    }
    if empty(extension) {
        return Err(Error::with_code(
            "The extension name must not be empty",
            1239891990,
        ));
    }
    Ok(())
}

/// `ExtensionUtility::registerPlugin()`.
#[allow(clippy::too_many_arguments)]
pub fn register_plugin(
    tca: &mut Array,
    extension: &str,
    plugin: &str,
    title: &str,
    icon: Option<&str>,
    group: Option<&str>,
    description: &str,
    flex_form: &str,
) -> Result<(), Error> {
    let empty = |value: &str| value.is_empty() || value == "0";
    check_plugin_names(extension, plugin)?;
    // ucwords() only changes the case, which strtolower() undoes
    let signature = format!("{}_{plugin}", extension.replace(['_', ' '], "")).to_ascii_lowercase();
    let item = SelectItem {
        label: if empty(title) { plugin } else { title }.to_string(),
        value: signature.into(),
        icon: Some(icon.unwrap_or("content-plugin").to_string()),
        group: group.map(str::to_string),
        description: description.into(),
        icon_overlay: None,
    };
    add_plugin_item(tca, item, flex_form)
}

/// `addStaticFile()`.
pub fn add_static_file(
    tca: &mut Array,
    extension: &str,
    path: &str,
    title: &str,
) -> Result<(), Error> {
    let empty = |value: &str| value.is_empty() || value == "0";
    if empty(extension) {
        return Err(Error::with_code("No extension key given.", 1507321291));
    }
    if empty(path) {
        return Err(Error::with_code("No file path given.", 1507321297));
    }
    if matches!(at(tca, &["sys_template", "columns"]), Some(Value::Array(_))) {
        let list = [
            "sys_template",
            "columns",
            "include_static_file",
            "config",
            "items",
        ];
        add_file_item(tca, &list, extension, path, title)?;
    }
    Ok(())
}

/// `registerPageTSConfigFile()`.
pub fn register_page_ts_config_file(
    tca: &mut Array,
    extension: &str,
    path: &str,
    title: &str,
) -> Result<(), Error> {
    let empty = |value: &str| value.is_empty() || value == "0";
    if empty(extension) {
        return Err(Error::with_code("No extension key given.", 1447789490));
    }
    if empty(path) {
        return Err(Error::with_code("No file path given.", 1447789491));
    }
    if !matches!(at(tca, &["pages", "columns"]), Some(Value::Array(_))) {
        return Err(Error::with_code(
            "No TCA definition for table \"pages\".",
            1447789492,
        ));
    }
    let list = ["pages", "columns", "tsconfig_includes", "config", "items"];
    add_file_item(tca, &list, extension, path, title)
}

/// Adds an item for a file of an extension to a select field.
fn add_file_item(
    tca: &mut Array,
    list: &[&str],
    extension: &str,
    path: &str,
    title: &str,
) -> Result<(), Error> {
    let item: Array = [
        ("label", trim(&format!("{title} ({extension})")).into()),
        (
            "value",
            format!("EXT:{extension}/{path}").replace(',', "").into(),
        ),
    ]
    .into_iter()
    .map(|(key, value): (&str, Value)| (Key::from(key), value))
    .collect();
    writable(entry(tca, &keys(list))?)?.push(item.into());
    Ok(())
}

/// `Resource\Driver\DriverRegistry::addDriversToTCA()` with the drivers of `TYPO3_CONF_VARS`.
pub(crate) fn add_file_storage_drivers(tca: &mut Array, conf: &Array) -> Result<(), Error> {
    let Some(Value::Array(drivers)) = at(conf, &["SYS", "fal", "registeredDrivers"]) else {
        return Ok(());
    };
    for (short_name, driver) in drivers.iter() {
        let get = |name: &str| driver.get(name).map_or(String::new(), Value::to_php_string);
        let or = |value: String, default: String| match value.as_str() {
            "" | "0" => default,
            _ => value,
        };
        let short_name = or(
            or(short_name.to_php_string(), get("shortName")),
            get("class"),
        );
        let item: Array = [
            (Key::from("label"), or(get("label"), get("class")).into()),
            (Key::from("value"), short_name.clone().into()),
        ]
        .into_iter()
        .collect();
        let storage = "sys_file_storage";
        set_at(
            tca,
            &[storage, "columns", "driver", "config", "items", &short_name],
            item,
        )?;
        let mut definition = at(tca, &[storage, "types", "0"])
            .cloned()
            .unwrap_or(Value::Null);
        let flex_form = get("flexFormDS");
        if !flex_form.is_empty() && flex_form != "0" {
            let path = ["columnsOverrides", "configuration", "config", "ds"];
            set_at(writable(&mut definition)?, &path, flex_form)?;
        }
        set_at(tca, &[storage, "types", &short_name], definition)?;
    }
    Ok(())
}

/// `array_replace_recursive($config, $values)` with string values.
pub(crate) fn replace_strings(config: &mut Array, values: &[(&str, &str)]) {
    let values: Array = values
        .iter()
        .map(|(key, value)| (Key::from(*key), Value::from(*value)))
        .collect();
    replace_recursive(config, &values);
}

/// `$array[$k1]... .= $text`, with a line break before it when `break_line` and there is a text.
fn append(array: &mut Array, path: &[&str], text: &str, break_line: bool) -> Result<(), Error> {
    let mut content = crate::array::string_at(array, path);
    if break_line && !content.is_empty() && content != "0" {
        content.push('\n');
    }
    set_at(array, path, content + text)
}

/// `addTypoScriptSetup()` and `addTypoScriptConstants()`.
pub fn add_default_typo_script(
    conf: &mut Array,
    kind: &str,
    content: &str,
    include_in_site_sets: bool,
) -> Result<(), Error> {
    let name = format!("defaultTypoScript_{kind}");
    append(conf, &["FE", &name], content, true)?;
    if include_in_site_sets {
        append(
            conf,
            &["FE", &format!("{name}."), "siteSets"],
            content,
            true,
        )?;
    }
    Ok(())
}

/// `addService()`.
pub fn add_service(
    localconf: &mut Localconf,
    extension: &str,
    service_type: &str,
    service_key: &str,
    mut info: Array,
) -> Result<(), Error> {
    if service_type.is_empty() || service_type == "0" {
        return Err(Error::with_code("No serviceType given.", 1507321535));
    }
    let (Some(Value::Int(priority)), Some(Value::String(subtypes))) =
        (info.get("priority"), info.get("subtype"))
    else {
        return Err(Error::new(
            "\"info\" needs an integer \"priority\" and a string \"subtype\"",
        ));
    };
    let subtypes: Array = trim_explode(",", subtypes, false)
        .into_iter()
        .map(|subtype| (Key::from(subtype), subtype.into()))
        .collect();
    let priority = Value::Int((*priority).clamp(0, 100));
    info.insert("priority", priority);
    info.insert("extKey", extension.into());
    info.insert("serviceKey", service_key.into());
    info.insert("serviceType", service_type.into());
    if let Some(Value::Array(changes)) =
        at(&localconf.conf, &["T3_SERVICES", service_type, service_key])
    {
        info = merge(&info, changes);
    }
    let systems = crate::array::string_at(&info, &["os"]);
    if info.get("available").is_some_and(Value::truthy)
        && !systems.is_empty()
        && !trim_explode(",", &systems.to_ascii_uppercase(), false).contains(&"UNIX")
    {
        info.insert("available", Value::Bool(false));
    }
    info.insert("serviceSubTypes", subtypes.into());
    set_at(&mut localconf.services, &[service_type, service_key], info)
}

/// `ExtensionUtility::resolveControllerAliasFromControllerClassName()`.
fn controller_alias(class: &str) -> &str {
    let Some(name) = class.strip_suffix("Controller") else {
        return "";
    };
    // A position of 0 counts as not found
    match name.rfind("Controller\\") {
        Some(position) => &name[position + "Controller\\".len()..],
        None => match name.rfind('\\') {
            Some(position) if position > 0 => &name[position + 1..],
            _ => name,
        },
    }
}

/// `ExtensionUtility::configurePlugin()`.
pub fn configure_plugin(
    conf: &mut Array,
    extension: &str,
    plugin: &str,
    controller_actions: &Array,
    non_cacheable_actions: &Array,
    plugin_type: &str,
) -> Result<(), Error> {
    check_plugin_names(extension, plugin)?;
    if plugin_type != "CType" {
        return Err(Error::with_code(
            "Fifth parameter $pluginType has to be omitted or set to \"CType\"",
            1730801526,
        ));
    }
    let extension: String = extension
        .split(['_', ' '])
        .map(|word| match word.split_at_checked(1) {
            Some((first, rest)) => first.to_ascii_uppercase() + rest,
            None => word.to_string(),
        })
        .collect();
    let path = [
        "EXTCONF",
        "extbase",
        "extensions",
        &extension,
        "plugins",
        plugin,
    ];
    if !matches!(at(conf, &path), Some(Value::Array(_))) {
        set_at(conf, &path, Array::new())?;
    }
    let actions = |actions: &Value| match actions {
        Value::Array(actions) => actions.clone(),
        actions => trim_explode(",", &actions.to_php_string(), false)
            .into_iter()
            .map(Value::from)
            .enumerate()
            .map(|(index, action)| (Key::Int(index as i64), action))
            .collect(),
    };
    for (class, list) in controller_actions.iter() {
        let class = class.to_php_string();
        let mut controller: Array = [
            ("className", class.as_str().into()),
            ("alias", controller_alias(&class).into()),
            ("actions", actions(list).into()),
        ]
        .into_iter()
        .map(|(key, value): (&str, Value)| (Key::from(key), value))
        .collect();
        if let Some(list) = non_cacheable_actions.get(class.as_str()).map(actions)
            && !list.is_empty()
        {
            controller.insert("nonCacheableActions", list.into());
        }
        set_at(
            conf,
            &[&path[..], &["controllers", &class]].concat(),
            controller,
        )?;
    }
    let signature = format!("{extension}_{plugin}").to_ascii_lowercase();
    let typo_script = format!(
        "\n# Setting {extension} plugin TypoScript\n\
         tt_content.{signature} =< lib.contentElement\n\
         tt_content.{signature} {{\n    templateName = Generic\n    20 = EXTBASEPLUGIN\n    20 {{\n\
         \x20       extensionName = {extension}\n        pluginName = {plugin}\n    }}\n}}"
    );
    let position = Value::from("defaultContentRendering");
    add_typo_script(conf, &extension, "setup", &typo_script, &position, true)
}

/// `addTypoScript()`.
pub fn add_typo_script(
    conf: &mut Array,
    key: &str,
    kind: &str,
    content: &str,
    after_static_uid: &Value,
    include_in_site_sets: bool,
) -> Result<(), Error> {
    if !["setup", "constants"].contains(&kind) {
        return Err(Error::with_code(
            format!(
                "Argument $type must be set to either \"setup\" or \"constants\" when calling addTypoScript from extension \"{key}\""
            ),
            1507321200,
        ));
    }
    let content = format!(
        "\n\n[GLOBAL]\n#############################################\n\
         ## TypoScript added by extension \"{key}\"\n\
         #############################################\n\n{content}"
    );
    let name = format!("defaultTypoScript_{kind}");
    let nested = format!("{name}.");
    if after_static_uid.truthy() {
        let position = match after_static_uid {
            // Formerly the static template 43
            Value::Int(43) => "defaultContentRendering".to_string(),
            Value::String(uid) if typo3_core::php::numeric(uid) == Some(43.0) => {
                "defaultContentRendering".to_string()
            }
            uid => uid.to_php_string(),
        };
        return append(conf, &["FE", &nested, &position], &content, false);
    }
    append(conf, &["FE", &name], &content, false)?;
    if include_in_site_sets {
        append(conf, &["FE", &nested, "siteSets"], &content, false)?;
    }
    Ok(())
}
