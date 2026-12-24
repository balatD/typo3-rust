//! Inline records (IRRE): `InlineControlContainer` with its level buttons and selectors of
//! possible records, and `InlineRecordContainer`, the panel of one child record with its controls,
//! its fields when expanded and the combined record of `useCombination`.

use typo3_authentication::Permission;
use typo3_fluid_typo3::icon::IconSize;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use super::{
    Attributes, NodeResult, field_change_func, force_integer_in_range, implode_attributes, json,
    module, validation_data,
};
use crate::Error;
use crate::form_engine::data::trim_explode;
use crate::form_engine::inline::{
    dom_object_id_prefix, flex_form_parts, form_prefix, structure_level,
};
use crate::form_engine::{FormData, FormEngine, array_of, filled, key_string, string_of};
use crate::php::{htmlspecialchars, to_int, to_string};

const CORE: &str = "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:";
const LIST: &str = "LLL:EXT:core/Resources/Private/Language/locallang_mod_web_list.xlf:";
const MISC: &str = "LLL:EXT:core/Resources/Private/Language/locallang_misc.xlf:";
const DEFAULT_LANGUAGE_CHILD: &str = "isInlineDefaultLanguageRecordInLocalizedParentContext";

fn loosely_equal(a: &Value, b: &Value) -> bool {
    typo3_php::compare::equals(a, b, &mut typo3_php::Warnings(&mut Vec::new()))
}

fn value_of(array: &Array, key: &str) -> Value {
    array.get(&Key::from(key)).cloned().unwrap_or(Value::Null)
}

/// `$value[0] ?? $value`.
fn first_or_self(value: Value) -> Value {
    match &value {
        Value::Array(values) => values.get(&Key::Int(0)).cloned().unwrap_or(value),
        _ => value,
    }
}

/// `isset($config['appearance'][$key]) ? ... : $default` as boolean.
fn appearance(config: &Array, key: &str, default: bool) -> bool {
    match config.at(&["appearance", key]).filter(|v| !v.is_null()) {
        Some(value) => value.to_bool(),
        None => default,
    }
}

impl FormEngine<'_, '_, '_> {
    /// `InlineControlContainer`.
    pub(super) fn inline_control_container(&self, data: &FormData) -> Result<NodeResult, Error> {
        let table = data.table();
        let row = data.array(&["databaseRow"]);
        let field = data.string(&["fieldName"]);
        let mut config = data.array(&["parameterArray", "fieldConf", "config"]);
        let foreign_table = string_of(&config, "foreign_table");
        let read_only = filled(&config, "readOnly");
        let schema = self.utility.schema(&table);
        let language = schema
            .as_ref()
            .and_then(|schema| schema.language_field())
            .map(|field| to_int(&first_or_self(value_of(&row, &field))))
            .unwrap_or(0);

        let mut new_item = Array::new();
        new_item.insert("table", table.as_str());
        new_item.insert("uid", value_of(&row, "uid"));
        new_item.insert("field", field.as_str());
        new_item.insert("config", config.clone());
        let flex_form = flex_form_parts(&data.string(&["parameterArray", "itemFormElName"]));
        if let Some(path) = flex_form {
            new_item.insert("flexform", path);
            if let Some(identifier) = data
                .at(&[
                    "processedTca",
                    "columns",
                    &field,
                    "config",
                    "dataStructureIdentifier",
                ])
                .filter(|v| !v.is_null())
            {
                config.insert("dataStructureIdentifier", identifier.clone());
            }
        }
        let mut structure = data.array(&["inlineStructure"]);
        let mut stable = array_of(&structure, "stable");
        stable.push(new_item);
        structure.insert("stable", stable);
        config.insert("originalReturnUrl", value_of(&data.data, "returnUrl"));

        let form_name = form_prefix(&structure);
        let object_id = dom_object_id_prefix(&structure, &data.string(&["inlineFirstPid"]));
        let object_group = format!("{object_id}-{foreign_table}");
        let children: Vec<Array> = data
            .array(&["parameterArray", "fieldConf", "children"])
            .values()
            .filter_map(|child| match child {
                Value::Array(child) => Some(child.clone()),
                _ => None,
            })
            .collect();
        let child_uid = |child: Option<&Array>| {
            child
                .and_then(|child| child.at(&["databaseRow", "uid"]))
                .filter(|uid| !uid.is_null())
                .cloned()
                .unwrap_or(Value::Bool(false))
        };
        // `$a["first"] = $a["last"] = false` assigns "last" first
        config.set_at(&["inline", "last"], child_uid(children.last()));
        config.set_at(&["inline", "first"], child_uid(children.first()));

        let top = structure_level(&structure, 0).unwrap_or_default();
        let mut inline_data = data.array(&["inlineData"]);
        let mut table_config = Array::new();
        table_config.insert("table", foreign_table.as_str());
        inline_data.set_at(&["config", &object_id], table_config);
        let config_json = json(&Value::Array(config.clone()));
        let mut group_config = Array::new();
        group_config.set_at(&["top", "table"], value_of(&top, "table"));
        group_config.set_at(&["top", "uid"], value_of(&top, "uid"));
        group_config.set_at(&["context", "config"], config_json.as_str());
        group_config.set_at(
            &["context", "hmac"],
            self.shell.scope.backend.hash.hmac(
                &config_json,
                "InlineContext",
                typo3_authentication::security::HashAlgo::Sha1,
            ),
        );
        inline_data.set_at(&["config", &object_group], group_config);
        inline_data.set_at(&["nested", &object_id], data.array(&["tabAndInlineStack"]));

        let mut unique_max = 0;
        let mut unique_ids = Array::new();
        if filled(&config, "foreign_unique") {
            (unique_max, unique_ids) =
                self.unique_configuration(&config, &children, &object_group, &mut inline_data);
        }
        let mut result = NodeResult {
            inline_data: inline_data.clone(),
            ..Default::default()
        };

        let default_uid = schema
            .as_ref()
            .and_then(|schema| {
                schema
                    .language_field()
                    .and(schema.translation_origin_pointer_field())
            })
            .map(|field| to_int(&first_or_self(value_of(&row, &field))))
            .unwrap_or(0);
        let localized_parent = language > 0
            && default_uid > 0
            && typo3_backend_utility::php::can_be_interpreted_as_integer(&value_of(&row, "uid"));
        let not_localized = children
            .iter()
            .filter(|child| filled(child, DEFAULT_LANGUAGE_CHILD))
            .count() as i64;
        let localized = children.len() as i64 - not_localized;
        let mut localization_buttons = String::new();
        if localized_parent && not_localized > 0 {
            if appearance(&config, "showAllLocalizationLink", false) {
                localization_buttons =
                    format!(" {}", self.level_interaction_button("localize", &config)?);
            }
            if appearance(&config, "showSynchronizationLink", false) {
                localization_buttons.push_str(&format!(
                    " {}",
                    self.level_interaction_button("synchronize", &config)?
                ));
            }
        }
        let max_items = config.get(&Key::from("maxitems")).map(to_int).unwrap_or(0);
        if read_only || localized >= max_items || (unique_max > 0 && localized >= unique_max) {
            config.set_at(&["inline", "hideNewButton"], true);
        }
        let new_record_button = if appearance(&config, "showNewRecordLink", true) {
            self.level_interaction_button("newRecord", &config)?
        } else {
            String::new()
        };
        let level_buttons = format!(
            "<div class=\"form-group t3js-formengine-validation-marker t3js-inline-controls\">{new_record_button}{localization_buttons}</div>"
        );

        let information =
            self.container_expansion_with_defaults(data, "fieldInformation", Array::new())?;
        let mut html = information.html.clone();
        result.merge(information, false);

        let flag = |value: bool| if value { "true" } else { "false" }.to_string();
        let mut attributes = vec![
            ("id".to_string(), object_id.clone()),
            ("data-type".into(), "record".into()),
            ("data-object-group".into(), object_group.clone()),
            ("data-form-field".into(), form_name.clone()),
            (
                "data-expand-single".into(),
                flag(appearance(&config, "expandSingle", false)),
            ),
            (
                "data-sortable".into(),
                flag(appearance(&config, "useSortable", false)),
            ),
            (
                "data-min".into(),
                config
                    .get(&Key::from("minitems"))
                    .map(to_int)
                    .unwrap_or(0)
                    .to_string(),
            ),
            ("data-max".into(), max_items.to_string()),
        ];
        attributes.extend(on_children_change_attributes(data));
        html.push_str(&format!(
            "<typo3-formengine-container-inline {}>",
            implode_attributes(&attributes)
        ));
        let position = config
            .at(&["appearance", "levelLinksPosition"])
            .map(to_string)
            .unwrap_or_default();
        if position == "both" || position == "top" {
            html.push_str(&level_buttons);
        }
        if !read_only
            && filled(&config, "foreign_selector")
            && !matches!(
                config.at(&["appearance", "showPossibleRecordsSelector"]),
                Some(Value::Bool(false))
            )
        {
            let selector_type = config
                .at(&["selectorOrUniqueConfiguration", "config", "type"])
                .map(to_string)
                .unwrap_or_default();
            html.push_str(&if selector_type == "select" {
                self.possible_records_select(&config, &object_group, &unique_ids)?
            } else {
                self.possible_records_browser(&config, &object_group)?
            });
            html.push_str(&localization_buttons);
        }
        let title = self.sl(data
            .string(&["parameterArray", "fieldConf", "label"])
            .trim())?;
        html.push_str(&format!(
            "<div class=\"panel-group panel-hover\" data-title=\"{}\" id=\"{object_id}_records\">",
            htmlspecialchars(&title)
        ));
        let mut sortable_uids = Vec::new();
        for child in children {
            let mut options = FormData {
                data: child,
                site: data.site.clone(),
            };
            options.set(&["inlineParentUid"], value_of(&row, "uid"));
            options.set(&["inlineFirstPid"], value_of(&data.data, "inlineFirstPid"));
            options.set(&["inlineParentConfig"], config.clone());
            options.set(&["inlineData"], inline_data.clone());
            options.set(&["inlineStructure"], structure.clone());
            options.set(
                &["inlineExpandCollapseStateArray"],
                value_of(&data.data, "inlineExpandCollapseStateArray"),
            );
            options.set(&["renderType"], "inlineRecordContainer");
            let child = self.render(&options)?;
            html.push_str(&child.html);
            result.merge(child, false);
            if !options.filled(&[DEFAULT_LANGUAGE_CHILD]) && options.isset(&["databaseRow", "uid"])
            {
                sortable_uids.push(options.string(&["databaseRow", "uid"]));
            }
        }
        html.push_str("</div>");
        let wizard = self.container_expansion_with_defaults(
            data,
            "fieldWizard",
            super::elements::expansion(&[("localizationStateSelector", &[], false)]),
        )?;
        html.push_str(&wizard.html);
        result.merge(wizard, false);
        if position == "both" || position == "bottom" {
            html.push_str(&level_buttons);
        }
        if matches!(
            config.get(&Key::from("customControls")),
            Some(Value::Array(_))
        ) {
            return Err(Error::unsupported(
                "customControls of inline fields (user functions)",
            ));
        }
        result.module(module(
            "@typo3/backend/form-engine/container/inline-control-container.js",
        ));
        let mut validation = Array::new();
        validation.insert("type", "inline");
        validation.insert("minitems", value_of(&config, "minitems"));
        validation.insert("maxitems", value_of(&config, "maxitems"));
        html.push_str(&format!(
            "<input type=\"hidden\" name=\"{form_name}\" value=\"{}\"  data-formengine-validation-rules=\"{}\" class=\"inlineRecord\" /></typo3-formengine-container-inline>",
            sortable_uids.join(","),
            htmlspecialchars(&validation_data(&validation, 0))
        ));
        result.html = self.wrap_container_with_fieldset_and_legend(data, &html)?;
        Ok(result)
    }

    /// The `unique` configuration of the JavaScript for `foreign_unique`: the number of possible
    /// records (-1 without limit) and the records in use by child uid.
    fn unique_configuration(
        &self,
        config: &Array,
        children: &[Array],
        object_group: &str,
        inline_data: &mut Array,
    ) -> (i64, Array) {
        let unique_field = string_of(config, "foreign_unique");
        let selector = array_of(config, "selectorOrUniqueConfiguration");
        let kind = if selector.at(&["config", "type"]).map(to_string).as_deref() == Some("select") {
            "select"
        } else {
            "groupdb"
        };
        let mut used = Array::new();
        for child in children {
            if filled(child, DEFAULT_LANGUAGE_CHILD) {
                continue;
            }
            let first = child.at(&["databaseRow", &unique_field, "0"]).cloned();
            let value = if kind == "select" {
                first
                    .filter(|v| !v.is_null())
                    .unwrap_or_else(|| Value::Array(Array::new()))
            } else {
                let item = match first {
                    Some(Value::Array(item)) => item,
                    _ => Array::new(),
                };
                let mut value = Array::new();
                value.insert("uid", value_of(&item, "uid"));
                value.insert("table", value_of(&item, "table"));
                Value::Array(value)
            };
            if let Some(uid) = child.at(&["databaseRow", "uid"]).filter(|v| !v.is_null()) {
                used.insert(Key::from(to_string(uid).as_str()), value);
            }
        }
        let possible_records = array_of(config, "selectorOrUniquePossibleRecords");
        let mut possible = Array::new();
        for record in possible_records.values() {
            if let Value::Array(record) = record {
                possible.insert(
                    Key::from(string_of(record, "value").as_str()),
                    value_of(record, "label"),
                );
            }
        }
        let max = if appearance(config, "useCombination", false) || possible_records.is_empty() {
            -1
        } else {
            possible_records.len() as i64
        };
        let mut unique = Array::new();
        unique.insert("max", max);
        unique.insert("used", used.clone());
        unique.insert("type", kind);
        unique.insert("table", string_of(config, "foreign_table"));
        unique.insert("elTable", string_of(&selector, "foreignTable"));
        unique.insert("field", unique_field);
        unique.insert(
            "selector",
            if filled(&selector, "isSelector") {
                Value::from(kind)
            } else {
                Value::Bool(false)
            },
        );
        unique.insert("possible", possible);
        inline_data.set_at(&["unique", object_group], unique);
        (max, used)
    }

    /// `getLevelInteractionButton()`.
    fn level_interaction_button(&self, kind: &str, config: &Array) -> Result<String, Error> {
        let mut attributes = Attributes::default();
        let (title, icon) = match kind {
            "newRecord" => {
                attributes.set("class", "btn btn-default t3js-create-new-button");
                attributes.set("data-type", "newRecord");
                if config
                    .at(&["inline", "hideNewButton"])
                    .is_some_and(Value::to_bool)
                {
                    attributes.set("hidden", "hidden");
                }
                let own_title = config
                    .at(&["appearance", "newRecordLinkTitle"])
                    .filter(|title| !to_string(title).is_empty());
                let title = if appearance(config, "newRecordLinkAddTitle", false) {
                    let table_title = self
                        .utility
                        .schema(&string_of(config, "foreign_table"))
                        .map(|schema| schema.title())
                        .unwrap_or_default();
                    crate::form_engine::sprintf(
                        &self.sl(&format!("{CORE}cm.createnew.link"))?,
                        &[Value::from(self.sl(&table_title)?)],
                    )
                } else if let Some(title) = own_title {
                    self.sl(&to_string(title))?
                } else {
                    self.sl(&format!("{CORE}cm.createnew"))?
                };
                (title, "actions-plus")
            }
            kind => {
                attributes.set("class", "btn btn-default t3js-synchronizelocalize-button");
                attributes.set("data-type", kind);
                if kind == "localize" {
                    (
                        self.sl(&format!("{MISC}localizeAllRecords"))?,
                        "actions-document-localize",
                    )
                } else {
                    (
                        self.sl(&format!("{MISC}synchronizeWithOriginalLanguage"))?,
                        "actions-document-synchronize",
                    )
                }
            }
        };
        let title = htmlspecialchars(&title);
        attributes.set("title", title.as_str());
        Ok(format!(
            "\n            <button type=\"button\" {}>\n                {} {title}\n            </button>\n        ",
            attributes.implode(),
            self.icon_html(icon)?
        ))
    }

    fn create_new_relation_text(&self, config: &Array) -> Result<String, Error> {
        let label = config
            .at(&["appearance", "createNewRelationLinkTitle"])
            .filter(|title| title.to_bool())
            .map(to_string)
            .unwrap_or_else(|| format!("{CORE}cm.createNewRelation"));
        Ok(htmlspecialchars(&self.sl(&label)?))
    }

    /// `renderPossibleRecordsSelectorTypeGroupDB()`.
    fn possible_records_browser(
        &self,
        config: &Array,
        object_group: &str,
    ) -> Result<String, Error> {
        let allowed = trim_explode(
            ",",
            &config
                .at(&["selectorOrUniqueConfiguration", "config", "allowed"])
                .map(to_string)
                .unwrap_or_default(),
            true,
        );
        let mut item = String::new();
        if appearance(config, "elementBrowserEnabled", true) {
            let text = self.create_new_relation_text(config)?;
            item = format!(
                "\n                <button type=\"button\" class=\"btn btn-default t3js-element-browser\" data-mode=\"db\"\n                    data-allowed-types=\"{}\"\n                    data-irre-object-id=\"{}\"\n                    title=\"{text}\">\n                    {}\n                    {text}\n                </button>",
                htmlspecialchars(&allowed.join(",")),
                htmlspecialchars(object_group),
                self.icon_html("actions-insert-record")?
            );
        }
        let mut html =
            format!("<div class=\"form-control-wrap t3js-inline-controls\">{item}</div>");
        if !allowed.is_empty() {
            let badges: Vec<String> = allowed
                .iter()
                .map(|table| {
                    format!(
                        "<li><span class=\"badge badge-secondary\">{}</span></li>",
                        table.to_ascii_uppercase()
                    )
                })
                .collect();
            html.push_str(&format!(
                "\n                <div class=\"form-text mt-2\">\n                    {}\n                    <ul class=\"badge-list\">\n                    {}\n                    </ul>\n                </div>",
                htmlspecialchars(&self.sl(&format!("{CORE}cm.allowedRelations"))?),
                badges.join(" ")
            ));
        }
        Ok(format!(
            "<div class=\"form-group t3js-formengine-validation-marker\">{html}</div>"
        ))
    }

    /// `renderPossibleRecordsSelectorTypeSelect()`.
    fn possible_records_select(
        &self,
        config: &Array,
        object_group: &str,
        unique_ids: &Array,
    ) -> Result<String, Error> {
        let possible = array_of(config, "selectorOrUniquePossibleRecords");
        let mut options = String::new();
        for record in possible.values() {
            let Value::Array(record) = record else {
                continue;
            };
            let value = value_of(record, "value");
            if !unique_ids.values().any(|used| loosely_equal(&value, used)) {
                options.push_str(&format!(
                    "<option value=\"{}\">{}</option>",
                    htmlspecialchars(&to_string(&value)),
                    htmlspecialchars(&string_of(record, "label"))
                ));
            }
        }
        let mut size = config.get(&Key::from("size")).map(to_int).unwrap_or(0);
        let auto_size_max = config
            .get(&Key::from("autoSizeMax"))
            .map(to_int)
            .unwrap_or(0);
        if auto_size_max > 0 {
            size = force_integer_in_range(&Value::Int(size), 1, 2_000_000_000, 0);
            size = force_integer_in_range(
                &Value::Int(possible.len() as i64 + 1),
                size,
                auto_size_max,
                0,
            );
        }
        let mut item = format!(
            "\n            <select id=\"{object_group}_selector\" class=\"form-select t3js-create-new-selector\"{}>\n                {options}\n            </select>",
            if size != 0 {
                format!(" size=\"{size}\"")
            } else {
                String::new()
            }
        );
        if size <= 1 {
            let text = self.create_new_relation_text(config)?;
            item.push_str(&format!(
                "\n                <button type=\"button\" class=\"btn btn-default t3js-create-new-button\" data-use-selected-record=\"true\" title=\"{text}\">\n                    {}{text}\n                </button>",
                self.icon_html("actions-plus")?
            ));
        }
        Ok(format!(
            "<div class=\"input-group form-group t3js-formengine-validation-marker t3js-inline-controls\">{item}</div>"
        ))
    }

    /// `InlineRecordContainer`.
    pub(super) fn inline_record_container(&self, data: &FormData) -> Result<NodeResult, Error> {
        let record = data.array(&["databaseRow"]);
        let foreign_table = data.string(&["inlineParentConfig", "foreign_table"]);
        let structure = data.array(&["inlineStructure"]);
        let dom_object_id = dom_object_id_prefix(&structure, &data.string(&["inlineFirstPid"]));
        let mut inline_data = data.array(&["inlineData"]);
        inline_data.set_at(&["map", &form_prefix(&structure)], dom_object_id.as_str());
        let mut result = NodeResult {
            inline_data: inline_data.clone(),
            ..Default::default()
        };
        let uid = match record.get(&Key::from("uid")).filter(|v| !v.is_null()) {
            Some(uid) => to_string(uid),
            None => "0".into(),
        };
        let append = format!("[{foreign_table}][{uid}]");
        let object_group = format!("{dom_object_id}-{foreign_table}");
        let object_id = format!("{object_group}-{uid}");
        let mut classes = Vec::new();
        let mut html = String::new();
        let mut combination_html = String::new();
        let is_new = data.command() == "new";
        let hidden_field = data.string(&["processedTca", "ctrl", "enablecolumns", "disabled"]);
        let expanded = data.filled(&["isInlineChildExpanded"]);
        let placeholder = data.filled(&[DEFAULT_LANGUAGE_CHILD]);
        if !placeholder {
            if is_new || expanded {
                if data.isset(&["combinationChild"]) {
                    let combination =
                        self.combination_child(data, &dom_object_id, &inline_data, &append)?;
                    combination_html = combination.html.clone();
                    result.merge(combination, false);
                }
                let child = self.inline_child(data.clone(), &dom_object_id, &inline_data)?;
                html = child.html.clone();
                result.merge(child, false);
            } else {
                classes.push("t3js-not-loaded");
            }
            let append = htmlspecialchars(&append);
            if is_new {
                html.push_str(&format!(
                    "<input type=\"hidden\" name=\"data{append}[pid]\" value=\"{}\"/>",
                    htmlspecialchars(&string_of(&record, "pid"))
                ));
                let uc_field = format!(
                    "uc[inlineView][{}][{}][{foreign_table}][{uid}]",
                    data.string(&["inlineTopMostParentTableName"]),
                    data.string(&["inlineTopMostParentUid"]),
                );
                html.push_str(&format!(
                    "<input type=\"hidden\" name=\"{}\" value=\"{}\" />",
                    htmlspecialchars(&uc_field),
                    i64::from(expanded)
                ));
            } else {
                html.push_str(&format!(
                    "<input type=\"hidden\" name=\"cmd{append}[delete]\" value=\"1\" disabled=\"disabled\" />"
                ));
                let processed = data
                    .array(&["columnsToProcess"])
                    .values()
                    .any(|column| to_string(column) == hidden_field);
                if !hidden_field.is_empty() && (!expanded || !processed) {
                    let hidden_field_name = htmlspecialchars(&hidden_field);
                    html.push_str(&format!(
                        "<input type=\"checkbox\" class=\"d-none\" data-formengine-input-name=\"data{append}[{hidden_field_name}]\" value=\"1\"{} />",
                        if filled(&record, &hidden_field) {
                            " checked=\"checked\""
                        } else {
                            ""
                        }
                    ));
                    html.push_str(&format!(
                        "<input type=\"input\" class=\"d-none\" name=\"data{append}[{hidden_field_name}]\" value=\"{}\" />",
                        htmlspecialchars(&string_of(&record, &hidden_field))
                    ));
                }
            }
        }
        html.push_str(&combination_html);
        if data.filled(&["inlineParentConfig", "renderFieldsOnly"]) {
            result.html = html;
            return Ok(result);
        }
        if placeholder {
            classes.push("panel-placeholder");
        }
        if !hidden_field.is_empty()
            && record
                .get(&Key::from(hidden_field.as_str()))
                .map(to_int)
                .unwrap_or(0)
                != 0
        {
            classes.push("panel-hidden");
        }
        if is_new {
            classes.push("inlineIsNewRecord");
        }
        let original_unique_value = match data
            .at(&["inlineData", "unique", &object_group, "used", &uid])
            .filter(|v| !v.is_null())
        {
            Some(Value::Array(value)) => {
                let table = match value.get(&Key::from("table")).filter(|v| !v.is_null()) {
                    Some(table) => to_string(table),
                    None => foreign_table.clone(),
                };
                let uid = match value.get(&Key::from("uid")).filter(|v| !v.is_null()) {
                    Some(uid) => to_string(uid),
                    None => value.values().map(to_string).collect::<Vec<_>>().join(","),
                };
                format!("{table}_{uid}")
            }
            Some(value) => format!("{foreign_table}_{}", to_string(value)),
            None => String::new(),
        };
        let attributes = [
            ("id".to_string(), format!("{object_id}_div")),
            (
                "class".into(),
                format!(
                    "form-irre-object panel panel-default {}",
                    classes.join(" ").trim()
                ),
            ),
            ("data-object-uid".into(), uid),
            ("data-object-id".into(), object_id.clone()),
            (
                "data-object-id-hash".into(),
                format!("hash-{}", typo3_datahandler::php::md5(object_id.as_bytes())),
            ),
            ("data-object-parent-group".into(), object_group),
            ("data-field-name".into(), append),
            (
                "data-topmost-parent-table".into(),
                data.string(&["inlineTopMostParentTableName"]),
            ),
            (
                "data-topmost-parent-uid".into(),
                data.string(&["inlineTopMostParentUid"]),
            ),
            (
                "data-table-unique-original-value".into(),
                original_unique_value,
            ),
            (
                "data-placeholder-record".into(),
                if placeholder { "1" } else { "0" }.into(),
            ),
        ];
        let aria_controls = htmlspecialchars(&format!("{object_id}_fields"));
        result.html = format!(
            "\n                <div {}>\n                    <div class=\"panel-heading\">\n                        <div class=\"panel-heading-row\">\n                            {}\n                        </div>\n                    </div>\n                    <div class=\"panel-collapse collapse{}\" id=\"{aria_controls}\">{html}</div>\n                </div>",
            implode_attributes(&attributes),
            self.foreign_record_header(data, &object_id, expanded, &aria_controls)?,
            if expanded { " show" } else { "" },
        );
        Ok(result)
    }

    /// `renderChild()`: the fields of a child record.
    fn inline_child(
        &self,
        mut data: FormData,
        dom_object_id: &str,
        inline_data: &Array,
    ) -> Result<NodeResult, Error> {
        let mut stack = data.array(&["tabAndInlineStack"]);
        stack.push(crate::form_engine::list([
            "inline".to_string(),
            format!(
                "{dom_object_id}-{}-{}",
                data.table(),
                data.string(&["databaseRow", "uid"])
            ),
        ]));
        data.set(&["tabAndInlineStack"], stack);
        data.set(&["inlineData"], inline_data.clone());
        data.set(&["renderType"], "fullRecordContainer");
        self.render(&data)
    }

    /// `renderCombinationChild()`: the record an intermediate record combines, embedded over two
    /// levels.
    fn combination_child(
        &self,
        data: &FormData,
        dom_object_id: &str,
        inline_data: &Array,
        append: &str,
    ) -> Result<NodeResult, Error> {
        let mut child = FormData {
            data: data.array(&["combinationChild"]),
            site: data.site.clone(),
        };
        let parent_config = data.array(&["inlineParentConfig"]);
        if filled(&parent_config, "readOnly") {
            for (column, _) in child.array(&["processedTca", "columns"]).iter() {
                child.set(
                    &[
                        "processedTca",
                        "columns",
                        &key_string(column),
                        "config",
                        "readOnly",
                    ],
                    true,
                );
            }
        }
        let mut result = NodeResult::default();
        if !appearance(&parent_config, "suppressCombinationWarning", false) {
            let label = parent_config
                .at(&["appearance", "overwriteCombinationWarningMessage"])
                .filter(|label| label.to_bool())
                .map(to_string)
                .unwrap_or_else(|| format!("{CORE}warning.inline_use_combination"));
            result.html = [
                "<div class=\"alert alert-warning\">".to_string(),
                "    <div class=\"alert-inner\">".into(),
                "        <div class=\"alert-icon\">".into(),
                "            <span class=\"icon-emphasized\">".into(),
                format!("                {}", self.icon_html("actions-exclamation")?),
                "            </span>".into(),
                "        </div>".into(),
                "        <div class=\"alert-content\">".into(),
                format!(
                    "            <div class=\"alert-message\">{}</div>",
                    htmlspecialchars(&self.sl(&label)?)
                ),
                "        </div>".into(),
                "    </div>".into(),
                "</div>".into(),
            ]
            .join("\n");
        }
        let table = child.table();
        let uid = child.string(&["databaseRow", "uid"]);
        let pid = child.string(&["databaseRow", "pid"]);
        let is_new = child.command() == "new";
        let rendered = self.inline_child(child, dom_object_id, inline_data)?;
        result.merge(rendered, true);
        if is_new {
            result.html.push_str(&format!(
                "<input type=\"hidden\" name=\"{}\" value=\"{}\" />",
                htmlspecialchars(&format!("data[{table}][{uid}][pid]")),
                htmlspecialchars(&pid)
            ));
        }
        let selector = string_of(&parent_config, "foreign_selector");
        if is_new || string_of(&parent_config, "foreign_unique") == selector {
            result.html.push_str(&format!(
                "<input type=\"hidden\" name=\"{}\" value=\"{}\" />",
                htmlspecialchars(&format!("data{append}[{selector}]")),
                htmlspecialchars(&uid)
            ));
        }
        Ok(result)
    }

    /// `renderForeignRecordHeader()`.
    fn foreign_record_header(
        &self,
        data: &FormData,
        object_id: &str,
        expanded: bool,
        aria_controls: &str,
    ) -> Result<String, Error> {
        let record = data.array(&["databaseRow"]);
        let foreign_table = data.string(&["inlineParentConfig", "foreign_table"]);
        let mut title = data.string(&["recordTitle"]);
        if title.is_empty() || title == "0" {
            title = typo3_backend_utility::record::no_record_title(&self.utility, true)?;
        } else {
            title = htmlspecialchars(&title);
        }
        if self.utility.shall_display_debug_information() {
            title.push_str(&format!(
                " <span class=\"panel-meta\"><code>[{}]</code></span>",
                htmlspecialchars(&foreign_table)
            ));
        }
        let object_id = htmlspecialchars(object_id);
        let icon = self.record_icon(&foreign_table, &record)?;
        let alt_text = if self.shell.scope.instance.tca.has(&foreign_table) {
            typo3_backend_utility::record::get_record_icon_alt_text(
                &self.utility,
                &record,
                &foreign_table,
                false,
            )?
        } else {
            // the tables of site configurations are not part of the global TCA
            format!("id={}", string_of(&record, "uid"))
        };
        icon.set_title(Some(&alt_text));
        Ok(format!(
            "\n            <button class=\"panel-button{}\" type=\"button\"\n                    data-bs-toggle=\"collapse\" data-bs-target=\"[id=&quot;{aria_controls}&quot;]\"\n                    aria-expanded=\"{}\" aria-controls=\"{aria_controls}\">\n                <span class=\"caret\"></span>\n                <div class=\"panel-icon\" id=\"{object_id}_iconcontainer\">\n                    {}\n                </div>\n                <div class=\"panel-title\"><span id=\"{object_id}_label\">{title}</span></div>\n            </button>\n            <div class=\"panel-actions t3js-formengine-irre-control\">\n                {}\n            </div>",
            if expanded { "" } else { " collapsed" },
            if expanded { "true" } else { "false" },
            icon.render(None).map_err(crate::view::fluid_error)?,
            self.foreign_record_header_control(data)?,
        ))
    }

    /// `calcPerms()` of a page; none for editors when there is no page to read, like the root level.
    pub(super) fn page_permissions(&self, page: Option<Array>) -> Result<i64, Error> {
        match page {
            Some(page) => {
                let auth = self.shell.scope.auth();
                Ok(self.user(|user| user.calc_perms(&auth, &page))?)
            }
            None if self.is_admin() => Ok(Permission::ALL),
            None => Ok(Permission::NOTHING),
        }
    }

    /// `renderForeignRecordHeaderControl()`.
    fn foreign_record_header_control(&self, data: &FormData) -> Result<String, Error> {
        let record = data.array(&["databaseRow"]);
        let uid = record
            .get(&Key::from("uid"))
            .cloned()
            .unwrap_or(Value::Int(0));
        let uid_html = htmlspecialchars(&to_string(&uid));
        let config = data.array(&["inlineParentConfig"]);
        let table = string_of(&config, "foreign_table");
        let schema = self.utility.schema(&table).ok_or_else(|| {
            Error::exception(
                "TYPO3\\CMS\\Core\\Schema\\Exception\\UndefinedSchemaException",
                1661540376,
                format!("No TCA schema exists for the name \"{table}\"."),
            )
        })?;
        let is_new = to_string(&uid).starts_with("NEW");
        let is_pages = table == "pages";
        let placeholder = data.filled(&[DEFAULT_LANGUAGE_CHILD]);
        let symmetric_side = data.filled(&["isOnSymmetricSide"]);
        let manual_sorting = schema.sort_by_field().is_some()
            || filled(&config, "MM")
            || filled(
                &config,
                if symmetric_side {
                    "symmetric_sortby"
                } else {
                    "foreign_sortby"
                },
            );
        let page = typo3_backend_utility::record::read_page_access(
            &self.utility,
            data.int(&["parentPageRow", "uid"]),
            &self.utility.page_perms_clause(Permission::PAGE_SHOW),
        )?;
        let permissions = self.page_permissions(page)?;
        let mut page_permissions = Permission::NOTHING;
        if is_pages {
            let page = typo3_backend_utility::record::get_record(
                &self.utility,
                "pages",
                &uid,
                "*",
                "",
                true,
            )?;
            page_permissions = self.page_permissions(page)?;
        }
        let edit_content = permissions & Permission::CONTENT_EDIT == Permission::CONTENT_EDIT;
        let may_edit = if is_pages {
            page_permissions & Permission::PAGE_EDIT == Permission::PAGE_EDIT
        } else {
            edit_content
        };
        let enabled = |control: &str| {
            config
                .at(&["appearance", "enabledControls", control])
                .is_some_and(Value::to_bool)
        };
        let button = |attributes: &str, label: &str, icon: &str, indent: &str| {
            Ok::<_, Error>(format!(
                "\n{indent}<button type=\"button\" {attributes} title=\"{}\">\n{indent}    {}\n{indent}</button>",
                htmlspecialchars(&self.sl(label)?),
                self.icon_html(icon)?
            ))
        };
        let outer = " ".repeat(20);
        let inner = " ".repeat(24);
        let page_suffix = if is_pages { "Page" } else { "" };
        let (mut hide, mut delete, mut info, mut new) =
            (String::new(), String::new(), String::new(), String::new());
        let (mut up, mut down, mut dragdrop, mut localize, mut locked) = (
            String::new(),
            String::new(),
            String::new(),
            String::new(),
            String::new(),
        );
        if placeholder {
            let icon = self.icon("actions-edit-localize-status-low", IconSize::Small)?;
            icon.set_title(Some(&self.sl(&format!("{MISC}localize.isLocalizable"))?));
            localize = icon.render(None).map_err(crate::view::fluid_error)?;
        }
        if enabled("info") {
            info = if is_new {
                format!(
                    "<span class=\"btn btn-default disabled\">{}</span>",
                    self.icon_html("empty-empty")?
                )
            } else {
                button(
                    &format!(
                        "class=\"btn btn-default\" data-action=\"infowindow\" data-info-table=\"{}\" data-info-uid=\"{uid_html}\"",
                        htmlspecialchars(&table)
                    ),
                    &format!("{LIST}showInfo"),
                    "actions-document-info",
                    &outer,
                )?
            };
        }
        if !filled(&config, "readOnly") && !schema.is_read_only() && !placeholder {
            if enabled("new")
                && (manual_sorting || !schema.ctrl_string("useColumnsForDefaultValues").is_empty())
                && ((!is_pages && edit_content)
                    || (is_pages && permissions & Permission::PAGE_NEW == Permission::PAGE_NEW))
            {
                new = format!(
                    "\n{inner}<button type=\"button\" class=\"btn btn-default t3js-create-new-button\" data-record-uid=\"{uid_html}\" title=\"{}\"{}>\n{inner}    {}\n{inner}</button>",
                    htmlspecialchars(&self.sl(&format!(
                        "{LIST}new{}",
                        if is_pages { "Page" } else { "Record" }
                    ))?),
                    if config
                        .at(&["inline", "hideNewButton"])
                        .is_some_and(Value::to_bool)
                    {
                        " hidden"
                    } else {
                        ""
                    },
                    self.icon_html(if is_pages {
                        "actions-page-new"
                    } else {
                        "actions-add"
                    })?
                );
            }
            if enabled("sort") && may_edit && manual_sorting {
                let sort = |direction: &str, edge: &str, label: &str| {
                    let at_edge = config
                        .at(&["inline", edge])
                        .is_some_and(|edge| loosely_equal(edge, &uid));
                    button(
                        &format!(
                            "class=\"btn btn-default{}\" data-action=\"sort\" data-direction=\"{direction}\"",
                            if at_edge { " disabled" } else { "" }
                        ),
                        &format!("{LIST}{label}"),
                        &if at_edge {
                            "empty-empty".to_string()
                        } else {
                            format!("actions-move-{direction}")
                        },
                        &outer,
                    )
                };
                up = sort("up", "first", "moveUp")?;
                down = sort("down", "last", "moveDown")?;
            }
            if enabled("delete")
                && if is_pages {
                    page_permissions & Permission::PAGE_DELETE == Permission::PAGE_DELETE
                } else {
                    edit_content
                }
            {
                let mut record_info = record
                    .at(&["uid_local", "0", "title"])
                    .filter(|v| !v.is_null())
                    .map(to_string)
                    .unwrap_or_else(|| data.string(&["recordTitle"]));
                if self.utility.shall_display_debug_information() {
                    record_info.push_str(&format!(
                        " [{}:{}]",
                        data.table(),
                        data.string(&["vanillaUid"])
                    ));
                }
                delete = button(
                    &format!(
                        "class=\"btn btn-default t3js-editform-delete-inline-record\" data-record-info=\"{}\"",
                        htmlspecialchars(record_info.trim())
                    ),
                    &format!("{LIST}delete"),
                    "actions-edit-delete",
                    &outer,
                )?;
            }
            let hidden_field = schema.disabled_field().unwrap_or_default();
            if enabled("hide")
                && may_edit
                && let Some(field) = schema.field(&hidden_field)
                && (!field.supports_access_control()
                    || self.user(|user| {
                        user.check("non_exclude_fields", &format!("{table}:{hidden_field}"))
                    }))
            {
                let (icon, label) = if filled(&record, &hidden_field) {
                    ("actions-edit-unhide", "unHide")
                } else {
                    ("actions-edit-hide", "hide")
                };
                hide = button(
                    &format!(
                        "class=\"btn btn-default t3js-toggle-visibility-button\" data-hidden-field=\"{}\"",
                        htmlspecialchars(&hidden_field)
                    ),
                    &format!("{LIST}{label}{page_suffix}"),
                    icon,
                    &inner,
                )?;
            }
            if enabled("dragdrop")
                && may_edit
                && manual_sorting
                && appearance(&config, "useSortable", false)
            {
                dragdrop = format!(
                    "\n{outer}<span class=\"btn btn-default sortableHandle\" role=\"button\" tabindex=\"0\" aria-keyshortcuts=\"Alt+ArrowUp Alt+ArrowDown Alt+Shift+ArrowUp Alt+Shift+ArrowDown\" data-id=\"{uid_html}\" title=\"{}\">\n{outer}    {}\n{outer}</span>",
                    htmlspecialchars(&self.sl(&format!("{CORE}labels.move"))?),
                    self.icon_html("actions-move-move")?
                );
            }
        } else if placeholder
            && enabled("localize")
            && typo3_backend_utility::php::can_be_interpreted_as_integer(&value_of(
                &data.data,
                "inlineParentUid",
            ))
        {
            localize = button(
                &format!(
                    "class=\"btn btn-default t3js-synchronizelocalize-button\" data-type=\"{uid_html}\""
                ),
                &format!("{MISC}localize"),
                "actions-document-localize",
                &outer,
            )?;
        }
        if let Some(message) =
            typo3_backend_utility::record::is_record_locked(&self.utility, &table, to_int(&uid))?
        {
            let icon = self
                .shell
                .scope
                .backend
                .icon_factory
                .get_icon(
                    "status-user-backend",
                    IconSize::Small,
                    Some("overlay-edit"),
                    None,
                )
                .and_then(|icon| icon.render(None))
                .map_err(crate::view::fluid_error)?;
            locked = format!(
                "\n                <button type=\"button\" class=\"btn btn-default\" title=\"{}\">\n                    {icon}\n                </button>",
                htmlspecialchars(&message)
            );
        }
        let group = |content: &str| {
            format!("<div class=\"btn-group btn-group-sm\" role=\"group\">{content}</div>")
        };
        let mut out = String::new();
        let visibility = format!("{hide}{delete}");
        if !visibility.is_empty() {
            out.push_str(&group(&visibility));
        }
        let position = format!("{info}{new}{up}{down}{dragdrop}");
        if !position.is_empty() {
            out.push_str(&group(&position));
        }
        if !localize.is_empty() {
            out.push_str(&group(&localize));
        }
        if !locked.is_empty() {
            out.push_str(&format!(" {}", group(locked.trim())));
        }
        Ok(out)
    }
}

/// `OnFieldChangeTrait::getOnChildrenChangeAttrs()`.
pub(super) fn on_children_change_attributes(data: &FormData) -> Option<(String, String)> {
    let items: Array = field_change_func(data)
        .iter()
        .filter(|(key, _)| key_string(key) != "TBE_EDITOR_fieldChanged")
        .map(|(_, value)| value.clone())
        .collect();
    (!items.is_empty()).then(|| {
        (
            "data-formengine-on-field-change".into(),
            super::json_attribute(&Value::Array(items)),
        )
    })
}
