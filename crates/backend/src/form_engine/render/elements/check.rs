//! `CheckboxElement`, `CheckboxToggleElement`, `CheckboxLabeledToggleElement` and
//! `RadioElement`.

use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use super::super::{NodeResult, field_change_func, implode_attributes, on_field_change_attributes};
use super::standard_wizards;
use crate::Error;
use crate::form_engine::{FormData, FormEngine, string_of, unique_id};
use crate::php::{htmlspecialchars, to_int, to_string};

impl FormEngine<'_, '_, '_> {
    /// `appendValueToLabelInDebugMode()`.
    fn label_with_debug_value(&self, label: &str, value: &str) -> String {
        if !value.is_empty() && self.utility.shall_display_debug_information() {
            return format!("{label} [{value}]").trim().to_string();
        }
        label.trim().to_string()
    }

    /// `checkBoxParams()`.
    pub(super) fn check_box_params(
        &self,
        name: &str,
        value: i64,
        checkbox: i64,
        count: usize,
        changes: &Array,
        invert: bool,
    ) -> String {
        let mut items = Array::new();
        let mut bitmask = Array::new();
        bitmask.insert("name", "typo3-backend-form-update-bitmask");
        let mut bitmask_data = Array::new();
        bitmask_data.insert("position", checkbox);
        bitmask_data.insert("total", count as i64);
        bitmask_data.insert("invert", invert);
        bitmask_data.insert("elementName", name);
        bitmask.insert("data", bitmask_data);
        items.push(bitmask);
        for change in changes.values() {
            items.push(change.clone());
        }
        let mut attributes = on_field_change_attributes("click", &items);
        let checked = checkbox < 63 && value & (1i64 << checkbox) != 0;
        if checked != invert {
            attributes.push(("checked".into(), "checked".into()));
        }
        attributes.push((
            "data-invert-state-display".into(),
            if invert { "true" } else { "false" }.into(),
        ));
        implode_attributes(&attributes)
    }

    /// The three checkbox elements; `kind` is "check", "toggle" or "labeled".
    fn checkbox_like_element(&self, data: &FormData, kind: &str) -> Result<NodeResult, Error> {
        let config = data.array(&["parameterArray", "fieldConf", "config"]);
        let disabled = config
            .get(&Key::from("readOnly"))
            .is_some_and(Value::to_bool);
        let mut items = match config.get(&Key::from("items")) {
            Some(Value::Array(items)) => items.clone(),
            _ => Array::new(),
        };
        if items.is_empty() {
            let mut item = Array::new();
            item.insert("label", "");
            items.push(item);
        }
        let count = items.len();
        let value = data
            .at(&["parameterArray", "itemFormElValue"])
            .map(to_int)
            .unwrap_or(0);
        let cols = config.get(&Key::from("cols")).map(to_int).unwrap_or(0);
        let name = data.string(&["parameterArray", "itemFormElName"]);
        let mut element = String::new();
        let entries: Vec<(i64, String)> = items
            .iter()
            .enumerate()
            .map(|(index, (key, item))| {
                let label = match item {
                    Value::Array(item) => string_of(item, "label"),
                    _ => String::new(),
                };
                let position = match (cols > 1 || kind == "check", key) {
                    (true, Key::Int(key)) => *key,
                    _ => index as i64,
                };
                (position, label)
            })
            .collect();
        if cols > 1 {
            element.push_str(&format!(
                "<div class=\"form-grid\" style=\"--typo3-form-grid-columns: {cols};\">"
            ));
            for (position, label) in &entries {
                element.push_str("<div class=\"form-group\">");
                element.push_str(
                    &self.single_checkbox(data, kind, label, *position, value, count, disabled)?,
                );
                element.push_str("</div>");
            }
            element.push_str("</div>");
        } else {
            for (position, label) in &entries {
                element.push_str(
                    &self.single_checkbox(data, kind, label, *position, value, count, disabled)?,
                );
            }
        }
        if !disabled {
            element.push_str(&format!(
                "<input type=\"hidden\" name=\"{}\" value=\"{}\" />",
                htmlspecialchars(&name),
                htmlspecialchars(&value.to_string())
            ));
        }
        let mut result = NodeResult::default();
        let information = self.element_information(data, Array::new(), &mut result)?;
        let wizard = self.element_wizard(data, standard_wizards(), &mut result)?;
        let mut html = vec![
            "<div class=\"formengine-field-item t3js-formengine-field-item\">".to_string(),
            information,
            "<div class=\"form-wizards-wrap\">".into(),
            "<div class=\"form-wizards-item-element\">".into(),
            element,
            "</div>".into(),
        ];
        if !disabled && !wizard.is_empty() && wizard != "0" {
            html.extend([
                "<div class=\"form-wizards-item-bottom\">".into(),
                wizard,
                "</div>".into(),
            ]);
        }
        html.extend(["</div>".to_string(), "</div>".into()]);
        result.html = self.wrap_with_fieldset_and_legend(data, &html.join("\n"))?;
        Ok(result)
    }

    /// `renderSingleCheckboxElement()` of the checkbox elements.
    #[allow(clippy::too_many_arguments)]
    fn single_checkbox(
        &self,
        data: &FormData,
        kind: &str,
        label: &str,
        position: i64,
        value: i64,
        count: usize,
        disabled: bool,
    ) -> Result<String, Error> {
        let config = data.array(&["parameterArray", "fieldConf", "config"]);
        let name = data.string(&["parameterArray", "itemFormElName"]);
        let inline = config.get(&Key::from("cols")).map(to_string).as_deref() == Some("inline");
        let invert_index = if kind == "toggle" { 0 } else { position };
        let invert = matches!(
            config.at(&["items", &invert_index.to_string(), "invertStateDisplay"]),
            Some(Value::Bool(true))
        );
        let parameters = self.check_box_params(
            &name,
            value,
            position,
            count,
            &field_change_func(data),
            invert,
        );
        let prefix = match kind {
            "toggle" => "formengine-check-toggle-",
            "labeled" => "formengine-check-labeled-",
            _ => "formengine-check-",
        };
        let id = htmlspecialchars(&format!("{}-{position}", unique_id(prefix)));
        let escaped_label = if label.is_empty() || label == "0" {
            String::new()
        } else {
            htmlspecialchars(label)
        };
        let debug_label = self.label_with_debug_value(&escaped_label, &value.to_string());
        let inline_class = if inline { " form-check-inline" } else { "" };
        let disabled_class = if disabled { " disabled" } else { "" };
        let input_name = htmlspecialchars(&name);
        Ok(match kind {
            "toggle" => {
                let parent_label = data.string(&["parameterArray", "fieldConf", "label"]);
                format!(
                    "\n            <div class=\"form-check form-switch{inline_class}{disabled_class}\">\n                <input type=\"checkbox\"\n                    class=\"form-check-input\"\n                    value=\"1\"\n                    role=\"switch\"\n                    data-formengine-input-name=\"{input_name}\"\n                    {parameters}\n                    {}\n                    id=\"{id}\" />\n                <label class=\"form-check-label\" for=\"{id}\">\n                    {debug_label}<span class=\"visually-hidden\">{}</span>\n                </label>\n            </div>",
                    if disabled {
                        " disabled=\"disabled\""
                    } else {
                        ""
                    },
                    htmlspecialchars(&parent_label)
                )
            }
            "labeled" => {
                let checked_label = config
                    .at(&["items", &position.to_string(), "labelChecked"])
                    .map(to_string)
                    .unwrap_or_default();
                let unchecked_label = config
                    .at(&["items", &position.to_string(), "labelUnchecked"])
                    .map(to_string)
                    .unwrap_or_default();
                format!(
                    "\n            <div class=\"form-check form-check-type-labeled-toggle{inline_class}{disabled_class}\">\n                <input type=\"checkbox\"\n                    class=\"form-check-input\"\n                    value=\"1\"\n                    data-form-check-label-checked=\"{checked_label}\"\n                    data-form-check-label-unchecked=\"{unchecked_label}\"\n                    data-formengine-input-name=\"{input_name}\"\n                    {parameters}\n                    {}\n                    id=\"{id}\" />\n                <label class=\"form-check-label\" for=\"{id}\">\n                    {debug_label}\n                </label>\n            </div>",
                    if disabled {
                        " disabled=\"disabled\""
                    } else {
                        ""
                    }
                )
            }
            _ => {
                let registry = self.shell.scope.backend.icon_factory.registry();
                let icon = |name: &str, fallback: &str| -> String {
                    let identifier = config
                        .at(&["items", &position.to_string(), name])
                        .filter(|v| v.to_bool())
                        .map(to_string)
                        .unwrap_or_else(|| fallback.into());
                    if registry.is_registered(&identifier) {
                        identifier
                    } else {
                        fallback.into()
                    }
                };
                let checked = self
                    .icon(
                        &icon("iconIdentifierChecked", "actions-check"),
                        typo3_fluid_typo3::icon::IconSize::Small,
                    )?
                    .render(Some("inline"))
                    .map_err(crate::view::fluid_error)?;
                let unchecked = self
                    .icon(
                        &icon("iconIdentifierUnchecked", "empty-empty"),
                        typo3_fluid_typo3::icon::IconSize::Small,
                    )?
                    .render(Some("inline"))
                    .map_err(crate::view::fluid_error)?;
                format!(
                    "\n            <div class=\"form-check form-check-type-icon-toggle{inline_class}{disabled_class}\">\n                <input type=\"checkbox\"\n                    class=\"form-check-input\"\n                    value=\"1\"\n                    data-formengine-input-name=\"{input_name}\"\n                    {parameters}\n                    {}\n                    id=\"{id}\" />\n                <label class=\"form-check-label\" for=\"{id}\">\n                    <span class=\"form-check-label-icon\">\n                        <span class=\"form-check-label-icon-checked\">{checked}</span>\n                        <span class=\"form-check-label-icon-unchecked\">{unchecked}</span>\n                    </span>\n                    {debug_label}\n                </label>\n            </div>",
                    if disabled {
                        " disabled=\"disabled\""
                    } else {
                        ""
                    }
                )
            }
        })
    }

    /// `CheckboxElement`.
    pub(in super::super) fn checkbox_element(&self, data: &FormData) -> Result<NodeResult, Error> {
        self.checkbox_like_element(data, "check")
    }

    /// `CheckboxToggleElement` and `CheckboxLabeledToggleElement`.
    pub(in super::super) fn checkbox_toggle_element(
        &self,
        data: &FormData,
        labeled: bool,
    ) -> Result<NodeResult, Error> {
        self.checkbox_like_element(data, if labeled { "labeled" } else { "toggle" })
    }

    /// `RadioElement`.
    pub(in super::super) fn radio_element(&self, data: &FormData) -> Result<NodeResult, Error> {
        let config = data.array(&["parameterArray", "fieldConf", "config"]);
        let disabled = if config
            .get(&Key::from("readOnly"))
            .is_some_and(Value::to_bool)
        {
            " disabled"
        } else {
            ""
        };
        let mut result = NodeResult::default();
        let information = self.element_information(data, Array::new(), &mut result)?;
        let wizard = self.element_wizard(data, standard_wizards(), &mut result)?;
        let name = data.string(&["parameterArray", "itemFormElName"]);
        let current = data.string(&["parameterArray", "itemFormElValue"]);
        let mut html = vec![
            "<div class=\"formengine-field-item t3js-formengine-field-item\">".to_string(),
            information,
            "<div class=\"form-wizards-wrap\">".into(),
            "<div class=\"form-wizards-item-element\">".into(),
        ];
        for (number, item) in config
            .array_at(&["items"])
            .cloned()
            .unwrap_or_default()
            .iter()
        {
            let Value::Array(item) = item else { continue };
            let label = string_of(item, "label");
            let value = string_of(item, "value");
            let id = htmlspecialchars(&format!(
                "{}-{}",
                unique_id("formengine-radio-"),
                crate::form_engine::key_string(number)
            ));
            let mut attributes = Array::new();
            attributes.insert("type", "radio");
            attributes.insert("id", id.as_str());
            attributes.insert(
                "value",
                item.get(&Key::from("value"))
                    .cloned()
                    .unwrap_or(Value::Null),
            );
            attributes.insert("class", "form-check-input");
            attributes.insert("name", name.as_str());
            for (attribute, attribute_value) in
                on_field_change_attributes("click", &field_change_func(data))
            {
                attributes.insert(attribute.as_str(), attribute_value);
            }
            if value == current {
                attributes.insert("checked", "checked");
            }
            html.push(format!("<div class=\"form-check{disabled}\">"));
            html.push(format!(
                "<input {}{disabled}>",
                typo3_page_renderer::util::implode_attributes(&attributes, true, true)
            ));
            html.push(format!("<label class=\"form-check-label\" for=\"{id}\">"));
            html.push(htmlspecialchars(
                &self.label_with_debug_value(&label, &value),
            ));
            html.push("</label>".into());
            html.push("</div>".into());
        }
        html.push("</div>".into());
        if disabled.is_empty() && !wizard.is_empty() && wizard != "0" {
            html.extend([
                "<div class=\"form-wizards-item-bottom\">".into(),
                wizard,
                "</div>".into(),
            ]);
        }
        html.extend(["</div>".to_string(), "</div>".into()]);
        result.html = self.wrap_with_fieldset_and_legend(data, &html.join("\n"))?;
        Ok(result)
    }
}
