//! `NewContentElementController` (`new_content_element_wizard`): the wizard listing the content
//! types of the `CType` field and the `mod.wizards.newContentElement` page TSconfig, filtered by
//! the column restrictions of the backend layout, `TCEFORM` and the user's `authMode` access,
//! with links to FormEngine (`record_edit`) or `tce_db` for types created without a form, and the
//! position map of the wizard opened without a column (`move_wizard::PositionMap`).

use typo3_frontend::Response;
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::page_layout::backend_layout::{
    BackendLayoutCache, backend_layout_for_page, col_pos_configuration,
};
use crate::php::{key_string, to_int, to_string};
use crate::shell::Shell;
use crate::simple_data_handler::{parameter, sanitize_local_url};
use crate::view::{fluid_error, value_string};

/// `$array[$key]` of an array value.
fn array_at(array: &Array, key: &str) -> Array {
    match array.get(&Key::from(key)) {
        Some(Value::Array(value)) => value.clone(),
        _ => Array::new(),
    }
}

fn string_at(array: &Array, key: &str) -> String {
    array
        .get(&Key::from(key))
        .map(to_string)
        .unwrap_or_default()
}

/// `GeneralUtility::trimExplode(',', $value, true)`.
fn trim_explode(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(|item| item.trim().to_string())
        .filter(|item| !item.is_empty())
        .collect()
}

/// The request variables of `handleRequest()`.
struct Wizard<'s, 'a> {
    shell: &'s Shell<'s, 'a>,
    id: i64,
    sys_language: i64,
    return_url: String,
    col_pos: Option<i64>,
    uid_pid: i64,
    page_info: Array,
}

/// `handleRequest()`.
pub(crate) fn handle_request(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let int = |name: &str, default: i64| {
        parameter(request, name)
            .map(|value| to_int(&value))
            .unwrap_or(default)
    };
    let id = int("id", 0);
    let utility = shell.utility();
    let page_info = typo3_backend_utility::record::read_page_access(
        &utility,
        id,
        &utility.page_perms_clause(1),
    )?
    .unwrap_or_default();
    drop(utility);
    let wizard = Wizard {
        shell: &shell,
        id,
        sys_language: int("sys_language_uid", 0),
        return_url: sanitize_local_url(
            &parameter(request, "returnUrl")
                .map(|value| to_string(&value))
                .unwrap_or_default(),
            request,
            &scope.instance.environment,
        ),
        col_pos: parameter(request, "colPos").map(|value| to_int(&value)),
        uid_pid: int("uid_pid", 0),
        page_info,
    };
    let action = parameter(request, "action")
        .map(|value| to_string(&value))
        .unwrap_or_else(|| "wizard".into());
    match action.as_str() {
        "wizard" => wizard.wizard_action(),
        "positionMap" => wizard.position_map_action(request),
        _ => Ok(Response::html("Action not allowed", 400, &[])),
    }
}

impl Wizard<'_, '_> {
    /// `wizardAction()`.
    fn wizard_action(&self) -> Result<Response, Error> {
        if self.id == 0 || self.page_info.is_empty() {
            return Ok(Response::html("No Access", 200, &[]));
        }
        let shell = self.shell;
        let position_selection = self.col_pos.is_none();
        let mut key = "common".to_string();
        let mut categories = Array::new();
        for (wizard_key, wizard_item) in self.wizards()?.iter() {
            let wizard_key = key_string(wizard_key);
            let Value::Array(wizard_item) = wizard_item else {
                continue;
            };
            if let Some(header) = wizard_item.get(&Key::from("header")) {
                key = wizard_key.clone();
                let label = to_string(header);
                categories.insert(
                    key.as_str(),
                    Value::Array(
                        [
                            ("identifier", Value::from(key.as_str())),
                            (
                                "label",
                                Value::from(if header.to_bool() {
                                    label
                                } else {
                                    "-".to_string()
                                }),
                            ),
                            ("items", Value::Array(Array::new())),
                        ]
                        .into_iter()
                        .collect(),
                    ),
                );
                continue;
            }
            let default_values = match wizard_item.get(&Key::from("defaultValues")) {
                Some(Value::Array(values)) => values.clone(),
                None | Some(Value::Null) => Array::new(),
                Some(other) => [other.clone()].into_iter().collect(),
            };
            let field = |name: &str| {
                wizard_item
                    .get(&Key::from(name))
                    .filter(|value| !value.is_null())
                    .cloned()
                    .unwrap_or_else(|| Value::from(""))
            };
            let mut item: Array = [
                ("identifier", Value::from(wizard_key.as_str())),
                ("icon", field("iconIdentifier")),
                ("iconOverlay", field("iconOverlay")),
                ("label", field("title")),
                ("description", field("description")),
                ("defaultValues", Value::Array(default_values.clone())),
            ]
            .into_iter()
            .collect();
            let save_and_close = wizard_item
                .get(&Key::from("saveAndClose"))
                .is_some_and(Value::to_bool);
            if let Some(url) = wizard_item.get(&Key::from("url")) {
                item.insert("url", url.clone());
                if position_selection {
                    item.insert("requestType", "ajax");
                    item.insert("saveAndClose", save_and_close);
                }
            } else if position_selection {
                let parameters: Array = [
                    ("action", Value::from("positionMap")),
                    ("id", Value::Int(self.id)),
                    ("sys_language_uid", Value::Int(self.sys_language)),
                    ("returnUrl", Value::from(self.return_url.as_str())),
                ]
                .into_iter()
                .collect();
                item.insert("url", shell.uri("new_content_element_wizard", &parameters)?);
                item.insert("requestType", "ajax");
                item.insert("saveAndClose", save_and_close);
            } else {
                let mut values = default_values.clone();
                let col_pos = self.col_pos.map(Value::Int).unwrap_or(Value::Null);
                if save_and_close {
                    values.insert("colPos", col_pos);
                    values.insert("pid", Value::Int(self.uid_pid));
                    values.insert("sys_language_uid", Value::Int(self.sys_language));
                    let mut records = Array::new();
                    records.insert(unique_id("NEW").as_str(), Value::Array(values));
                    let data: Array = [("tt_content", Value::Array(records))]
                        .into_iter()
                        .collect();
                    let parameters: Array = [
                        ("data", Value::Array(data)),
                        ("redirect", Value::from(self.return_url.as_str())),
                    ]
                    .into_iter()
                    .collect();
                    item.insert("url", shell.uri("tce_db", &parameters)?);
                } else {
                    values.insert("colPos", col_pos);
                    values.insert("sys_language_uid", Value::Int(self.sys_language));
                    let mut new = Array::new();
                    new.insert(Key::Int(self.uid_pid), Value::from("new"));
                    let edit: Array = [("tt_content", Value::Array(new))].into_iter().collect();
                    let defaults: Array =
                        [("tt_content", Value::Array(values))].into_iter().collect();
                    let parameters: Array = [
                        ("edit", Value::Array(edit)),
                        ("module", Value::from("_CURRENT_MODULE_")),
                        ("returnUrl", Value::from(self.return_url.as_str())),
                        ("defVals", Value::Array(defaults)),
                    ]
                    .into_iter()
                    .collect();
                    item.insert("url", shell.uri("record_edit", &parameters)?);
                }
            }
            let mut category = array_at(&categories, &key);
            let mut items = array_at(&category, "items");
            items.push(Value::Array(item));
            category.insert("items", Value::Array(items));
            categories.insert(key.as_str(), Value::Array(category));
        }
        let categories: Array = categories
            .iter()
            .filter(|(_, category)| match category {
                Value::Array(category) => !array_at(category, "items").is_empty(),
                _ => true,
            })
            .map(|(key, category)| (key.clone(), category.clone()))
            .collect();
        let view = shell.view()?;
        let variables: Array = [
            ("positionSelection", Value::Bool(position_selection)),
            (
                "categoriesJson",
                Value::from(crate::shell::json_for_html_attribute(&Value::Array(
                    categories,
                ))),
            ),
        ]
        .into_iter()
        .collect();
        view.assign_multiple(&variables).map_err(fluid_error)?;
        let html = value_string(
            &view
                .render(Some("NewContentElement/Wizard"))
                .map_err(fluid_error)?,
        );
        Ok(Response::html(&html, 200, &[]))
    }

    /// `positionMapAction()`: the columns of the page with the positions to create the content
    /// element at.
    fn position_map_action(&self, request: &BackendRequest) -> Result<Response, Error> {
        let shell = self.shell;
        let body = request.body.clone().unwrap_or_default();
        let default_values = match body.get(&Key::from("defVals")) {
            Some(Value::Array(values)) => values.clone(),
            None | Some(Value::Null) => Array::new(),
            Some(other) => [other.clone()].into_iter().collect(),
        };
        let map = crate::move_wizard::PositionMap {
            shell,
            kind: crate::move_wizard::PositionMapKind::Creating {
                default_values,
                save_and_close: body
                    .get(&Key::from("saveAndClose"))
                    .is_some_and(Value::to_bool),
                return_url: self.return_url.clone(),
            },
            language: self.sys_language,
        };
        let view = shell.view()?;
        let variables: Array = [("posMap", map.content_element_columns(self.id)?)]
            .into_iter()
            .collect();
        view.assign_multiple(&variables).map_err(fluid_error)?;
        let html = value_string(
            &view
                .render(Some("NewContentElement/PositionMap"))
                .map_err(fluid_error)?,
        );
        Ok(Response::html(&html, 200, &[]))
    }

    /// `getWizards()`: the wizard items, headers (`['header' => ...]`) followed by the items of
    /// their group.
    fn wizards(&self) -> Result<Array, Error> {
        let shell = self.shell;
        let mut wizards = self.available_wizards();
        let utility = shell.utility();
        let page_ts_config = typo3_backend_utility::tsconfig::pages_ts_config(&utility, self.id)?;
        drop(utility);
        let ts_config =
            crate::php::path(&page_ts_config, &["mod.", "wizards.", "newContentElement."])
                .and_then(|value| match value {
                    Value::Array(value) => Some(value.clone()),
                    _ => None,
                })
                .unwrap_or_default();
        let from_ts_config = array_at(&ts_config, "wizardItems.");
        if from_ts_config.get(&Key::from("common.")).is_some() {
            return Err(Error::unsupported(
                "the \"common\" group of mod.wizards.newContentElement",
            ));
        }
        let from_ts_config = migrate_positional_common_group(from_ts_config);
        wizards = merge_with_page_ts_config(wizards, &from_ts_config);
        wizards = remove_by_page_ts(wizards, &ts_config);
        wizards = self.remove_by_column_restriction(wizards)?;
        if wizards.is_empty() {
            return Ok(Array::new());
        }
        let wizards: Array = wizards
            .iter()
            .map(|(key, group)| {
                let group = match group {
                    Value::Array(group) => Value::Array(prepare_dependency_ordering(
                        &prepare_dependency_ordering(group, "before"),
                        "after",
                    )),
                    other => other.clone(),
                };
                (key.clone(), group)
            })
            .collect();
        let ordered = self.order_wizards(wizards)?;
        let mut items = Array::new();
        for (group_key, group) in ordered.iter() {
            let group_key = key_string(group_key).trim_end_matches('.').to_string();
            let Value::Array(group) = group else {
                continue;
            };
            let mut group_items = Array::new();
            if let Some(Value::Array(elements)) = group.get(&Key::from("elements.")) {
                for (item_key, configuration) in order_elements(elements)?.iter() {
                    let item_key = key_string(item_key).trim_end_matches('.').to_string();
                    let configuration = match configuration {
                        Value::Array(configuration) => configuration.clone(),
                        _ => continue,
                    };
                    if !configuration.is_empty() {
                        group_items.insert(
                            format!("{group_key}_{item_key}").as_str(),
                            Value::Array(self.prepare_wizard_item(configuration)?),
                        );
                    }
                }
            }
            if !group_items.is_empty() {
                let header = shell.sl(&string_at(group, "header"))?;
                items.insert(
                    group_key.as_str(),
                    Value::Array([("header", Value::from(header))].into_iter().collect()),
                );
                for (key, item) in group_items.iter() {
                    items.insert(key.clone(), item.clone());
                }
            }
        }
        self.remove_invalid_wizard_items(items)
    }

    /// `loadAvailableWizards()`: the groups and items of the `CType` field of `tt_content`.
    fn available_wizards(&self) -> Array {
        let configuration = self.ctype_configuration();
        let mut grouped = Array::new();
        for (group, header) in array_at(&configuration, "itemGroups").iter() {
            let key = format!("{}.", key_string(group));
            let mut entry = array_at(&grouped, &key);
            entry.insert("header", header.clone());
            grouped.insert(key.as_str(), Value::Array(entry));
        }
        let types = self
            .shell
            .scope
            .instance
            .tca
            .table("tt_content")
            .and_then(|table| table.get("types"))
            .cloned();
        for item in array_at(&configuration, "items").values() {
            let Value::Array(item) = item else {
                continue;
            };
            let value = string_at(item, "value");
            if value == "--div--" {
                continue;
            }
            let group = string_at(item, "group");
            let key = format!("{group}.");
            let mut entry = array_at(&grouped, &key);
            if entry.get(&Key::from("elements.")).is_none() {
                entry.insert("elements.", Array::new());
            }
            if entry.get(&Key::from("header")).is_none() {
                entry.insert("header", group.as_str());
            }
            let description = match item.get(&Key::from("description")) {
                Some(Value::Array(description)) => description
                    .get(&Key::from("description"))
                    .cloned()
                    .unwrap_or(Value::Array(description.clone())),
                Some(Value::Null) | None => Value::from(""),
                Some(other) => other.clone(),
            };
            let nullable = |name: &str| {
                item.get(&Key::from(name))
                    .filter(|value| !value.is_null())
                    .cloned()
                    .unwrap_or(Value::Null)
            };
            let mut wizard_entry: Array = [
                ("iconIdentifier", nullable("icon")),
                ("iconOverlay", nullable("iconOverlay")),
                ("title", nullable("label")),
                ("description", description),
                (
                    "defaultValues",
                    Value::Array(
                        [("CType", Value::from(value.as_str()))]
                            .into_iter()
                            .collect(),
                    ),
                ),
            ]
            .into_iter()
            .collect();
            if let Some(options) = types
                .as_ref()
                .and_then(|types| types.get(&value))
                .and_then(|record_type| record_type.get("creationOptions"))
            {
                let options = typo3_backend_utility::php::json_to_php(options);
                if let Value::Array(options) = options {
                    wizard_entry =
                        typo3_php::standard::array_replace_recursive(&wizard_entry, &options);
                }
            }
            let mut elements = array_at(&entry, "elements.");
            elements.insert(format!("{value}.").as_str(), Value::Array(wizard_entry));
            entry.insert("elements.", Value::Array(elements));
            grouped.insert(key.as_str(), Value::Array(entry));
        }
        grouped
    }

    /// The configuration of the `CType` field of `tt_content`.
    fn ctype_configuration(&self) -> Array {
        let utility = self.shell.utility();
        let Some(schema) = utility.schema("tt_content") else {
            return Array::new();
        };
        let type_field = schema.type_field().unwrap_or_default();
        schema
            .field(&type_field)
            .map(|field| field.configuration.clone())
            .unwrap_or_default()
    }

    /// `removeWizardsByBackendLayoutColPosRestriction()`.
    fn remove_by_column_restriction(&self, mut groups: Array) -> Result<Array, Error> {
        let col_pos = self.col_pos.unwrap_or(0);
        let page = self
            .page_info
            .get(&Key::from("uid"))
            .map(to_int)
            .unwrap_or(0);
        let layout = backend_layout_for_page(self.shell, &BackendLayoutCache::default(), page)?;
        let column = col_pos_configuration(&layout, col_pos);
        for (name, keep) in [
            ("allowedContentTypes", true),
            ("disallowedContentTypes", false),
        ] {
            let Some(list) = column.get(&Key::from(name)).filter(|value| value.to_bool()) else {
                continue;
            };
            let types = trim_explode(&to_string(list));
            for (group_key, group) in groups.clone().iter() {
                let Value::Array(group) = group else {
                    continue;
                };
                let mut group = group.clone();
                let mut elements = array_at(&group, "elements.");
                for (wizard_key, wizard) in elements.clone().iter() {
                    let Value::Array(wizard) = wizard else {
                        continue;
                    };
                    let ctype = crate::php::path(wizard, &["defaultValues", "CType"])
                        .or_else(|| crate::php::path(wizard, &["tt_content_defValues.", "CType"]))
                        .map(to_string)
                        .unwrap_or_default();
                    if ctype.is_empty() || ctype == "0" {
                        continue;
                    }
                    let listed = types.iter().any(|item| *item == ctype.trim());
                    if listed != keep {
                        elements.remove(wizard_key);
                    }
                }
                if group.get(&Key::from("elements.")).is_some() {
                    group.insert("elements.", Value::Array(elements));
                }
                groups.insert(group_key.clone(), Value::Array(group));
            }
        }
        Ok(groups)
    }

    /// `orderWizards()`: by the order of the TCA item groups unless page TSconfig positions a
    /// group.
    fn order_wizards(&self, mut wizards: Array) -> Result<Array, Error> {
        let positional = wizards.values().any(|group| match group {
            Value::Array(group) => {
                group.get(&Key::from("before")).is_some()
                    || group.get(&Key::from("after")).is_some()
            }
            _ => false,
        });
        if positional {
            return Err(Error::unsupported(
                "positions of new content element wizard groups in page TSconfig",
            ));
        }
        let mut last: Option<String> = None;
        for (group, _) in array_at(&self.ctype_configuration(), "itemGroups").iter() {
            let group = key_string(group);
            let key = format!("{group}.");
            let Some(Value::Array(mut entry)) = wizards.get(&Key::from(key.as_str())).cloned()
            else {
                continue;
            };
            if let Some(last) = &last {
                entry.insert(
                    "after",
                    Value::Array([Value::from(format!("{last}."))].into_iter().collect()),
                );
                wizards.insert(key.as_str(), Value::Array(entry));
            }
            last = Some(group);
        }
        order_by_dependencies(&wizards)
    }

    /// `prepareWizardItem()`.
    fn prepare_wizard_item(&self, item: Array) -> Result<Array, Error> {
        let shell = self.shell;
        let mut defaults = Array::new();
        for key in [
            "tt_content_defValues",
            "tt_content_defValues.",
            "defaultValues",
        ] {
            match item.get(&Key::from(key)) {
                Some(Value::Array(values)) => {
                    defaults = typo3_php::standard::array_replace_recursive(&defaults, values);
                }
                None | Some(Value::Null) => {}
                Some(_) => {
                    return Err(Error::engine(
                        "array_replace_recursive(): Argument must be of type array",
                    ));
                }
            }
        }
        let replacements: Array = [
            (
                "title",
                Value::from(shell.sl(&string_at(&item, "title"))?.trim()),
            ),
            (
                "description",
                Value::from(shell.sl(&string_at(&item, "description"))?.trim()),
            ),
            (
                "iconIdentifier",
                item.get(&Key::from("iconIdentifier"))
                    .cloned()
                    .unwrap_or(Value::Null),
            ),
            (
                "saveAndClose",
                Value::Bool(
                    item.get(&Key::from("saveAndClose"))
                        .is_some_and(Value::to_bool),
                ),
            ),
            ("defaultValues", Value::Array(defaults)),
        ]
        .into_iter()
        .collect();
        let mut item = typo3_php::standard::array_replace_recursive(&item, &replacements);
        item.remove(&Key::from("tt_content_defValues"));
        item.remove(&Key::from("tt_content_defValues."));
        Ok(item)
    }

    /// `removeInvalidWizardItems()`: items whose default values the user may not set, or whose
    /// `CType` `TCEFORM` removes.
    fn remove_invalid_wizard_items(&self, mut items: Array) -> Result<Array, Error> {
        let shell = self.shell;
        let utility = shell.utility();
        let Some(schema) = utility.schema("tt_content") else {
            return Ok(items);
        };
        let tceform = self.tceform_ts_config()?;
        let mut remove_items: std::collections::HashMap<String, Vec<String>> =
            std::collections::HashMap::new();
        let mut keep_items: std::collections::HashMap<String, Vec<String>> =
            std::collections::HashMap::new();
        for (key, configuration) in items.clone().iter() {
            let Value::Array(configuration) = configuration else {
                continue;
            };
            let Some(Value::Array(defaults)) = configuration.get(&Key::from("defaultValues"))
            else {
                continue;
            };
            if defaults.is_empty() {
                items.remove(key);
            }
            for (field_name, value) in defaults.iter() {
                let field_name = key_string(field_name);
                let Some(field) = schema.field(&field_name) else {
                    continue;
                };
                let value = to_string(value);
                let config = field.configuration.clone();
                let not_allowed = string_at(&config, "type") == "select"
                    && config
                        .get(&Key::from("authMode"))
                        .is_some_and(Value::to_bool)
                    && !typo3_backend_utility::access::check_auth_mode(
                        &utility,
                        "tt_content",
                        &field_name,
                        &value,
                    );
                let field_ts = array_at(&tceform, &field_name);
                if !remove_items.contains_key(&field_name)
                    && field_ts
                        .get(&Key::from("removeItems"))
                        .is_some_and(Value::to_bool)
                {
                    remove_items.insert(
                        field_name.clone(),
                        trim_explode(&string_at(&field_ts, "removeItems")),
                    );
                }
                if !keep_items.contains_key(&field_name)
                    && field_ts
                        .get(&Key::from("keepItems"))
                        .is_some_and(Value::to_bool)
                {
                    keep_items.insert(
                        field_name.clone(),
                        trim_explode(&string_at(&field_ts, "keepItems")),
                    );
                }
                let not_in_keep_items = keep_items
                    .get(&field_name)
                    .is_some_and(|keep| !keep.is_empty() && !keep.contains(&value));
                let removed = remove_items
                    .get(&field_name)
                    .is_some_and(|remove| remove.contains(&value));
                if not_allowed || (field_name == "CType" && (removed || not_in_keep_items)) {
                    items.remove(key);
                    break;
                }
                if let Some(Value::Array(mut item)) = items.get(key).cloned() {
                    let mut values = array_at(&item, "defaultValues");
                    values.insert(field_name.as_str(), shell.sl(&value)?);
                    item.insert("defaultValues", Value::Array(values));
                    items.insert(key.clone(), Value::Array(item));
                }
            }
        }
        Ok(items)
    }

    /// `FormEngineUtility::getTCEFORM_TSconfig('tt_content', ['pid' => $id])`.
    fn tceform_ts_config(&self) -> Result<Array, Error> {
        if self.id < 0 {
            return Ok(Array::new());
        }
        let utility = self.shell.utility();
        let ts_config = typo3_backend_utility::tsconfig::pages_ts_config(&utility, self.id)?;
        let tables = crate::php::path(&ts_config, &["TCEFORM.", "tt_content."])
            .and_then(|value| match value {
                Value::Array(value) => Some(value.clone()),
                _ => None,
            })
            .unwrap_or_default();
        let mut result = Array::new();
        for (key, value) in tables.iter() {
            let Value::Array(value) = value else {
                continue;
            };
            let key = key_string(key);
            let field = key.get(..key.len().saturating_sub(1)).unwrap_or_default();
            // the row has no record type, so "types." does not apply
            let mut value = value.clone();
            value.remove(&Key::from("types."));
            result.insert(field, Value::Array(value));
        }
        Ok(result)
    }
}

/// `StringUtility::getUniqueId($prefix)`: the prefix, 13 hex digits and 9 digits.
pub(crate) fn unique_id(prefix: &str) -> String {
    let elapsed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let random = crate::php::random_bytes(4);
    // `%.8F` of a number below 10 without its decimal point
    let random = u32::from_le_bytes([random[0], random[1], random[2], random[3]]) % 1_000_000_000;
    format!(
        "{prefix}{:08x}{:05x}{random:09}",
        elapsed.as_secs(),
        elapsed.subsec_micros()
    )
}

/// `migratePositionalCommonGroupToDefault()`.
fn migrate_positional_common_group(wizards: Array) -> Array {
    wizards
        .iter()
        .map(|(key, group)| {
            let group = match group {
                Value::Array(group) => {
                    let mut group = group.clone();
                    for position in ["before", "after"] {
                        if string_at(&group, position) == "common" {
                            group.insert(position, "default");
                        }
                    }
                    Value::Array(group)
                }
                other => other.clone(),
            };
            (key.clone(), group)
        })
        .collect()
}

/// `mergeContentElementWizardsWithPageTSConfigWizards()`: page TSconfig wins, TCA items with the
/// default values of a page TSconfig item are dropped.
fn merge_with_page_ts_config(mut wizards: Array, from_ts_config: &Array) -> Array {
    let mut unique: Vec<Array> = Vec::new();
    for wizard in from_ts_config.values() {
        let Value::Array(wizard) = wizard else {
            continue;
        };
        for element in array_at(wizard, "elements.").values() {
            let Value::Array(element) = element else {
                continue;
            };
            let defaults = array_at(element, "tt_content_defValues.");
            if !defaults.is_empty() {
                unique.push(ksort(&defaults));
            }
        }
    }
    if !unique.is_empty() {
        for (group_key, group) in wizards.clone().iter() {
            let Value::Array(group) = group else {
                continue;
            };
            let mut group = group.clone();
            let mut elements = array_at(&group, "elements.");
            for (element_key, element) in elements.clone().iter() {
                let Value::Array(element) = element else {
                    continue;
                };
                let defaults = ksort(&array_at(element, "defaultValues"));
                if unique
                    .iter()
                    .any(|values| strictly_equal(values, &defaults))
                {
                    elements.remove(element_key);
                }
            }
            group.insert("elements.", Value::Array(elements));
            wizards.insert(group_key.clone(), Value::Array(group));
        }
    }
    typo3_php::standard::array_replace_recursive(&wizards, from_ts_config)
}

/// `ksort()`.
fn ksort(array: &Array) -> Array {
    typo3_php::sort::ksort(array)
}

/// `$a === $b` of two arrays of scalar default values.
fn strictly_equal(a: &Array, b: &Array) -> bool {
    a.len() == b.len()
        && a.iter().zip(b.iter()).all(|((ka, va), (kb, vb))| {
            ka == kb
                && match (va, vb) {
                    (Value::String(x), Value::String(y)) => x == y,
                    (Value::Int(x), Value::Int(y)) => x == y,
                    _ => false,
                }
        })
}

/// `removeWizardsByPageTs()`.
fn remove_by_page_ts(wizards: Array, ts_config: &Array) -> Array {
    let wizard_items = array_at(ts_config, "wizardItems.");
    let remove = match wizard_items.get(&Key::from("removeItems")) {
        Some(Value::Array(items)) => items.values().map(to_string).collect(),
        Some(value) => trim_explode(&to_string(value)),
        None => Vec::new(),
    };
    let mut result = Array::new();
    for (key, wizard) in wizards.iter() {
        let Value::Array(wizard) = wizard else {
            continue;
        };
        let name = key_string(key);
        if remove
            .iter()
            .any(|item| *item == name.trim_end_matches('.'))
        {
            continue;
        }
        let group_ts = array_at(&wizard_items, &name);
        let remove_elements = match group_ts.get(&Key::from("removeItems")) {
            Some(Value::Array(items)) => items.values().map(to_string).collect(),
            Some(value) => trim_explode(&to_string(value)),
            None => Vec::new(),
        };
        let mut wizard = wizard.clone();
        if let Some(Value::Array(elements)) = wizard.get(&Key::from("elements.")).cloned() {
            let elements: Array = elements
                .iter()
                .filter(|(identifier, _)| {
                    let identifier = key_string(identifier);
                    !remove_elements
                        .iter()
                        .any(|item| *item == identifier.trim_end_matches('.'))
                })
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect();
            wizard.insert("elements.", Value::Array(elements));
        }
        result.insert(key.clone(), Value::Array(wizard));
    }
    result
}

/// `prepareDependencyOrdering()`: "before" and "after" as lists of keys with a trailing dot.
fn prepare_dependency_ordering(group: &Array, key: &str) -> Array {
    let mut group = group.clone();
    let list = match group.get(&Key::from(key)) {
        Some(Value::String(list)) => Some(trim_explode(&String::from_utf8_lossy(list))),
        Some(Value::Array(list)) => Some(list.values().map(to_string).collect()),
        _ => None,
    };
    if let Some(list) = list {
        group.insert(
            key,
            Value::Array(
                list.iter()
                    .map(|item| Value::from(format!("{}.", item.trim_end_matches('.'))))
                    .collect(),
            ),
        );
    }
    group
}

/// `orderElements()`: elements keep their order unless page TSconfig positions one.
fn order_elements(elements: &Array) -> Result<Array, Error> {
    let positional = elements.values().any(|element| match element {
        Value::Array(element) => {
            element
                .get(&Key::from("before"))
                .is_some_and(Value::to_bool)
                || element.get(&Key::from("after")).is_some_and(Value::to_bool)
        }
        _ => false,
    });
    if !positional {
        return Ok(elements.clone());
    }
    Err(Error::unsupported(
        "positions of new content element wizard items in page TSconfig",
    ))
}

/// `DependencyOrderingService::orderByDependencies()`.
fn order_by_dependencies(items: &Array) -> Result<Array, Error> {
    let order = typo3_page_renderer::ordering::order_by_dependencies(items)
        .map_err(crate::page::page_renderer_error)?;
    Ok(order
        .into_iter()
        .filter_map(|key| items.get(&key).map(|value| (key.clone(), value.clone())))
        .collect())
}
