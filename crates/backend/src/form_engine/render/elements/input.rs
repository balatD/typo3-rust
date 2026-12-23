//! The text elements: `InputTextElement`, `EmailElement`, `TextElement`, `CodeEditorElement`,
//! `InputSlugElement` and `DatetimeElement`.

use typo3_backend_utility::record;
use typo3_fluid_typo3::icon::IconSize;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use super::super::{
    Attributes, NodeResult, config_string, field_change_func, force_integer_in_range,
    form_max_width, implode_attributes, json, json_attribute, module, on_field_change_attributes,
    validation_data,
};
use super::{render_textarea, standard_wizards};
use crate::Error;
use crate::fal::fal_error;
use crate::form_engine::data::trim_explode;
use crate::form_engine::{FormData, FormEngine, string_of, unique_id};
use crate::php::{htmlspecialchars, to_int, to_string};
use crate::view::fluid_error;

pub(super) fn config_of(data: &FormData) -> Array {
    data.array(&["parameterArray", "fieldConf", "config"])
}

pub(super) fn item_name(data: &FormData) -> String {
    data.string(&["parameterArray", "itemFormElName"])
}

pub(super) fn width_of(config: &Array, default: i64) -> i64 {
    let size = config
        .get(&Key::from("size"))
        .cloned()
        .unwrap_or(Value::Int(default));
    form_max_width(force_integer_in_range(&size, 10, 50, 0))
}

pub(super) fn read_only_input(
    label: String,
    information: String,
    width: i64,
    id: &str,
    name: &str,
    value: &str,
) -> String {
    [
        label,
        "<div class=\"formengine-field-item t3js-formengine-field-item\">".into(),
        information,
        "<div class=\"form-wizards-wrap\">".into(),
        "<div class=\"form-wizards-item-element\">".into(),
        format!("<div class=\"form-control-wrap\" style=\"max-width: {width}px\">"),
        format!(
            "<input class=\"form-control\" id=\"{}\" name=\"{}\" value=\"{}\" type=\"text\" disabled>",
            htmlspecialchars(id),
            htmlspecialchars(name),
            htmlspecialchars(value)
        ),
        "</div>".into(),
        "</div>".into(),
        "</div>".into(),
        "</div>".into(),
    ]
    .join("\n")
}

/// The field with its controls and wizards (`$mainFieldHtml` of the input elements).
pub(super) fn main_field(
    width: Option<i64>,
    element: Vec<String>,
    aside: &[String],
    wizard: &str,
) -> String {
    let mut html = vec![
        match width {
            Some(width) => {
                format!("<div class=\"form-control-wrap\" style=\"max-width: {width}px\">")
            }
            None => "<div class=\"form-control-wrap\">".into(),
        },
        "<div class=\"form-wizards-wrap\">".into(),
        "<div class=\"form-wizards-item-element\">".into(),
    ];
    html.extend(element);
    html.push("</div>".into());
    if aside.iter().any(|part| !part.is_empty() && part != "0") {
        html.push(
            "<div class=\"form-wizards-item-aside form-wizards-item-aside--field-control\">".into(),
        );
        html.push("<div class=\"btn-group\">".into());
        html.extend(aside.iter().cloned());
        html.push("</div>".into());
        html.push("</div>".into());
    }
    if !wizard.is_empty() && wizard != "0" {
        html.push("<div class=\"form-wizards-item-bottom\">".into());
        html.push(wizard.to_string());
        html.push("</div>".into());
    }
    html.push("</div>".into());
    html.push("</div>".into());
    html.join("\n")
}

impl FormEngine<'_, '_, '_> {
    /// `InputTextElement` and `EmailElement`, which share their markup.
    fn input_like_element(&self, data: &FormData, email: bool) -> Result<NodeResult, Error> {
        let mut config = config_of(data);
        let value = data
            .at(&["parameterArray", "itemFormElValue"])
            .cloned()
            .unwrap_or(Value::Null);
        let width = width_of(&config, 30);
        let id = unique_id("formengine-input-");
        let name = item_name(data);
        let label = self.render_label(data, &id)?;
        let mut result = NodeResult::default();
        let information = self.element_information(data, Array::new(), &mut result)?;
        if config
            .get(&Key::from("readOnly"))
            .is_some_and(Value::to_bool)
        {
            result.html =
                read_only_input(label, information, width, &id, &name, &to_string(&value));
            return Ok(result);
        }
        let field = data.string(&["fieldName"]);
        let mut eval_list = trim_explode(",", &config_string(&config, &["eval"]), true);
        let mut params = Array::new();
        params.insert("field", name.as_str());
        if email {
            eval_list.retain(|value| value == "unique" || value == "uniqueInPid");
            eval_list.push("trim".into());
            if config
                .get(&Key::from("nullable"))
                .is_some_and(Value::to_bool)
            {
                eval_list.push("null".into());
            }
            params.insert("evalList", eval_list.join(","));
        } else {
            if let Some(Value::Array(formevals)) =
                self.shell
                    .scope
                    .instance
                    .system
                    .at(&["SC_OPTIONS", "tce", "formevals"])
                && eval_list
                    .iter()
                    .any(|eval| formevals.contains_key(&Key::from(eval.as_str())))
            {
                return Err(Error::unsupported("custom form evaluations"));
            }
            if config
                .get(&Key::from("nullable"))
                .is_some_and(Value::to_bool)
            {
                eval_list.push("null".into());
            }
            if eval_list.iter().any(|e| e == "is_in") {
                if !config_string(&config, &["is_in"]).is_empty() {
                    params.insert(
                        "is_in",
                        config
                            .get(&Key::from("is_in"))
                            .cloned()
                            .unwrap_or(Value::Null),
                    );
                } else {
                    eval_list.retain(|e| e != "is_in");
                }
            } else {
                config.remove(&Key::from("is_in"));
            }
            if !eval_list.is_empty() {
                params.insert("evalList", eval_list.join(","));
            }
        }
        let mut attributes = Attributes::default();
        attributes.set("value", "");
        attributes.set("id", id.as_str());
        if email {
            attributes.set("maxlength", "254");
        }
        attributes.set(
            "data-formengine-validation-rules",
            validation_data(&config, self.timezone_offset()),
        );
        attributes.set("data-formengine-input-params", json(&Value::Array(params)));
        attributes.set("data-formengine-input-name", name.as_str());
        if !email {
            let max = config.get(&Key::from("max")).map(to_int).unwrap_or(0);
            if max > 0 {
                attributes.set("maxlength", max.to_string());
            }
            let min = config.get(&Key::from("min")).map(to_int).unwrap_or(0);
            if min > 0 && (max == 0 || min <= max) {
                attributes.set("minlength", min.to_string());
            }
        }
        if config
            .get(&Key::from("placeholder"))
            .is_some_and(Value::to_bool)
        {
            attributes.set(
                "placeholder",
                config_string(&config, &["placeholder"]).trim(),
            );
        }
        if let Some(autocomplete) = config
            .get(&Key::from("autocomplete"))
            .filter(|v| !v.is_null())
        {
            attributes.set(
                "autocomplete",
                if autocomplete.to_bool() {
                    "on".to_string()
                } else {
                    format!("new-{field}")
                },
            );
        }
        let control = self.element_control(data, Array::new(), &mut result)?;
        let wizard = self.element_wizard(data, standard_wizards(), &mut result)?;
        let kind = if email { "email" } else { "text" };
        let mut element = Vec::new();
        if let Some(Value::Array(items)) = config.at(&["valuePicker", "items"]) {
            attributes.set("class", "form-control");
            element.push("<typo3-backend-combobox>".to_string());
            element.push(format!(
                "<input type=\"{kind}\" {} />",
                attributes.implode()
            ));
            for item in items.values() {
                let item = match item {
                    Value::Array(item) => item.clone(),
                    _ => Array::new(),
                };
                element.push(format!(
                    "<typo3-backend-combobox-choice value=\"{}\">{}</typo3-backend-combobox-choice>",
                    htmlspecialchars(&config_string(&item, &["value"])),
                    htmlspecialchars(&self.sl(&config_string(&item, &["label"]))?)
                ));
            }
            element.push("</typo3-backend-combobox>".into());
            result.module(module("@typo3/backend/element/combobox-element.js"));
        } else {
            attributes.set(
                "class",
                "form-control form-control-clearable t3js-clearable",
            );
            element.push(format!(
                "<input type=\"{kind}\" {} />",
                attributes.implode()
            ));
        }
        element.push(format!(
            "<input type=\"hidden\" name=\"{name}\" value=\"{}\" />",
            htmlspecialchars(&to_string(&value))
        ));
        let main = main_field(Some(width), element, &[control], &wizard);
        let full = self.null_checkbox_wrap(
            data,
            value.is_null(),
            main,
            |shortened| {
                format!(
                    "<div class=\"form-control-wrap\" style=\"max-width:{width}px\">\n<input type=\"text\" class=\"form-control\" disabled=\"disabled\" value=\"{}\" />\n</div>",
                    htmlspecialchars(shortened)
                )
            },
            true,
        )?;
        result.html = format!(
            "{label}\n            <div class=\"formengine-field-item t3js-formengine-field-item\">\n                {information}{full}\n            </div>"
        );
        Ok(result)
    }

    /// `InputTextElement`.
    pub(in super::super) fn input_text_element(
        &self,
        data: &FormData,
    ) -> Result<NodeResult, Error> {
        self.input_like_element(data, false)
    }

    /// `EmailElement`.
    pub(in super::super) fn email_element(&self, data: &FormData) -> Result<NodeResult, Error> {
        self.input_like_element(data, true)
    }

    /// `TextElement`.
    pub(in super::super) fn text_element(&self, data: &FormData) -> Result<NodeResult, Error> {
        let config = config_of(data);
        let value = data
            .at(&["parameterArray", "itemFormElValue"])
            .cloned()
            .unwrap_or(Value::Null);
        let value_string = to_string(&value);
        let width = config
            .get(&Key::from("cols"))
            .filter(|v| v.to_bool())
            .map(|cols| form_max_width(force_integer_in_range(cols, 10, 50, 0)));
        let id = unique_id("formengine-textarea-");
        let name = item_name(data);
        let label = self.render_label(data, &id)?;
        let configured_rows = config
            .get(&Key::from("rows"))
            .filter(|v| v.to_bool())
            .cloned()
            .unwrap_or(Value::Int(5));
        let mut rows = force_integer_in_range(&configured_rows, 1, 20, 0);
        let original_rows = rows;
        let length = value_string.len() as i64;
        if length > 80 {
            let lines = value_string.split('\n').count() as i64;
            rows = force_integer_in_range(
                &Value::Int((length as f64 / 40.0).round() as i64),
                lines,
                20,
                0,
            );
            if rows < original_rows {
                rows = original_rows;
            }
        }
        let mut result = NodeResult::default();
        let information = self.element_information(data, Array::new(), &mut result)?;
        let wrap_open = match width {
            Some(width) => {
                format!("<div class=\"form-control-wrap\" style=\"max-width: {width}px\">")
            }
            None => "<div class=\"form-control-wrap\">".into(),
        };
        if config
            .get(&Key::from("readOnly"))
            .is_some_and(Value::to_bool)
        {
            let attributes = vec![
                ("class".to_string(), "form-control".to_string()),
                ("id".into(), id.clone()),
                ("name".into(), name.clone()),
                ("rows".into(), rows.to_string()),
                ("disabled".into(), "disabled".into()),
            ];
            result.html = [
                label,
                "<div class=\"formengine-field-item t3js-formengine-field-item\">".into(),
                information,
                "<div class=\"form-wizards-wrap\">".into(),
                "<div class=\"form-wizards-item-element\">".into(),
                wrap_open,
                render_textarea(&value_string, &attributes),
                "</div>".into(),
                "</div>".into(),
                "</div>".into(),
                "</div>".into(),
            ]
            .join("\n");
            return Ok(result);
        }
        let eval_list = trim_explode(",", &config_string(&config, &["eval"]), true);
        if let Some(Value::Array(formevals)) =
            self.shell
                .scope
                .instance
                .system
                .at(&["SC_OPTIONS", "tce", "formevals"])
            && eval_list
                .iter()
                .any(|eval| formevals.contains_key(&Key::from(eval.as_str())))
        {
            return Err(Error::unsupported("custom form evaluations"));
        }
        let changes = field_change_func(data);
        let mut attributes = Attributes::default();
        attributes.set("id", id.as_str());
        attributes.set("name", name.as_str());
        attributes.set(
            "data-formengine-validation-rules",
            validation_data(&config, self.timezone_offset()),
        );
        attributes.set("data-formengine-input-name", name.as_str());
        attributes.set("rows", rows.to_string());
        let wrap = config
            .get(&Key::from("wrap"))
            .filter(|v| v.to_bool())
            .map(to_string)
            .unwrap_or_else(|| "virtual".into());
        attributes.set("wrap", wrap);
        for (name, value) in on_field_change_attributes("change", &changes) {
            attributes.set(&name, value);
        }
        let mut classes = vec![
            "form-control",
            "t3js-formengine-textarea",
            "formengine-textarea",
        ];
        if config
            .get(&Key::from("fixedFont"))
            .is_some_and(Value::to_bool)
        {
            classes.push("font-monospace");
        }
        if config
            .get(&Key::from("enableTabulator"))
            .is_some_and(Value::to_bool)
        {
            classes.push("t3js-enable-tab");
        }
        attributes.set("class", classes.join(" "));
        let max = config.get(&Key::from("max")).map(to_int).unwrap_or(0);
        if max > 0 {
            attributes.set("maxlength", max.to_string());
        }
        let min = config.get(&Key::from("min")).map(to_int).unwrap_or(0);
        if min > 0 && (max == 0 || min <= max) {
            attributes.set("minlength", min.to_string());
        }
        if config
            .get(&Key::from("placeholder"))
            .is_some_and(Value::to_bool)
        {
            attributes.set(
                "placeholder",
                config_string(&config, &["placeholder"]).trim(),
            );
        }
        let mut value_picker = Vec::new();
        if let Some(Value::Array(items)) = config.at(&["valuePicker", "items"]) {
            let mut picker_attributes = Attributes::default();
            picker_attributes.set("class", "form-select form-control-adapt");
            for (name, value) in on_field_change_attributes("change", &changes) {
                picker_attributes.set(&name, value);
            }
            value_picker.push(format!(
                "<typo3-formengine-valuepicker {}>",
                super::super::implode_attributes(&[(
                    "linked-field".into(),
                    format!("[data-formengine-input-name=\"{name}\"]")
                )])
            ));
            value_picker.push(format!("<select {}>", picker_attributes.implode()));
            value_picker.push("<option></option>".into());
            for item in items.values() {
                let item = match item {
                    Value::Array(item) => item.clone(),
                    _ => Array::new(),
                };
                value_picker.push(format!(
                    "<option value=\"{}\">{}</option>",
                    htmlspecialchars(&config_string(&item, &["value"])),
                    htmlspecialchars(&self.sl(&config_string(&item, &["label"]))?)
                ));
            }
            value_picker.push("</select>".into());
            value_picker.push("</typo3-formengine-valuepicker>".into());
            result.module(module(
                "@typo3/backend/form-engine/field-wizard/value-picker.js",
            ));
        }
        let control = self.element_control(data, Array::new(), &mut result)?;
        let wizard = self.element_wizard(data, standard_wizards(), &mut result)?;
        let mut main = vec![
            wrap_open.clone(),
            "<div class=\"form-wizards-wrap\">".into(),
            "<div class=\"form-wizards-item-element\">".into(),
            render_textarea(&value_string, &attributes.0),
            "</div>".into(),
        ];
        if !value_picker.is_empty() || (!control.is_empty() && control != "0") {
            main.push(
                "<div class=\"form-wizards-item-aside form-wizards-item-aside--field-control\">"
                    .into(),
            );
            main.push("<div class=\"btn-group\">".into());
            main.push(value_picker.join("\n"));
            main.push(control);
            main.push("</div>".into());
            main.push("</div>".into());
        }
        if !wizard.is_empty() && wizard != "0" {
            main.push("<div class=\"form-wizards-item-bottom\">".into());
            main.push(wizard);
            main.push("</div>".into());
        }
        main.push("</div>".into());
        main.push("</div>".into());
        let main = main.join("\n");
        let fixed_font = config.contains_key(&Key::from("fixedFont"));
        let placeholder_attributes = {
            let mut list = vec![
                (
                    "class".to_string(),
                    format!(
                        "form-control formengine-textarea{}",
                        if fixed_font { " font-monospace" } else { "" }
                    ),
                ),
                ("disabled".into(), "disabled".into()),
                (
                    "rows".into(),
                    attributes.get("rows").unwrap_or_default().to_string(),
                ),
                (
                    "wrap".into(),
                    attributes.get("wrap").unwrap_or_default().to_string(),
                ),
            ];
            if let Some(maxlength) = attributes.get("maxlength") {
                list.push(("maxlength".into(), maxlength.to_string()));
            }
            list
        };
        let full = self.null_checkbox_wrap(
            data,
            value.is_null(),
            main,
            |shortened| {
                format!(
                    "{wrap_open}\n{}\n</div>",
                    render_textarea(shortened, &placeholder_attributes)
                )
            },
            false,
        )?;
        result.html = format!(
            "{label}\n             <typo3-formengine-element-text class=\"formengine-field-item t3js-formengine-field-item\" recordFieldId=\"{}\">\n                {information}\n                {full}\n            </typo3-formengine-element-text>",
            htmlspecialchars(&id)
        );
        result.module(module("@typo3/backend/form-engine/element/text-element.js"));
        Ok(result)
    }

    /// `CodeEditor::registerConfiguration()`: the addons of the registry, their style sheets added
    /// to the result.
    pub(super) fn register_code_editor_addons(&self, result: &mut NodeResult) -> Vec<Array> {
        let registrations = self.code_editor_registrations.get() + 1;
        self.code_editor_registrations.set(registrations);
        let addons_configuration = self
            .shell
            .scope
            .backend
            .configuration
            .code_editor
            .array_at(&["addons"])
            .cloned()
            .unwrap_or_default();
        // The addon registry is a singleton every element registers the addons with again.
        let mut addons: Vec<Array> = Vec::new();
        for _ in 0..registrations {
            for addon in addons_configuration.values() {
                if let Value::Array(addon) = addon {
                    addons.push(addon.clone());
                }
            }
        }
        for addon in &addons {
            if let Some(Value::Array(files)) = addon.get(&Key::from("cssFiles")) {
                result
                    .stylesheet_files
                    .extend(files.values().map(to_string));
            }
        }
        addons
    }

    /// `CodeEditorElement`.
    pub(in super::super) fn code_editor_element(
        &self,
        data: &FormData,
    ) -> Result<NodeResult, Error> {
        let mut result = NodeResult::default();
        result.module(module(
            "@typo3/backend/code-editor/element/code-mirror-element.js",
        ));
        let addons = self.register_code_editor_addons(&mut result);
        let configuration = &self.shell.scope.backend.configuration.code_editor;
        let config = config_of(data);
        let mut attributes = Attributes::default();
        attributes.set("wrap", "off");
        attributes.set(
            "data-formengine-validation-rules",
            validation_data(&config, self.timezone_offset()),
        );
        if let Some(rows) = config.get(&Key::from("rows"))
            && typo3_backend_utility::php::can_be_interpreted_as_integer(rows)
        {
            attributes.set("rows", to_string(rows));
        }
        let mut settings = Array::new();
        for addon in &addons {
            if let Some(Value::Array(options)) = addon.get(&Key::from("options")) {
                settings = typo3_php::array::array_merge(&[&settings, options]);
            }
        }
        if config
            .get(&Key::from("readOnly"))
            .is_some_and(Value::to_bool)
        {
            settings.insert("readonly", true);
        }
        if config
            .at(&["appearance", "lineWrapping"])
            .is_some_and(Value::to_bool)
        {
            settings.insert("linewrapping", true);
        }
        let name = item_name(data);
        // getMode()
        let modes = configuration
            .array_at(&["modes"])
            .cloned()
            .unwrap_or_default();
        let mode = match config.get(&Key::from("format")).filter(|v| !v.is_null()) {
            None => modes
                .values()
                .filter_map(|mode| match mode {
                    Value::Array(mode)
                        if mode.get(&Key::from("default")).is_some_and(Value::to_bool) =>
                    {
                        Some(mode.clone())
                    }
                    _ => None,
                })
                .last(),
            Some(format) => {
                let format = to_string(format);
                let identifier = format.rsplit('/').next().unwrap_or_default().to_string();
                modes
                    .get(&Key::from(identifier.as_str()))
                    .and_then(|mode| match mode {
                        Value::Array(mode) => Some(mode.clone()),
                        _ => None,
                    })
            }
        };
        let Some(mode) = mode else {
            return Err(Error::exception(
                "TYPO3\\CMS\\Backend\\CodeEditor\\Exception\\InvalidModeException",
                1499710203,
                "Tried to get unregistered code editor mode",
            ));
        };
        let addon_modules: Array = addons
            .iter()
            .filter_map(|addon| {
                addon
                    .get(&Key::from("module"))
                    .filter(|v| v.to_bool())
                    .cloned()
            })
            .collect();
        let keymaps: Array = addons
            .iter()
            .filter_map(|addon| {
                addon
                    .get(&Key::from("keymap"))
                    .filter(|v| v.to_bool())
                    .cloned()
            })
            .collect();
        attributes.set("class", "form-control font-monospace enable-tab");
        attributes.set(
            "id",
            format!("t3editor_{}", typo3_datahandler::php::md5(name.as_bytes())),
        );
        attributes.set("name", name.as_str());
        let mut editor_attributes = Attributes::default();
        for (key, value) in settings.iter() {
            editor_attributes.set(&crate::form_engine::key_string(key), attribute_value(value));
        }
        editor_attributes.set("name", name.as_str());
        editor_attributes.set(
            "mode",
            json_attribute(mode.get(&Key::from("module")).unwrap_or(&Value::Null)),
        );
        editor_attributes.set("addons", json_attribute(&Value::Array(addon_modules)));
        editor_attributes.set("keymaps", json_attribute(&Value::Array(keymaps)));
        let value = data.string(&["parameterArray", "itemFormElValue"]);
        let editor = [
            format!(
                "<typo3-t3editor-codemirror {}>",
                editor_attributes.implode()
            ),
            render_textarea(&value, &attributes.0),
            "<input type=\"hidden\" name=\"target\" value=\"0\" />".to_string(),
            format!(
                "<input type=\"hidden\" name=\"effectivePid\" value=\"{}\" />",
                htmlspecialchars(
                    &data
                        .at(&["effectivePid"])
                        .filter(|value| !value.is_null())
                        .map_or_else(|| "0".to_string(), to_string)
                )
            ),
            "</typo3-t3editor-codemirror>".to_string(),
        ]
        .join("\n");
        let information = self.element_information(data, Array::new(), &mut result)?;
        let control = self.element_control(data, Array::new(), &mut result)?;
        let wizard = self.element_wizard(data, standard_wizards(), &mut result)?;
        let mut html = vec![
            "<div class=\"formengine-field-item t3js-formengine-field-item\">".to_string(),
            information,
            "<div class=\"form-control-wrap\">".into(),
            "<div class=\"form-wizards-wrap\">".into(),
            "<div class=\"form-wizards-item-element\">".into(),
            editor,
            "</div>".into(),
        ];
        if !control.is_empty() && control != "0" {
            html.extend([
                "<div class=\"form-wizards-item-aside form-wizards-item-aside--field-control\">"
                    .into(),
                "<div class=\"btn-group\">".into(),
                control,
                "</div>".into(),
                "</div>".into(),
            ]);
        }
        if !wizard.is_empty() && wizard != "0" {
            html.extend([
                "<div class=\"form-wizards-item-bottom\">".into(),
                wizard,
                "</div>".into(),
            ]);
        }
        html.extend(["</div>".to_string(), "</div>".into(), "</div>".into()]);
        result.html = self.wrap_with_fieldset_and_legend(data, &html.join("\n"))?;
        Ok(result)
    }

    /// `InputSlugElement`.
    pub(in super::super) fn slug_element(&self, data: &FormData) -> Result<NodeResult, Error> {
        let table = data.table();
        let row = data.array(&["databaseRow"]);
        let mut language_id = 0;
        if let Some(language_field) = self
            .utility
            .schema(&table)
            .and_then(|schema| schema.language_field())
        {
            language_id = match row.get(&Key::from(language_field.as_str())) {
                Some(Value::Array(values)) => values.get(&Key::Int(0)).map(to_int).unwrap_or(0),
                Some(value) if !value.is_null() => to_int(value),
                _ => 0,
            };
        }
        let config = config_of(data);
        let eval_list = trim_explode(",", &config_string(&config, &["eval"]), true);
        let width = width_of(&config, 30);
        let field = data.string(&["fieldName"]);
        let base_url = data.string(&["customData", &field, "slugPrefix"]);
        let id = unique_id("formengine-input-");
        let label = self.render_label(data, &id)?;
        let value = String::from_utf8_lossy(&typo3_routing::php::rawurldecode(
            data.string(&["parameterArray", "itemFormElValue"])
                .as_bytes(),
        ))
        .into_owned();
        let name = item_name(data);
        let mut result = NodeResult::default();
        let information = self.element_information(data, Array::new(), &mut result)?;
        let pointer = data.string(&["processedTca", "ctrl", "transOrigPointerField"]);
        let pointer_value = match row.get(&Key::from(pointer.as_str())) {
            Some(Value::Array(values)) => values.get(&Key::Int(0)).cloned(),
            other => other.cloned(),
        };
        let base_html = if base_url.is_empty() {
            String::new()
        } else {
            format!(
                "<span class=\"input-group-text\">{}</span>",
                htmlspecialchars(&base_url)
            )
        };
        if config
            .get(&Key::from("readOnly"))
            .is_some_and(Value::to_bool)
            && !pointer.is_empty()
            && pointer_value.is_some_and(|v| v.to_bool())
            && typo3_backend_utility::php::in_list(
                &data.string(&["parameterArray", "fieldConf", "l10n_display"]),
                "defaultAsReadonly",
            )
        {
            let attributes = vec![
                ("class".to_string(), "form-control".to_string()),
                ("data-formengine-input-name".into(), name.clone()),
                ("type".into(), "text".into()),
                ("value".into(), value.clone()),
                ("title".into(), value.clone()),
                ("id".into(), id.clone()),
            ];
            result.html = [
                label,
                "<div class=\"formengine-field-item t3js-formengine-field-item\">".into(),
                information,
                format!("<div class=\"form-control-wrap\" style=\"max-width: {width}px\">"),
                "<div class=\"form-wizards-wrap\">".into(),
                "<div class=\"form-wizards-item-element\">".into(),
                "<div class=\"input-group\">".into(),
                base_html,
                format!(
                    "<input {} disabled>",
                    super::super::implode_attributes(&attributes)
                ),
                "</div>".into(),
                "</div>".into(),
                "</div>".into(),
                "</div>".into(),
                "</div>".into(),
            ]
            .join("\n");
            return Ok(result);
        }
        let control = self.element_control(data, Array::new(), &mut result)?;
        let wizard = self.element_wizard(data, standard_wizards(), &mut result)?;
        let toggle = self.sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:buttons.toggleSlugExplanation")?;
        let recreate = self.sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:buttons.recreateSlugExplanation")?;
        let success = self.sl(&format!(
            "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:slugCreation.success.{}",
            if table == "pages" { "page" } else { "record" }
        ))?;
        let error = self
            .sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:slugCreation.error")?;
        let slug_id = format!("t3js-form-field-slug-id{}", unique_id(""));
        let mut params = Array::new();
        params.insert("field", name.as_str());
        params.insert("evalList", eval_list.join(","));
        let proposal = format!(
            "<samp class=\"text-nowrap\">{}<span class=\"fw-bold\">/abc/</span></samp>",
            htmlspecialchars(&base_url)
        );
        let mut html = vec![
            label,
            "<div class=\"formengine-field-item t3js-formengine-field-item\">".into(),
            information,
            format!(
                "<div class=\"form-control-wrap\" style=\"max-width: {width}px\" id=\"{}\">",
                htmlspecialchars(&slug_id)
            ),
            "<div class=\"form-wizards-wrap\">".into(),
            "<div class=\"form-wizards-item-element\">".into(),
            "<div class=\"input-group\">".into(),
            base_html,
            "<input".into(),
            " class=\"form-control t3js-form-field-slug-readonly\"".into(),
            format!(" title=\"{}\"", htmlspecialchars(&value)),
            format!(" value=\"{}\"", htmlspecialchars(&value)),
            " readonly".into(),
            " />".into(),
            "<input type=\"text\"".into(),
            format!(" id=\"{}\"", htmlspecialchars(&id)),
            " class=\"form-control t3js-form-field-slug-input hidden\"".into(),
            format!(
                " placeholder=\"{}\"",
                htmlspecialchars(
                    &row.get(&Key::from("slug"))
                        .filter(|v| !v.is_null())
                        .map(to_string)
                        .unwrap_or_else(|| "/".into())
                )
            ),
            format!(
                " data-formengine-validation-rules=\"{}\"",
                htmlspecialchars(&validation_data(&config, self.timezone_offset()))
            ),
            format!(
                " data-formengine-input-params=\"{}\"",
                htmlspecialchars(&json(&Value::Array(params)))
            ),
            format!(
                " data-formengine-input-name=\"{}\"",
                htmlspecialchars(&name)
            ),
            " />".into(),
            "<input type=\"hidden\"".into(),
            " class=\"t3js-form-field-slug-hidden\"".into(),
            format!(" name=\"{}\"", htmlspecialchars(&name)),
            format!(" value=\"{}\"", htmlspecialchars(&value)),
            " />".into(),
            format!(
                "<button class=\"btn btn-default t3js-form-field-slug-toggle\" type=\"button\" title=\"{}\">",
                htmlspecialchars(&toggle)
            ),
            self.icon_html("actions-version-workspaces-preview-link")?,
            "</button>".into(),
            format!(
                "<button class=\"btn btn-default t3js-form-field-slug-recreate\" type=\"button\" title=\"{}\">",
                htmlspecialchars(&recreate)
            ),
            self.icon_html("actions-refresh")?,
            "</button>".into(),
            "</div>".into(),
            "</div>".into(),
        ];
        if !control.is_empty() && control != "0" {
            html.extend([
                "<div class=\"form-wizards-item-aside form-wizards-item-aside--field-control\">"
                    .into(),
                "<div class=\"btn-group\">".into(),
                control,
                "</div>".into(),
                "</div>".into(),
            ]);
        }
        html.extend([
            "<div class=\"form-wizards-item-bottom\">".to_string(),
            "<div class=\"t3js-form-proposal-accepted callout callout-success hidden mt-3 mb-0\">"
                .into(),
            "<div class=\"callout-content\">".into(),
            "<div class=\"callout-body\">".into(),
            crate::form_engine::sprintf(
                &htmlspecialchars(&success),
                &[Value::from(proposal.as_str())],
            ),
            "</div>".into(),
            "</div>".into(),
            "</div>".into(),
            "<div class=\"t3js-form-proposal-different callout callout-warning hidden mt-3 mb-0\">"
                .into(),
            "<div class=\"callout-content\">".into(),
            "<div class=\"callout-body\">".into(),
            crate::form_engine::sprintf(
                &htmlspecialchars(&error),
                &[Value::from(proposal.as_str())],
            ),
            "</div>".into(),
            "</div>".into(),
            "</div>".into(),
            wizard,
            "</div>".into(),
            "</div>".into(),
            "</div>".into(),
            "</div>".into(),
        ]);
        result.html = html.join("\n");
        let prefix = match name.rfind('[') {
            Some(position) => name[..position].to_string(),
            None => name.clone(),
        };
        let mut listeners = Array::new();
        let mut include_uid = false;
        if let Some(Value::Array(fields)) = config.at(&["generatorOptions", "fields"]) {
            for parts in fields.values() {
                let parts: Vec<String> = match parts {
                    Value::Array(parts) => parts.values().map(to_string).collect(),
                    other => trim_explode(",", &to_string(other), false),
                };
                for listener in parts {
                    if listener == "uid" {
                        include_uid = true;
                        continue;
                    }
                    listeners.insert(
                        listener.as_str(),
                        format!("{prefix}[{}]", htmlspecialchars(&listener)),
                    );
                }
            }
        }
        let parent_page_id = data
            .at(&["parentPageRow", "uid"])
            .cloned()
            .unwrap_or(Value::Int(0));
        let record_type = data.string(&["recordTypeValue"]);
        let signature = self.shell.scope.backend.hash.hmac(
            &[
                table.clone(),
                data.string(&["effectivePid"]),
                data.string(&["databaseRow", "uid"]),
                language_id.to_string(),
                field.clone(),
                data.command(),
                to_string(&parent_page_id),
                record_type.clone(),
            ]
            .concat(),
            "TYPO3\\CMS\\Backend\\Controller\\FormSlugAjaxController",
            typo3_authentication::security::HashAlgo::Sha1,
        );
        let mut options = Array::new();
        options.insert(
            "pageId",
            data.at(&["effectivePid"]).cloned().unwrap_or(Value::Null),
        );
        options.insert(
            "recordId",
            row.get(&Key::from("uid")).cloned().unwrap_or(Value::Null),
        );
        options.insert("tableName", table.as_str());
        options.insert("fieldName", field.as_str());
        options.insert("config", config.clone());
        options.insert("listenerFieldNames", listeners);
        options.insert("language", language_id);
        options.insert("originalValue", value.as_str());
        options.insert("signature", signature);
        options.insert("command", data.command());
        options.insert("parentPageId", parent_page_id);
        options.insert("recordType", record_type);
        options.insert("includeUidInValues", include_uid);
        let mut instruction = module("@typo3/backend/form-engine/element/slug-element.js");
        instruction.instance(vec![
            Value::from(format!("#{slug_id}")),
            Value::Array(options),
        ]);
        result.module(instruction);
        Ok(result)
    }

    /// `AbstractFormElement::formatValue()` of the date and time formats without options.
    fn format_date_value(&self, format: &str, item_value: &str) -> String {
        use typo3_backend_utility::date;
        let timestamp = to_int(&Value::from(item_value));
        match format {
            "date" if Value::from(item_value).to_bool() => date::date(&self.utility, timestamp),
            "date" => String::new(),
            "datetime" if !item_value.is_empty() => date::datetime(&self.utility, timestamp),
            "time" if !item_value.is_empty() => date::time(timestamp, false),
            "datetimesec" if !item_value.is_empty() => date::datetimesec(&self.utility, timestamp),
            "timesec" if !item_value.is_empty() => date::time(timestamp, true),
            _ => item_value.to_string(),
        }
    }

    /// `DatetimeElement`.
    pub(in super::super) fn datetime_element(&self, data: &FormData) -> Result<NodeResult, Error> {
        let table = data.table();
        let field = data.string(&["fieldName"]);
        let config = config_of(data);
        let format = config
            .get(&Key::from("format"))
            .filter(|v| !v.is_null())
            .map(to_string)
            .unwrap_or_else(|| "datetime".into());
        if !["datetime", "date", "time", "timesec", "datetimesec"].contains(&format.as_str()) {
            return Err(Error::exception(
                "UnexpectedValueException",
                1647947686,
                format!(
                    "Format \"{format}\" for field \"{field}\" in table \"{table}\" is not valid. Must be either empty or set to one of: \"date\", \"datetime\", \"time\", \"timesec\", \"datetimesec\"."
                ),
            ));
        }
        let value = data
            .at(&["parameterArray", "itemFormElValue"])
            .cloned()
            .unwrap_or(Value::Null);
        let datetime = super::super::datetime::as_datetime(&value);
        if !value.is_null() && datetime.is_none() {
            return Err(Error::exception(
                "UnexpectedValueException",
                1731132127,
                format!(
                    "The formEngine itemFormElValue parameter for field \"{field}\" in table \"{table}\" is not valid. It must be an instance of `\\DateTimeInterface` but is `{}`. Make sure to have it processed by `FormDataProvider/DatabaseRowDateTimeFields`.",
                    typo3_php::php::type_name(&value)
                ),
            ));
        }
        let default_size = match format.as_str() {
            "datetimesec" => 14,
            "date" | "datetime" => 13,
            _ => 10,
        };
        let width = width_of(&config, default_size);
        let id = unique_id("formengine-input-");
        let name = item_name(data);
        let label = self.render_label(data, &id)?;
        let mut result = NodeResult::default();
        let information = self.element_information(data, Array::new(), &mut result)?;
        if config
            .get(&Key::from("readOnly"))
            .is_some_and(Value::to_bool)
        {
            let item_value = match &datetime {
                None => String::new(),
                Some(datetime) => {
                    let part = |format: &str| to_int(&Value::from(datetime.format(format)));
                    match format.as_str() {
                        "time" => (part("H") * 3600 + part("i") * 60).to_string(),
                        "timesec" => (part("H") * 3600 + part("i") * 60 + part("s")).to_string(),
                        _ => datetime.timestamp().to_string(),
                    }
                }
            };
            let formatted = self.format_date_value(&format, &item_value);
            let html = [
                label,
                "<div class=\"formengine-field-item t3js-formengine-field-item\">".into(),
                information,
                "<div class=\"form-wizards-wrap\">".into(),
                "<div class=\"form-wizards-item-element\">".into(),
                format!("<div class=\"form-control-wrap\" style=\"max-width: {width}px\">"),
                format!(
                    "<input class=\"form-control\" id=\"{}\" name=\"{}\" value=\"{}\" type=\"text\" disabled>",
                    htmlspecialchars(&id),
                    htmlspecialchars(&name),
                    htmlspecialchars(&formatted)
                ),
                "</div>".into(),
                "</div>".into(),
                "</div>".into(),
                "</div>".into(),
            ];
            result.html = html.join("\n");
            return Ok(result);
        }
        let mut eval_list = vec![format.clone()];
        if config
            .get(&Key::from("nullable"))
            .is_some_and(Value::to_bool)
        {
            eval_list.push("null".into());
        }
        let mut params = Array::new();
        params.insert("field", name.as_str());
        params.insert("evalList", eval_list.join(","));
        let mut attributes = Attributes::default();
        attributes.set("value", "");
        attributes.set("id", id.as_str());
        attributes.set("class", "form-control form-control-clearable");
        attributes.set("data-input-type", "datetimepicker");
        attributes.set("data-date-type", format.as_str());
        attributes.set(
            "data-formengine-validation-rules",
            validation_data(&config, self.timezone_offset()),
        );
        attributes.set("data-formengine-input-params", json(&Value::Array(params)));
        attributes.set("data-formengine-input-name", name.as_str());
        if config
            .get(&Key::from("placeholder"))
            .is_some_and(Value::to_bool)
        {
            attributes.set(
                "placeholder",
                config_string(&config, &["placeholder"]).trim(),
            );
        }
        if ["datetime", "date", "datetimesec"].contains(&format.as_str()) {
            let zone = super::super::datetime::server_zone(&self.timezone())?;
            for (bound, attribute) in [
                ("lower", "data-date-min-date"),
                ("upper", "data-date-max-date"),
            ] {
                if let Some(limit) = config.at(&["range", bound]).filter(|v| !v.is_null()) {
                    let date = typo3_php::datetime::DateTime::new(to_int(limit), zone);
                    attributes.set(
                        attribute,
                        String::from_utf8_lossy(&date.format(b"Y-m-d\\TH:i:s")).into_owned(),
                    );
                }
            }
        }
        let wizard = self.element_wizard(data, standard_wizards(), &mut result)?;
        let control = self.element_control(data, Array::new(), &mut result)?;
        let button_label = htmlspecialchars(&self.sl(
            "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.datepicker.label",
        )?);
        let iso = datetime
            .map(|d| d.format("Y-m-d\\TH:i:s"))
            .unwrap_or_default();
        let mut html = vec![
            format!("<div class=\"form-control-wrap\" style=\"max-width: {width}px\">"),
            "<div class=\"form-wizards-wrap\">".into(),
            "<div class=\"form-wizards-item-element\">".into(),
            "<div class=\"input-group\">".into(),
            format!("<input type=\"text\" {} />", attributes.implode()),
            format!(
                "<input type=\"hidden\" name=\"{name}\" value=\"{}\" />",
                htmlspecialchars(&iso)
            ),
            format!(
                "<button class=\"btn btn-default\" aria-label=\"{button_label}\" type=\"button\" data-global-event=\"click\" data-action-focus=\"#{id}\">"
            ),
            self.icon_html("actions-edit-pick-date")?,
            "</button>".into(),
            "</div>".into(),
            "</div>".into(),
        ];
        if !control.is_empty() && control != "0" {
            html.extend([
                "<div class=\"form-wizards-item-aside form-wizards-item-aside--field-control\">"
                    .into(),
                "<div class=\"btn-group\">".into(),
                control,
                "</div>".into(),
                "</div>".into(),
            ]);
        }
        if !wizard.is_empty() && wizard != "0" {
            html.extend([
                "<div class=\"form-wizards-item-bottom\">".into(),
                wizard,
                "</div>".into(),
            ]);
        }
        html.extend(["</div>".to_string(), "</div>".into()]);
        let main = html.join("\n");
        // Without a placeholder dates have no null checkbox, an empty date is null
        let full = if config_string(&config, &["mode"]) == "useOrOverridePlaceholder" {
            self.null_checkbox_wrap(
                data,
                datetime.is_none(),
                main,
                |shortened| {
                    format!(
                        "<div class=\"form-control-wrap\" style=\"max-width:{width}px\">\n<input type=\"text\" class=\"form-control\" disabled=\"disabled\" value=\"{}\" />\n</div>",
                        htmlspecialchars(shortened)
                    )
                },
                false,
            )?
        } else {
            main
        };
        result.html = format!(
            "{label}\n            <typo3-formengine-element-datetime class=\"formengine-field-item t3js-formengine-field-item\" recordFieldId=\"{}\">\n                {information}\n                {full}\n            </typo3-formengine-element-datetime>",
            htmlspecialchars(&id)
        );
        result.module(module(
            "@typo3/backend/form-engine/element/datetime-element.js",
        ));
        Ok(result)
    }
}

impl FormEngine<'_, '_, '_> {
    /// `LinkElement`.
    pub(in super::super) fn link_element(&self, data: &FormData) -> Result<NodeResult, Error> {
        let table = data.table();
        let field = data.string(&["fieldName"]);
        let config = config_of(data);
        if matches!(config.get(&Key::from("allowedTypes")), Some(Value::Array(types)) if types.is_empty())
        {
            return Err(Error::exception(
                "RuntimeException",
                1646922484,
                format!(
                    "Field \"{field}\" in table \"{table}\" of type \"link\" defines an empty list of allowed link types."
                ),
            ));
        }
        let value = data
            .at(&["parameterArray", "itemFormElValue"])
            .cloned()
            .unwrap_or(Value::Null);
        let width = width_of(&config, 30);
        let id = unique_id("formengine-input-");
        let name = item_name(data);
        let label = self.render_label(data, &id)?;
        let mut result = NodeResult::default();
        let information = self.element_information(data, Array::new(), &mut result)?;
        if config
            .get(&Key::from("readOnly"))
            .is_some_and(Value::to_bool)
        {
            result.html = [
                label,
                "<div class=\"formengine-field-item t3js-formengine-field-item\">".into(),
                information,
                "<div class=\"form-wizards-wrap\">".into(),
                "<div class=\"form-wizards-item-element\">".into(),
                format!("<div class=\"form-control-wrap\" style=\"max-width: {width}px\">"),
                format!(
                    "<input class=\"form-control\" id=\"{}\" name=\"{}\" value=\"{}\" type=\"text\" disabled>",
                    htmlspecialchars(&id),
                    htmlspecialchars(&name),
                    htmlspecialchars(&to_string(&value))
                ),
                "</div>".into(),
                "</div>".into(),
                "</div>".into(),
                "</div>".into(),
            ]
            .join("\n");
            return Ok(result);
        }
        let mut eval_list = vec!["trim"];
        if config
            .get(&Key::from("nullable"))
            .is_some_and(Value::to_bool)
        {
            eval_list.push("null");
        }
        let mut params = Array::new();
        params.insert("field", name.as_str());
        params.insert("evalList", eval_list.join(","));
        let mut attributes = Attributes::default();
        attributes.set("value", "");
        attributes.set("id", id.as_str());
        attributes.set(
            "class",
            "form-control form-control-clearable t3js-clearable t3js-form-field-link-input",
        );
        attributes.set(
            "data-formengine-validation-rules",
            validation_data(&config, self.timezone_offset()),
        );
        attributes.set("data-formengine-input-params", json(&Value::Array(params)));
        attributes.set("data-formengine-input-name", name.as_str());
        if config
            .get(&Key::from("placeholder"))
            .is_some_and(Value::to_bool)
        {
            attributes.set(
                "placeholder",
                config_string(&config, &["placeholder"]).trim(),
            );
        }
        if let Some(autocomplete) = config
            .get(&Key::from("autocomplete"))
            .filter(|v| !v.is_null())
        {
            attributes.set(
                "autocomplete",
                if autocomplete.to_bool() {
                    "on".to_string()
                } else {
                    format!("new-{field}")
                },
            );
        }
        let mut value_picker = Vec::new();
        if let Some(Value::Array(items)) = config.at(&["valuePicker", "items"]) {
            let picker = [
                (
                    "linked-field".to_string(),
                    format!("[data-formengine-input-name=\"{name}\"]"),
                ),
                ("class".into(), "form-control-clearable-wrapper".into()),
            ];
            let mut select = vec![(
                "class".to_string(),
                "form-select form-control-adapt".to_string(),
            )];
            select.extend(on_field_change_attributes(
                "change",
                &data.array(&["parameterArray", "fieldChangeFunc"]),
            ));
            value_picker.push(format!(
                "<typo3-formengine-valuepicker {}>",
                implode_attributes(&picker)
            ));
            value_picker.push(format!("<select {}>", implode_attributes(&select)));
            value_picker.push("<option></option>".into());
            for item in items.values() {
                let item = match item {
                    Value::Array(item) => item.clone(),
                    _ => Array::new(),
                };
                value_picker.push(format!(
                    "<option value=\"{}\">{}</option>",
                    htmlspecialchars(&config_string(&item, &["value"])),
                    htmlspecialchars(&self.sl(&config_string(&item, &["label"]))?)
                ));
            }
            value_picker.push("</select>".into());
            value_picker.push("</typo3-formengine-valuepicker>".into());
            result.module(module(
                "@typo3/backend/form-engine/field-wizard/value-picker.js",
            ));
        }
        let wizard = self.element_wizard(data, standard_wizards(), &mut result)?;
        // initializeLinkPopup(): the link browser as field control
        let mut data = data.clone();
        if config
            .at(&["appearance", "enableBrowser"])
            .is_none_or(|enabled| enabled.is_null() || enabled.to_bool())
        {
            let mut options = Array::new();
            if let Some(Value::Array(types)) = config.get(&Key::from("allowedTypes"))
                && types.values().next().map(to_string).as_deref() != Some("*")
            {
                options.insert(
                    "allowedTypes",
                    self.resolve_allowed_link_types(&data, types),
                );
            }
            for (key, option) in [
                ("allowedOptions", "allowedOptions"),
                ("allowedFileExtensions", "allowedFileExtensions"),
            ] {
                if let Some(Value::Array(values)) = config.at(&["appearance", key])
                    && values.values().next().map(to_string).as_deref() != Some("*")
                {
                    options.insert(option, values.clone());
                }
            }
            if let Some(title) = config
                .at(&["appearance", "browserTitle"])
                .filter(|v| v.to_bool())
            {
                options.insert("title", title.clone());
            }
            let popup: Array = [
                ("renderType", Value::from("linkPopup")),
                ("options", Value::Array(options)),
            ]
            .into_iter()
            .collect();
            data.set(
                &[
                    "parameterArray",
                    "fieldConf",
                    "config",
                    "fieldControl",
                    "linkPopup",
                ],
                popup,
            );
        }
        let control = self.element_control(&data, Array::new(), &mut result)?;
        let explanation = self.link_explanation(&data, &to_string(&value))?;
        let has_explanation = !explanation.text.is_empty();
        if has_explanation {
            attributes.set("hidden", "hidden");
        }
        let explanation_text = htmlspecialchars(&explanation.text);
        let toggle_title = self.sl(
            "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:buttons.toggleLinkExplanation",
        )?;
        let mut expansion = vec![
            format!("<div class=\"form-control-wrap\" style=\"max-width: {width}px\">"),
            "<div class=\"form-wizards-wrap\">".into(),
            "<div class=\"form-wizards-item-element\">".into(),
            "<div class=\"input-group t3js-form-field-link\">".into(),
            format!(
                "<span class=\"t3js-form-field-link-icon input-group-text\">{}</span>",
                explanation.icon
            ),
            format!(
                "<input class=\"form-control form-control-explanation t3js-form-field-link-explanation\" title=\"{explanation_text}\" value=\"{explanation_text}\" readonly{}>",
                if has_explanation { "" } else { " hidden" }
            ),
            format!("<input type=\"text\" {} />", attributes.implode()),
            format!(
                "<input type=\"hidden\" name=\"{name}\" value=\"{}\" />",
                htmlspecialchars(&to_string(&value))
            ),
            format!(
                "<button class=\"btn btn-default t3js-form-field-link-explanation-toggle\" type=\"button\" title=\"{}\"{}>",
                htmlspecialchars(&toggle_title),
                if has_explanation { "" } else { " disabled" }
            ),
            self.icon_html("actions-version-workspaces-preview-link")?,
            "</button>".into(),
            "</div>".into(),
            "</div>".into(),
        ];
        if !value_picker.is_empty() || !control.is_empty() {
            expansion.extend([
                "<div class=\"form-wizards-item-aside form-wizards-item-aside--field-control\">"
                    .to_string(),
                "<div class=\"input-group\">".into(),
                value_picker.join("\n"),
                control,
                "</div>".into(),
                "</div>".into(),
            ]);
        }
        if !wizard.is_empty() || !explanation.attributes.is_empty() {
            expansion.extend([
                "<div class=\"form-wizards-item-bottom\">".to_string(),
                explanation.attributes,
                wizard,
                "</div>".into(),
            ]);
        }
        expansion.extend(["</div>".to_string(), "</div>".into()]);
        let full = self.null_checkbox_wrap(
            &data,
            value.is_null(),
            expansion.join("\n"),
            |shortened| {
                format!(
                    "<div class=\"form-control-wrap\" style=\"max-width:{width}px\">\n<input type=\"text\" class=\"form-control\" disabled=\"disabled\" value=\"{}\" />\n</div>",
                    htmlspecialchars(shortened)
                )
            },
            false,
        )?;
        result.html = format!(
            "{label}\n            <typo3-formengine-element-link class=\"formengine-field-item t3js-formengine-field-item\" recordFieldId=\"{}\">\n                {information}\n                {full}\n            </typo3-formengine-element-link>",
            htmlspecialchars(&id)
        );
        result.module(module("@typo3/backend/form-engine/element/link-element.js"));
        Ok(result)
    }

    /// `LinkElement::getLinkExplanation()`.
    fn link_explanation(&self, data: &FormData, value: &str) -> Result<LinkExplanation, Error> {
        let mut explanation = LinkExplanation::default();
        if value.is_empty() {
            return Ok(explanation);
        }
        let parts = typo3_fluid_typo3::link::decode_typolink(value);
        let link_service = crate::data_handler::rte_environment(self.shell)?.link_service;
        let link = match link_service.resolve(parts["url"].as_bytes()) {
            Ok(link) => link,
            Err(typo3_html::Error::Exception { class, .. })
                if [
                    typo3_resource::class::FILE_DOES_NOT_EXIST,
                    typo3_resource::class::FOLDER_DOES_NOT_EXIST,
                    typo3_resource::class::INVALID_PATH,
                    typo3_html::link_service::UNKNOWN_LINK_HANDLER_EXCEPTION,
                ]
                .contains(&class.as_str()) =>
            {
                return Ok(explanation);
            }
            Err(error) => return Err(super::super::rich_text::html_error(error)),
        };
        let mut attributes = Vec::new();
        for (name, value) in &parts {
            if name == "url" || value.is_empty() || value == "0" {
                continue;
            }
            let label = match name.as_str() {
                "class" => self.sl("backend.browse_links:class")?,
                "title" => self.sl("backend.browse_links:title")?,
                "additionalParams" => self.sl("backend.browse_links:params")?,
                "rel" => self.sl("backend.browse_links:linkRelationship")?,
                name => name.to_string(),
            };
            attributes.push(format!(
                "<span><strong>{}: </strong> {}</span>",
                htmlspecialchars(&label),
                htmlspecialchars(value)
            ));
        }
        if !attributes.is_empty() {
            explanation.attributes = format!(
                "
                <div class=\"callout callout-info mt-3 mb-0\">
                    <div class=\"callout-content\">
                        <div class=\"callout-body\">
                            {}
                        </div>
                    </div>
                </div>
            ",
                attributes.join(" - ")
            );
        }
        let text = |name: &str| {
            link.get(&Key::from(name))
                .map(to_string)
                .unwrap_or_default()
        };
        let utility = self.shell.utility();
        let clause = utility.page_perms_clause(typo3_authentication::Permission::PAGE_SHOW);
        let record_icon = |table: &str, record: &Array| {
            self.shell
                .scope
                .backend
                .icon_factory
                .get_icon_for_record(table, record, IconSize::Small)
                .and_then(|icon| icon.render(None))
                .map_err(fluid_error)
        };
        match text("type").as_str() {
            "page" => {
                let page_id = link.get(&Key::from("pageuid")).map_or(0, to_int);
                let page = record::read_page_access(&utility, page_id, &clause)?
                    .filter(|page| page.get(&Key::from("uid")).is_some_and(Value::to_bool));
                if let Some(page) = page {
                    let uid = string_of(&page, "uid");
                    let mut fragment = String::new();
                    if let Some(target) = link.get(&Key::from("fragment")).filter(|v| !v.is_null())
                    {
                        let element = record::get_record(
                            &utility,
                            "tt_content",
                            target,
                            "*",
                            &format!("pid={uid}"),
                            true,
                        )?;
                        let title = match element {
                            Some(element) => record::get_record_title(
                                &utility,
                                "tt_content",
                                &element,
                                false,
                                false,
                            )?,
                            None => String::new(),
                        };
                        fragment = if title.is_empty() || title == "0" {
                            format!(" #{}", to_string(target))
                        } else {
                            format!(" #{title}")
                        };
                    }
                    explanation.text =
                        format!("{}[{uid}]{fragment}", string_of(&page, "_thePathFull"));
                    explanation.icon = record_icon("pages", &page)?;
                }
            }
            "email" => {
                explanation.text = text("email");
                explanation.icon = self.icon_html("content-elements-mailform")?;
            }
            "url" => {
                explanation.text = text("url");
                explanation.icon = self.icon_html("apps-pagetree-page-shortcut-external")?;
            }
            kind @ ("file" | "folder") => {
                if let Some(Value::Array(resource)) = link.get(&Key::from(kind)) {
                    self.explain_resource(kind, resource, &mut explanation)?;
                }
            }
            "record" => {
                let table = data
                    .at(&[
                        "pageTsConfig",
                        "TCEMAIN.",
                        "linkHandler.",
                        &format!("{}.", text("identifier")),
                        "configuration.",
                        "table",
                    ])
                    .map(to_string)
                    .unwrap_or_default();
                let uid = link.get(&Key::from("uid")).cloned().unwrap_or(Value::Null);
                let record = record::get_record(&utility, &table, &uid, "*", "", true)?;
                let accessible = match &record {
                    Some(record) => {
                        let page_id = record.get(&Key::from("pid")).map_or(0, to_int);
                        record::read_page_access(&utility, page_id, &clause)?.is_some()
                            && self.user(|user| user.check("tables_select", &table))
                    }
                    None => false,
                };
                match record.filter(|_| accessible) {
                    Some(record) => {
                        let title =
                            record::get_record_title(&utility, &table, &record, false, true)?;
                        let table_title = utility
                            .schema(&table)
                            .map(|schema| schema.title())
                            .unwrap_or_default();
                        explanation.text =
                            format!("{title} [{}:{}]", self.sl(&table_title)?, to_int(&uid));
                        explanation.icon = record_icon(&table, &record)?;
                    }
                    None => {
                        explanation.text = to_string(&uid);
                        explanation.icon = self
                            .shell
                            .scope
                            .backend
                            .icon_factory
                            .get_icon(
                                &format!("tcarecords-{table}-default"),
                                IconSize::Small,
                                Some("overlay-missing"),
                                None,
                            )
                            .and_then(|icon| icon.render(None))
                            .map_err(fluid_error)?;
                    }
                }
            }
            "telephone" => {
                let telephone = text("telephone");
                if !telephone.is_empty() && telephone != "0" {
                    explanation.text = telephone;
                    explanation.icon = self.icon_html("actions-device-mobile")?;
                }
            }
            "unknown" => {
                if matches!(link.get(&Key::from("file")), Some(Value::Array(_))) {
                    return Err(Error::unsupported("unknown links with files"));
                }
                explanation.text = match text("file") {
                    file if file.is_empty() => text("url"),
                    file => file,
                };
                explanation.icon = self.icon_html("actions-link")?;
            }
            kind => explanation.text = format!("not implemented type {kind}"),
        }
        Ok(explanation)
    }

    /// The public URL and icon of a linked file or folder the user may read.
    fn explain_resource(
        &self,
        kind: &str,
        resource: &Array,
        explanation: &mut LinkExplanation,
    ) -> Result<(), Error> {
        let backend_fal = crate::fal::fal(self.shell)?;
        let fal = &backend_fal.fal;
        let (url, icon) = if kind == "file" {
            let uid = resource.get(&Key::from("uid")).map_or(0, to_int);
            if uid <= 0 {
                return Err(Error::unsupported("links to files that are not indexed"));
            }
            let file =
                typo3_resource::factory::get_file_object(fal, uid, None).map_err(fal_error)?;
            if !file
                .check_action_permission(fal, "read")
                .map_err(fal_error)?
                || file.storage().uid() == 0
            {
                return Ok(());
            }
            let icon = self
                .shell
                .scope
                .backend
                .icon_factory
                .get_icon_for_file_extension(&file.extension(), IconSize::Small, None)
                .and_then(|icon| icon.render(None))
                .map_err(fluid_error)?;
            (file.public_url(fal).map_err(fal_error)?, icon)
        } else {
            let identifier = format!(
                "{}:{}",
                string_of(resource, "storage"),
                string_of(resource, "identifier")
            );
            let folder = typo3_resource::factory::get_folder_object_from_combined_identifier(
                fal,
                &identifier,
            )
            .map_err(fal_error)?;
            if !folder
                .check_action_permission(fal, "read")
                .map_err(fal_error)?
                || folder.storage().uid() == 0
            {
                return Ok(());
            }
            (
                folder.public_url(fal).map_err(fal_error)?,
                self.icon_html("apps-filetree-folder-default")?,
            )
        };
        explanation.text = url.unwrap_or_default();
        explanation.icon = icon;
        Ok(())
    }

    /// `LinkElement::resolveAllowedTypes()`: "record" stands for the record link handlers of the
    /// page TSconfig.
    fn resolve_allowed_link_types(&self, data: &FormData, types: &Array) -> Array {
        let unique = |types: &Array| -> Array {
            let mut seen: Vec<String> = Vec::new();
            let mut out = Array::new();
            for (key, value) in types.iter() {
                let value_string = to_string(value);
                if !seen.contains(&value_string) {
                    seen.push(value_string);
                    out.insert(key.clone(), value.clone());
                }
            }
            out
        };
        let mut types = unique(types);
        let record = types
            .iter()
            .find(|(_, value)| matches!(value, Value::String(s) if s == b"record"))
            .map(|(key, _)| key.clone());
        if let Some(position) = record {
            types.remove(&position);
            let mut merged: Array = types.values().cloned().collect();
            if let Some(Value::Array(handlers)) =
                data.at(&["pageTsConfig", "TCEMAIN.", "linkHandler."])
            {
                for (identifier, handler) in handlers.iter() {
                    if let Value::Array(handler) = handler
                        && config_string(handler, &["handler"])
                            == "TYPO3\\CMS\\Backend\\LinkHandler\\RecordLinkHandler"
                    {
                        merged.push(Value::from(
                            crate::form_engine::key_string(identifier).trim_matches('.'),
                        ));
                    }
                }
            }
            types = merged;
        }
        unique(&types)
    }

    /// `NumberElement`; the value slider is not ported.
    pub(in super::super) fn number_element(&self, data: &FormData) -> Result<NodeResult, Error> {
        let table = data.table();
        let field = data.string(&["fieldName"]);
        let config = config_of(data);
        let format = config
            .get(&Key::from("format"))
            .filter(|v| !v.is_null())
            .map(to_string)
            .unwrap_or_else(|| "integer".into());
        if format != "integer" && format != "decimal" {
            return Err(Error::exception(
                "UnexpectedValueException",
                1649124682,
                format!(
                    "Format \"{format}\" for field \"{field}\" in table \"{table}\" is not valid. Must be either empty or set to one of: \"integer\", \"decimal\"."
                ),
            ));
        }
        let value = data
            .at(&["parameterArray", "itemFormElValue"])
            .cloned()
            .unwrap_or(Value::Null);
        let width = width_of(&config, 30);
        let id = unique_id("formengine-input-");
        let name = item_name(data);
        let label = self.render_label(data, &id)?;
        let mut result = NodeResult::default();
        let information = self.element_information(data, Array::new(), &mut result)?;
        if config
            .get(&Key::from("readOnly"))
            .is_some_and(Value::to_bool)
        {
            result.html = [
                label,
                "<div class=\"formengine-field-item t3js-formengine-field-item\">".into(),
                information,
                "<div class=\"form-wizards-wrap\">".into(),
                "<div class=\"form-wizards-item-element\">".into(),
                format!("<div class=\"form-control-wrap\" style=\"max-width: {width}px\">"),
                format!(
                    "<input class=\"form-control\" id=\"{}\" name=\"{}\" value=\"{}\" type=\"text\" disabled>",
                    htmlspecialchars(&id),
                    htmlspecialchars(&name),
                    htmlspecialchars(&to_string(&value))
                ),
                "</div>".into(),
                "</div>".into(),
                "</div>".into(),
                "</div>".into(),
            ]
            .join("\n");
            return Ok(result);
        }
        let mut eval_list = vec![format.clone()];
        if config
            .get(&Key::from("nullable"))
            .is_some_and(Value::to_bool)
        {
            eval_list.push("null".into());
        }
        let mut params = Array::new();
        params.insert("field", name.as_str());
        params.insert("evalList", eval_list.join(","));
        let mut attributes = Attributes::default();
        attributes.set("value", "");
        attributes.set("id", id.as_str());
        attributes.set(
            "data-formengine-validation-rules",
            validation_data(&config, self.timezone_offset()),
        );
        attributes.set("data-formengine-input-params", json(&Value::Array(params)));
        attributes.set("data-formengine-input-name", name.as_str());
        if config
            .get(&Key::from("placeholder"))
            .is_some_and(Value::to_bool)
        {
            attributes.set(
                "placeholder",
                config_string(&config, &["placeholder"]).trim(),
            );
        }
        if let Some(autocomplete) = config
            .get(&Key::from("autocomplete"))
            .filter(|v| !v.is_null())
        {
            attributes.set(
                "autocomplete",
                if autocomplete.to_bool() {
                    "on".to_string()
                } else {
                    format!("new-{field}")
                },
            );
        }
        if matches!(config.get(&Key::from("slider")), Some(Value::Array(_))) {
            return Err(Error::unsupported("the value slider of number fields"));
        }
        let control = self.element_control(data, Array::new(), &mut result)?;
        let wizard = self.element_wizard(data, standard_wizards(), &mut result)?;
        let float_string = |value: &Value| {
            let float =
                typo3_php::operators::to_float(value, &mut typo3_php::Warnings(&mut Vec::new()));
            typo3_php::php::float_to_string(float)
        };
        if let Some(lower) = config.at(&["range", "lower"]).filter(|v| !v.is_null()) {
            attributes.set("min", float_string(lower));
        }
        if let Some(upper) = config.at(&["range", "upper"]).filter(|v| !v.is_null()) {
            attributes.set("max", float_string(upper));
        }
        if format == "decimal" {
            attributes.set("step", "0.01");
        }
        let mut main = vec![
            format!("<div class=\"form-control-wrap\" style=\"max-width: {width}px\">"),
            "<div class=\"form-wizards-wrap\">".into(),
            "<div class=\"form-wizards-item-element\">".into(),
        ];
        if let Some(Value::Array(items)) = config.at(&["valuePicker", "items"]) {
            attributes.set("class", "form-control");
            main.push("<typo3-backend-combobox>".into());
            main.push(format!(
                "<input type=\"number\" {} />",
                attributes.implode()
            ));
            for item in items.values() {
                let item = match item {
                    Value::Array(item) => item.clone(),
                    _ => Array::new(),
                };
                main.push(format!(
                    "<typo3-backend-combobox-choice value=\"{}\">{}</typo3-backend-combobox-choice>",
                    htmlspecialchars(&config_string(&item, &["value"])),
                    htmlspecialchars(&self.sl(&config_string(&item, &["label"]))?)
                ));
            }
            main.push("</typo3-backend-combobox>".into());
            result.module(module("@typo3/backend/element/combobox-element.js"));
        } else {
            attributes.set(
                "class",
                "form-control form-control-clearable t3js-clearable",
            );
            main.push(format!(
                "<input type=\"number\" {} />",
                attributes.implode()
            ));
        }
        main.push(format!(
            "<input type=\"hidden\" name=\"{name}\" value=\"{}\" />",
            htmlspecialchars(&to_string(&value))
        ));
        main.push("</div>".into());
        if !control.is_empty() {
            main.push(
                "<div class=\"form-wizards-item-aside form-wizards-item-aside--field-control\">"
                    .into(),
            );
            main.push(String::new());
            main.push(format!("<div class=\"btn-group\">{control}</div>"));
            main.push("</div>".into());
        }
        if !wizard.is_empty() {
            main.push("<div class=\"form-wizards-item-bottom\">".into());
            main.push(wizard);
            main.push("</div>".into());
        }
        main.push("</div>".into());
        main.push("</div>".into());
        let full = self.null_checkbox_wrap(
            data,
            value.is_null(),
            main.join("\n"),
            |shortened| {
                format!(
                    "<div class=\"form-control-wrap\" style=\"max-width:{width}px\">\n<input type=\"text\" class=\"form-control\" disabled=\"disabled\" value=\"{}\" />\n</div>",
                    htmlspecialchars(shortened)
                )
            },
            true,
        )?;
        result.html = format!(
            "{label}\n            <div class=\"formengine-field-item t3js-formengine-field-item\">\n                {information}{full}\n            </div>"
        );
        Ok(result)
    }
}

/// An attribute value of `implodeAttributes()`: booleans and numbers as PHP casts them.
fn attribute_value(value: &Value) -> String {
    to_string(value)
}

/// The human readable form of a link: its text, the icon markup and the markup of the other
/// typolink parts.
#[derive(Default)]
struct LinkExplanation {
    text: String,
    icon: String,
    attributes: String,
}
