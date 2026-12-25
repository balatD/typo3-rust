//! The rendering part of FormEngine: `NodeFactory` with its containers, elements and the field
//! controls, wizards and information of the elements (`AbstractNode`, `AbstractContainer`,
//! `AbstractFormElement`, `NodeExpansion`).

mod ckeditor;
mod containers;
pub(crate) mod datetime;
mod elements;
mod expansion;
mod files;
mod flex;
mod inline;
pub(crate) mod rich_text;
mod select;
mod site_language;

pub(crate) use containers::override_field_conf;
pub(crate) use flex::FlexFormPosition;
use typo3_page_renderer::JavaScriptModuleInstruction;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use super::{FormData, FormEngine};
use crate::Error;
use crate::php::{htmlspecialchars, to_string};

/// The result array of a node (`initializeResultArray()`).
#[derive(Debug, Clone, Default)]
pub(crate) struct NodeResult {
    pub html: String,
    pub stylesheet_files: Vec<String>,
    pub java_script_modules: Vec<JavaScriptModuleInstruction>,
    pub inline_language_label_files: Vec<String>,
    pub inline_data: Array,
}

impl NodeResult {
    /// `mergeChildReturnIntoExistingResult()`.
    pub fn merge(&mut self, child: NodeResult, merge_html: bool) {
        if merge_html && !child.html.is_empty() && child.html != "0" {
            self.html.push('\n');
            self.html.push_str(&child.html);
        }
        self.stylesheet_files.extend(child.stylesheet_files);
        self.java_script_modules.extend(child.java_script_modules);
        self.inline_language_label_files
            .extend(child.inline_language_label_files);
        if !child.inline_data.is_empty() {
            typo3_page_renderer::util::merge_recursive_with_overrule(
                &mut self.inline_data,
                &child.inline_data,
            );
        }
    }

    pub fn module(&mut self, instruction: JavaScriptModuleInstruction) {
        self.java_script_modules.push(instruction);
    }
}

/// `JavaScriptModuleInstruction::create($name)`.
pub(crate) fn module(name: &str) -> JavaScriptModuleInstruction {
    JavaScriptModuleInstruction::create(name, None)
}

/// `GeneralUtility::implodeAttributes($attributes, true)` of attributes in order.
pub(crate) fn implode_attributes(attributes: &[(String, String)]) -> String {
    typo3_backend_utility::php::implode_attributes(attributes)
}

/// Ordered attributes, set like a PHP array.
#[derive(Debug, Clone, Default)]
pub(crate) struct Attributes(pub Vec<(String, String)>);

impl Attributes {
    pub fn set(&mut self, name: &str, value: impl Into<String>) {
        let value = value.into();
        match self.0.iter_mut().find(|(existing, _)| existing == name) {
            Some((_, existing)) => *existing = value,
            None => self.0.push((name.to_string(), value)),
        }
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(existing, _)| existing == name)
            .map(|(_, value)| value.as_str())
    }

    pub fn implode(&self) -> String {
        implode_attributes(&self.0)
    }
}

/// `json_encode($value)`.
pub(crate) fn json(value: &Value) -> String {
    crate::shell::json(value, 0)
}

/// `GeneralUtility::jsonEncodeForHtmlAttribute($value, false)`.
pub(crate) fn json_attribute(value: &Value) -> String {
    crate::shell::json_for_html_attribute(value)
}

/// `MathUtility::forceIntegerInRange()`.
pub(crate) fn force_integer_in_range(value: &Value, min: i64, max: i64, default: i64) -> i64 {
    typo3_datahandler::php::force_integer_in_range(value, min, max, default)
}

/// `AbstractFormElement::formMaxWidth($size)`.
pub(crate) fn form_max_width(size: i64) -> i64 {
    let compensated = (size as f64 * 1.33).round();
    (compensated * 12.0).ceil() as i64
}

impl FormEngine<'_, '_, '_> {
    /// `NodeFactory::create($data)->render()`.
    pub(crate) fn render(&self, data: &FormData) -> Result<NodeResult, Error> {
        let render_type = match data.at(&["renderType"]) {
            Some(Value::String(render_type)) if !render_type.is_empty() => {
                String::from_utf8_lossy(render_type).into_owned()
            }
            Some(Value::Array(_)) => {
                return Err(Error::exception(
                    "TYPO3\\CMS\\Backend\\Form\\Exception",
                    1739882175,
                    format!(
                        "\"renderType\" in TCA of field \"[{}][{}]\" does not contain a string. It might be an array instead of a string which could be the result of an array_merge_recursive() operation, for example on existing \"fieldControl\" keys (these need to have unique array key indices).",
                        data.string(&["tableName"]),
                        data.string(&["fieldName"])
                    ),
                ));
            }
            _ => {
                let table = data
                    .at(&["tableName"])
                    .map(to_string)
                    .unwrap_or_else(|| "unknown".into());
                let field = data
                    .at(&["fieldName"])
                    .map(to_string)
                    .unwrap_or_else(|| "unknown".into());
                return Err(Error::exception(
                    "TYPO3\\CMS\\Backend\\Form\\Exception",
                    1431452406,
                    format!("Missing \"renderType\" in TCA of field \"[{table}][{field}]\"."),
                ));
            }
        };
        if let Some(Value::Array(registry)) = self.sys(&["formEngine", "nodeRegistry"])
            && registry
                .values()
                .any(|entry| matches!(entry, Value::Array(e) if e.get(&Key::from("nodeName")).map(to_string).as_deref() == Some(render_type.as_str())))
        {
            return Err(Error::unsupported(format!(
                "nodes registered for the render type {render_type}"
            )));
        }
        if render_type == "text" && self.rich_text_resolved(data)? {
            return self.render_rich_text(data);
        }
        match render_type.as_str() {
            "formWrapContainer" => self.form_wrap_container(data),
            "fullRecordContainer" => self.full_record_container(data),
            "listOfFieldsContainer" => self.list_of_fields_container(data),
            "tabsContainer" => self.tabs_container(data),
            "noTabsContainer" => self.no_tabs_container(data),
            "paletteAndSingleContainer" => self.palette_and_single_container(data),
            "singleFieldContainer" => self.single_field_container(data),
            "fieldInformation" => self.field_information(data),
            "fieldWizard" => self.field_wizard(data),
            "fieldControl" => self.field_control(data),
            "hidden" => self.input_hidden_element(data),
            "passthrough" => Ok(NodeResult::default()),
            "input" => self.input_text_element(data),
            "text" => self.text_element(data),
            "codeEditor" => self.code_editor_element(data),
            "email" => self.email_element(data),
            "link" => self.link_element(data),
            "number" => self.number_element(data),
            "datetime" => self.datetime_element(data),
            "color" => self.color_element(data),
            "password" => self.password_element(data),
            "uuid" => self.uuid_element(data),
            "json" => self.json_element(data),
            "slug" => self.slug_element(data),
            "none" => self.none_element(data),
            "check" => self.checkbox_element(data),
            "checkboxToggle" => self.checkbox_toggle_element(data, false),
            "checkboxLabeledToggle" => self.checkbox_toggle_element(data, true),
            "radio" => self.radio_element(data),
            "selectSingle" | "language" => self.select_single_element(data),
            "selectSingleBox" => self.select_single_box_element(data),
            "selectCheckBox" => self.select_check_box_element(data),
            "selectMultipleSideBySide" => self.select_multiple_side_by_side_element(data),
            "selectTree" => self.select_tree_element(data),
            "category" => self.category_element(data),
            "tablePermission" => self.table_permission_element(data),
            "group" => self.group_element(data),
            "folder" => self.group_element(data),
            "inline" => self.inline_control_container(data),
            "inlineRecordContainer" => self.inline_record_container(data),
            "imageManipulation" => self.image_manipulation_element(data),
            "fileInfo" => self.file_info_element(data),
            "flex" => self.flex_form_entry_container(data),
            "flexFormContainerContainer" => self.flex_form_container_container(data),
            "flexFormElementContainer" => self.flex_form_element_container(data),
            "flexFormNoTabsContainer" => self.flex_form_no_tabs_container(data),
            "flexFormSectionContainer" => self.flex_form_section_container(data),
            "flexFormTabsContainer" => self.flex_form_tabs_container(data),
            "country" => self.select_country_element(data),
            "siteLanguage" => self.site_language_container(data),
            "outerWrapContainer"
            | "textTable"
            | "user"
            | "belayoutwizard" => Err(Error::unsupported(format!(
                "the FormEngine node {render_type}"
            ))),
            "userSysFileStorageIsPublic" => self.storage_is_public_element(data),
            "avatar" => self.avatar_element(data),
            "mfaInfo" => self.mfa_info_element(data),
            "file" => self.files_control_container(data),
            "fileReferenceContainer" => self.file_reference_container(data),
            // field information and wizards
            "tcaDescription" => Ok(NodeResult::default()),
            "backendLayoutFromParentPage" => self.backend_layout_from_parent_page(data),
            "noSelectableItemsAvailable" => self.no_selectable_items_available(data),
            "adminIsSystemMaintainer" => self.admin_is_system_maintainer(data),
            "localizationStateSelector" => self.localization_state_selector(data),
            "otherLanguageContent" => self.other_language_content(data),
            "defaultLanguageDifferences" => self.default_language_differences(data),
            "selectIcons" => self.select_icons(data),
            "shortcutValidation" => self.shortcut_validation(data),
            "recordsOverview" => self.records_overview(data),
            "tableList" => self.table_list(data),
            "otherLanguageThumbnails" => self.other_language_thumbnails(data),
            _ => self.unknown_element(data, &render_type),
        }
    }

    /// The node of a field control: `None` when the control renders nothing.
    pub(crate) fn render_control(&self, data: &FormData) -> Result<Option<ControlResult>, Error> {
        let render_type = data.string(&["renderType"]);
        match render_type.as_str() {
            "addRecord" => self.add_record_control(data),
            "editPopup" => self.edit_popup_control(data),
            "elementBrowser" => self.element_browser_control(data),
            "insertClipboard" => self.insert_clipboard_control(data),
            "linkPopup" => self.link_popup_control(data),
            "listModule" => self.list_module_control(data),
            "resetSelection" => self.reset_selection_control(data),
            "passwordGenerator" => self.password_generator_control(data),
            other => Err(Error::unsupported(format!("the field control {other}"))),
        }
    }

    /// `renderFieldInformation()`, `renderFieldWizard()` and `renderFieldControl()` of
    /// elements: the defaults of the element merged with the TCA configuration.
    pub(crate) fn render_expansion(
        &self,
        data: &FormData,
        kind: &str,
        defaults: Array,
    ) -> Result<NodeResult, Error> {
        let mut expansion = defaults;
        if let Some(Value::Array(from_tca)) =
            data.at(&["parameterArray", "fieldConf", "config", kind])
        {
            typo3_page_renderer::util::merge_recursive_with_overrule(&mut expansion, from_tca);
        }
        let mut options = data.clone();
        options.set(&["renderType"], kind);
        options.set(&["renderData", kind], expansion);
        self.render(&options)
    }

    /// `renderLabel($for)` of elements.
    pub(crate) fn render_label(&self, data: &FormData, for_id: &str) -> Result<String, Error> {
        let mut label = htmlspecialchars(&data.string(&["parameterArray", "fieldConf", "label"]));
        if self.utility.shall_display_debug_information() {
            label.push_str(&format!(
                " <code>[{}]</code>",
                htmlspecialchars(&debug_field_name(data))
            ));
        }
        let mut html = format!(
            "<label for=\"{}\" class=\"form-label t3js-formengine-label\">{label}</label>",
            htmlspecialchars(for_id)
        );
        html.push_str(&self.render_description(data)?);
        Ok(html)
    }

    /// `wrapWithFieldsetAndLegend()` of elements.
    pub(crate) fn wrap_with_fieldset_and_legend(
        &self,
        data: &FormData,
        inner: &str,
    ) -> Result<String, Error> {
        let mut legend = htmlspecialchars(&data.string(&["parameterArray", "fieldConf", "label"]));
        if self.utility.shall_display_debug_information() {
            legend.push_str(&format!(
                " <code>[{}]</code>",
                htmlspecialchars(&debug_field_name(data))
            ));
        }
        Ok([
            "<fieldset>".to_string(),
            format!("<legend class=\"form-label t3js-formengine-label\">{legend}</legend>"),
            self.render_description(data)?,
            inner.to_string(),
            "</fieldset>".to_string(),
        ]
        .join("\n"))
    }

    /// `AbstractContainer::wrapWithFieldsetAndLegend()`: unlike the one of the elements, on one
    /// line.
    pub(crate) fn wrap_container_with_fieldset_and_legend(
        &self,
        data: &FormData,
        content: &str,
    ) -> Result<String, Error> {
        let mut legend = htmlspecialchars(&data.string(&["parameterArray", "fieldConf", "label"]));
        if self.utility.shall_display_debug_information() {
            let field = data
                .at(&["flexFormContainerFieldName"])
                .filter(|v| !v.is_null())
                .or_else(|| data.at(&["flexFormFieldName"]).filter(|v| !v.is_null()))
                .or_else(|| data.at(&["fieldName"]))
                .map(to_string)
                .unwrap_or_default();
            legend.push_str(&format!(" <code>[{}]</code>", htmlspecialchars(&field)));
        }
        Ok(format!(
            "<fieldset><legend class=\"form-label t3js-formengine-label\">{legend}</legend>{}{content}</fieldset>",
            self.render_description(data)?
        ))
    }

    /// `renderDescription()`.
    pub(crate) fn render_description(&self, data: &FormData) -> Result<String, Error> {
        let description = data.string(&["parameterArray", "fieldConf", "description"]);
        if description.is_empty() {
            return Ok(String::new());
        }
        let description = self.sl(&description)?;
        if description.is_empty() {
            return Ok(String::new());
        }
        Ok(format!(
            "<div class=\"form-description\">{}</div>",
            crate::form_engine::render::nl2br(&htmlspecialchars(&description))
        ))
    }
}

/// `nl2br()`.
pub(crate) fn nl2br(text: &str) -> String {
    typo3_backend_utility::php::nl2br(text)
}

fn debug_field_name(data: &FormData) -> String {
    for key in [
        "flexFormContainerFieldName",
        "flexFormFieldName",
        "containerFieldName",
        "fieldName",
    ] {
        if let Some(value) = data.at(&[key]).filter(|v| !v.is_null()) {
            return to_string(value);
        }
    }
    String::new()
}

/// The result of a field control: icon, title and link attributes with further assets.
pub(crate) struct ControlResult {
    pub icon_identifier: String,
    pub title: String,
    pub link_attributes: Attributes,
    pub result: NodeResult,
}

/// `AbstractNode::getValidationDataAsJsonString($config)`.
pub(crate) fn validation_data(config: &Array, timezone_offset: i64) -> String {
    let mut rules = Array::new();
    if let Some(eval) = config.get(&Key::from("eval")).filter(|v| v.to_bool()) {
        for kind in crate::form_engine::data::trim_explode(",", &to_string(eval), true) {
            let mut rule = Array::new();
            rule.insert("type", kind);
            rules.push(rule);
        }
    }
    if let Some(Value::Array(range)) = config.get(&Key::from("range")).filter(|v| v.to_bool()) {
        let mut rule = Array::new();
        rule.insert("type", "range");
        let is_datetime =
            config.get(&Key::from("type")).map(to_string).as_deref() == Some("datetime");
        for bound in ["lower", "upper"] {
            if let Some(value) = range.get(&Key::from(bound)).filter(|v| v.to_bool()) {
                let integer = crate::php::to_int(value);
                if is_datetime {
                    let date = typo3_php::datetime::DateTime::new(
                        integer,
                        if timezone_offset == 0 {
                            typo3_php::datetime::TimeZone::Utc
                        } else {
                            typo3_php::datetime::TimeZone::Offset(timezone_offset as i32)
                        },
                    );
                    rule.insert(
                        bound,
                        String::from_utf8_lossy(&date.format(b"Y-m-d\\TH:i:s")).into_owned(),
                    );
                } else {
                    rule.insert(bound, integer);
                }
            }
        }
        rules.push(rule);
    }
    let maxitems = config.get(&Key::from("maxitems"));
    let minitems = config.get(&Key::from("minitems"));
    if maxitems.is_some_and(Value::to_bool) || minitems.is_some_and(Value::to_bool) {
        let min = minitems
            .filter(|v| !v.is_null())
            .map(crate::php::to_int)
            .unwrap_or(0);
        let max = maxitems
            .filter(|v| !v.is_null())
            .map(crate::php::to_int)
            .unwrap_or(99999);
        let kind = config
            .get(&Key::from("type"))
            .cloned()
            .unwrap_or(Value::Null);
        let mut rule = Array::new();
        rule.insert(
            "type",
            if kind.to_bool() {
                kind
            } else {
                Value::from("range")
            },
        );
        rule.insert("minItems", min);
        rule.insert("maxItems", max);
        rules.push(rule);
    }
    if config
        .get(&Key::from("required"))
        .is_some_and(Value::to_bool)
    {
        let mut rule = Array::new();
        rule.insert("type", "required");
        rules.push(rule);
    }
    if config.get(&Key::from("min")).is_some_and(Value::to_bool) {
        let mut rule = Array::new();
        rule.insert("type", "min");
        rules.push(rule);
    }
    json(&Value::Array(rules))
}

/// `getOnFieldChangeItems($items)`: the change handlers as list of arrays.
pub(crate) fn on_field_change_items(items: &Array) -> Array {
    items.values().cloned().collect()
}

/// `getOnFieldChangeAttrs($event, $items)`.
pub(crate) fn on_field_change_attributes(event: &str, items: &Array) -> Vec<(String, String)> {
    if items.is_empty() {
        return Vec::new();
    }
    vec![
        ("data-formengine-field-change-event".into(), event.into()),
        (
            "data-formengine-field-change-items".into(),
            json_attribute(&Value::Array(on_field_change_items(items))),
        ),
    ]
}

/// `parameterArray['fieldChangeFunc']` of the element.
pub(crate) fn field_change_func(data: &FormData) -> Array {
    data.array(&["parameterArray", "fieldChangeFunc"])
}

/// `(string)($config[$key] ?? '')`.
pub(crate) fn config_string(config: &Array, keys: &[&str]) -> String {
    config.at(keys).map(to_string).unwrap_or_default()
}
