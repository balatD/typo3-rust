//! The elements of the field types with values of their own: `ColorElement`, `PasswordElement`,
//! `UuidElement` and `JsonElement`.

use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use super::super::{
    Attributes, NodeResult, config_string, force_integer_in_range, form_max_width, json,
    json_attribute, module, validation_data,
};
use super::input::{config_of, item_name, main_field, read_only_input, width_of};
use super::standard_wizards;
use crate::Error;
use crate::form_engine::data::trim_explode;
use crate::form_engine::{
    FormData, FormEngine, array_of, filled, key_string, string_of, unique_id,
};
use crate::php::{htmlspecialchars, to_string};

const PASSWORD_POLICY: &str =
    "LLL:EXT:core/Resources/Private/Language/locallang_password_policy.xlf:";

fn item_value(data: &FormData) -> Value {
    data.at(&["parameterArray", "itemFormElValue"])
        .cloned()
        .unwrap_or(Value::Null)
}

/// The placeholder field of nullable fields with `useOrOverridePlaceholder`.
fn placeholder_field(width: i64, shortened: &str) -> String {
    format!(
        "<div class=\"form-control-wrap\" style=\"max-width:{width}px\">\n<input type=\"text\" class=\"form-control\" disabled=\"disabled\" value=\"{}\" />\n</div>",
        htmlspecialchars(shortened)
    )
}

/// `getObfuscatedSecretValue()`.
fn obfuscated(value: &Value) -> &'static str {
    if to_string(value).is_empty() {
        ""
    } else {
        "*********"
    }
}

/// `GeneralUtility::implodeAttributes($attributes, true, true)`: empty values are kept.
fn implode_with_blank(attributes: &[(&str, String)]) -> String {
    attributes
        .iter()
        .map(|(name, value)| format!("{}=\"{}\"", name.to_lowercase(), htmlspecialchars(value)))
        .collect::<Vec<_>>()
        .join(" ")
}

impl FormEngine<'_, '_, '_> {
    /// The attributes color and password inputs have in common, with their evaluations.
    fn typed_input_attributes(
        &self,
        config: &Array,
        id: &str,
        name: &str,
        mut eval_list: Vec<&str>,
        extra: &[(&str, &str)],
    ) -> Attributes {
        if filled(config, "nullable") {
            eval_list.push("null");
        }
        let mut params = Array::new();
        params.insert("field", name);
        params.insert("evalList", eval_list.join(","));
        let mut attributes = Attributes::default();
        attributes.set("value", "");
        attributes.set("id", id);
        for (attribute, value) in extra {
            attributes.set(attribute, *value);
        }
        attributes.set(
            "data-formengine-validation-rules",
            validation_data(config, self.timezone_offset()),
        );
        attributes.set("data-formengine-input-params", json(&Value::Array(params)));
        attributes.set("data-formengine-input-name", name);
        if filled(config, "placeholder") {
            attributes.set("placeholder", string_of(config, "placeholder").trim());
        }
        attributes
    }

    /// `ColorElement`.
    pub(in super::super) fn color_element(&self, data: &FormData) -> Result<NodeResult, Error> {
        let config = config_of(data);
        let value = item_value(data);
        let value_string = to_string(&value);
        let width = width_of(&config, 30);
        let id = unique_id("formengine-input-");
        let name = item_name(data);
        let label = self.render_label(data, &id)?;
        let mut result = NodeResult::default();
        let information = self.element_information(data, Array::new(), &mut result)?;
        if filled(&config, "readOnly") {
            result.html = read_only_input(label, information, width, &id, &name, &value_string)
                .replacen("<input ", "<typo3-backend-color-picker>\n<input ", 1)
                .replacen(" disabled>", " disabled>\n</typo3-backend-color-picker>", 1);
            return Ok(result);
        }
        let opacity = filled(&config, "opacity");
        let attributes = self.typed_input_attributes(
            &config,
            &id,
            &name,
            vec!["trim"],
            &[
                ("class", "form-control"),
                ("maxlength", if opacity { "9" } else { "7" }),
            ],
        );
        let wizard = self.element_wizard(data, standard_wizards(), &mut result)?;
        let control = self.element_control(data, Array::new(), &mut result)?;
        let mut picker = Attributes::default();
        picker.set(
            "swatches",
            json(&Value::Array(self.color_swatches(data, &config)?)),
        );
        picker.set("color", htmlspecialchars(&value_string));
        if opacity {
            picker.set("opacity", "true");
        }
        let mut main = vec![
            format!("<div class=\"form-control-wrap\" style=\"max-width: {width}px\">"),
            "<div class=\"form-wizards-wrap\">".into(),
            "<div class=\"form-wizards-item-element\">".into(),
            format!("<typo3-backend-color-picker {}>", picker.implode()),
            format!("<input type=\"text\" {} />", attributes.implode()),
            format!(
                "<input type=\"hidden\" name=\"{name}\" value=\"{}\" />",
                htmlspecialchars(&value_string)
            ),
            "</typo3-backend-color-picker>".into(),
            "</div>".into(),
            "<div class=\"form-wizards-item-aside form-wizards-item-aside--field-control\">".into(),
            "<div class=\"btn-group\">".into(),
            control,
            "</div>".into(),
            "</div>".into(),
        ];
        if !wizard.is_empty() {
            main.push("<div class=\"form-wizards-item-bottom\">".into());
            main.push(wizard);
            main.push("</div>".into());
        }
        main.extend(["</div>".to_string(), "</div>".into()]);
        let full = self.null_checkbox_wrap(
            data,
            value.is_null(),
            main.join("\n"),
            |shortened| placeholder_field(width, shortened),
            false,
        )?;
        result.html = format!(
            "{label}\n            <typo3-formengine-element-color recordfieldid=\"{id}\">\n                <div class=\"formengine-field-item t3js-formengine-field-item\">\n                    {information}{full}\n                </div>\n            </typo3-formengine-element-color>"
        );
        result.module(module(
            "@typo3/backend/form-engine/element/color-element.js",
        ));
        Ok(result)
    }

    /// The colors of the page TSconfig palette and the value picker with their labels.
    fn color_swatches(&self, data: &FormData, config: &Array) -> Result<Array, Error> {
        let swatch = |definition: &Array| -> Result<Array, Error> {
            let color = string_of(definition, "value");
            let mut label = string_of(definition, "label");
            if !label.is_empty() {
                label = self.sl(&label)?;
            }
            let mut swatch = Array::new();
            swatch.insert("color", color.as_str());
            swatch.insert(
                "label",
                if label.is_empty() {
                    color
                } else {
                    format!("{label} ({color})")
                },
            );
            Ok(swatch)
        };
        let mut colors = Vec::new();
        for (identifier, definition) in data
            .array(&["pageTsConfig", "colorPalettes.", "colors."])
            .iter()
        {
            if let Value::Array(definition) = definition
                && !string_of(definition, "value").trim().is_empty()
            {
                colors.push((key_string(identifier), swatch(definition)?));
            }
        }
        let table = format!("{}.", data.table());
        let field = format!("{}.", data.string(&["fieldName"]));
        let palette = [
            &["pageTsConfig", "TCEFORM.", &table, &field, "colorPalette"][..],
            &["pageTsConfig", "TCEFORM.", &table, "colorPalette"],
            &["pageTsConfig", "TCEFORM.", "colorPalette"],
        ]
        .into_iter()
        .find_map(|path| data.at(path).filter(|v| !v.is_null()));
        if let Some(palette) = palette {
            let identifiers = trim_explode(
                ",",
                &data.string(&[
                    "pageTsConfig",
                    "colorPalettes.",
                    "palettes.",
                    &to_string(palette),
                ]),
                true,
            );
            let mut selected: Vec<(String, Array)> = Vec::new();
            for identifier in identifiers {
                let identifier = format!("{identifier}.");
                if let Some(color) = colors.iter().find(|(name, _)| *name == identifier)
                    && !selected.iter().any(|(name, _)| *name == identifier)
                {
                    selected.push(color.clone());
                }
            }
            colors = selected;
        }
        let mut swatches: Array = colors
            .into_iter()
            .map(|(_, swatch)| Value::Array(swatch))
            .collect();
        if let Some(Value::Array(items)) = config.at(&["valuePicker", "items"]) {
            for item in items.values() {
                if let Value::Array(item) = item {
                    swatches.push(swatch(item)?);
                }
            }
        }
        Ok(swatches)
    }

    /// `PasswordElement`.
    pub(in super::super) fn password_element(&self, data: &FormData) -> Result<NodeResult, Error> {
        let config = config_of(data);
        let value = item_value(data);
        let width = width_of(&config, 30);
        let id = unique_id("formengine-input-");
        let name = item_name(data);
        let label = self.render_label(data, &id)?;
        let mut result = NodeResult::default();
        let information = self.element_information(data, Array::new(), &mut result)?;
        if filled(&config, "readOnly") {
            result.html =
                read_only_input(label, information, width, &id, &name, obfuscated(&value));
            return Ok(result);
        }
        let mut attributes = self.typed_input_attributes(
            &config,
            &id,
            &name,
            vec!["trim", "password"],
            &[
                ("spellcheck", "false"),
                (
                    "class",
                    "form-control form-control-clearable t3js-clearable",
                ),
            ],
        );
        attributes.set(
            "autocomplete",
            if filled(&config, "autocomplete") {
                "current-password"
            } else {
                "new-password"
            },
        );
        let control = self.element_control(data, Array::new(), &mut result)?;
        let wizard = self.element_wizard(data, standard_wizards(), &mut result)?;
        let main = main_field(
            Some(width),
            vec![
                format!("<input type=\"password\" {} />", attributes.implode()),
                format!(
                    "<input type=\"hidden\" disabled data-enable-on-modification=\"true\" name=\"{name}\" value=\"{}\" />",
                    obfuscated(&value)
                ),
            ],
            &[control],
            &wizard,
        );
        let full = self.null_checkbox_wrap(
            data,
            value.is_null(),
            main,
            |shortened| placeholder_field(width, shortened),
            true,
        )?;
        let mut element = Attributes::default();
        element.set("class", "formengine-field-item t3js-formengine-field-item");
        element.set("recordFieldId", id.as_str());
        let mut policy_info = String::new();
        if filled(&config, "passwordPolicy") {
            let policy = string_of(&config, "passwordPolicy");
            policy_info = self.password_policy_requirements(&policy, &id)?;
            element.set("passwordPolicy", policy);
        }
        result.html = format!(
            "{label}\n            <typo3-formengine-element-password {}>\n                {information}\n                {full}\n                {policy_info}\n            </typo3-formengine-element-password>",
            element.implode()
        );
        result.module(module(
            "@typo3/backend/form-engine/element/password-element.js",
        ));
        Ok(result)
    }

    /// `renderPasswordPolicyRequirements()` with the requirements the validators of the policy
    /// have for new users.
    fn password_policy_requirements(&self, policy: &str, id: &str) -> Result<String, Error> {
        let validators = match self.sys(&["passwordPolicies", policy, "validators"]) {
            Some(Value::Array(validators)) => validators.clone(),
            _ => Array::new(),
        };
        let mut requirements = Vec::new();
        for (class, settings) in validators.iter() {
            let settings = match settings {
                Value::Array(settings) => settings.clone(),
                _ => Array::new(),
            };
            if array_of(&settings, "excludeActions")
                .values()
                .any(|action| to_string(action) == "newUserPassword")
            {
                continue;
            }
            match key_string(class).as_str() {
                "TYPO3\\CMS\\Core\\PasswordPolicy\\Validator\\CorePasswordValidator" => {
                    let options = array_of(&settings, "options");
                    let length = options
                        .get(&Key::from("minimumLength"))
                        .cloned()
                        .unwrap_or(Value::Int(8));
                    requirements.push((
                        "corePasswordValidator.minimumLength".to_string(),
                        crate::form_engine::sprintf(
                            &self.sl(&format!("{PASSWORD_POLICY}requirement.minimumLength"))?,
                            &[length],
                        ),
                    ));
                    for requirement in [
                        "upperCaseCharacterRequired",
                        "lowerCaseCharacterRequired",
                        "digitCharacterRequired",
                        "specialCharacterRequired",
                    ] {
                        if filled(&options, requirement) {
                            requirements.push((
                                format!("corePasswordValidator.{requirement}"),
                                self.sl(&format!("{PASSWORD_POLICY}requirement.{requirement}"))?,
                            ));
                        }
                    }
                }
                "TYPO3\\CMS\\Core\\PasswordPolicy\\Validator\\NotCurrentPasswordValidator" => {
                    requirements.push((
                        "notCurrentPasswordValidator.notCurrentPassword".to_string(),
                        self.sl(&format!("{PASSWORD_POLICY}requirement.notCurrentPassword"))?,
                    ));
                }
                class => {
                    return Err(Error::unsupported(format!(
                        "the password validator {class}"
                    )));
                }
            }
        }
        if requirements.is_empty() {
            return Ok(String::new());
        }
        let items: Vec<String> = requirements
            .iter()
            .map(|(name, text)| format!("<li data-id=\"{id}-{name}\">{text}</li>"))
            .collect();
        Ok([
            format!(
                "<div id=\"password-policy-info-{id}\" class=\"mt-2 callout callout-secondary hidden\">"
            ),
            "  <div class=\"callout-content\">".into(),
            format!(
                "    <div class=\"callout-title\">{}</div>",
                htmlspecialchars(
                    &self.sl(&format!("{PASSWORD_POLICY}passwordRequirements.description"))?
                )
            ),
            "    <div class=\"callout-body\">".into(),
            "      <ul>".into(),
            items.join("\n"),
            "      </ul>".into(),
            "    </div>".into(),
            "  </div>".into(),
            "</div>".into(),
        ]
        .join("\n"))
    }

    /// `UuidElement`.
    pub(in super::super) fn uuid_element(&self, data: &FormData) -> Result<NodeResult, Error> {
        let mut config = config_of(data);
        let value = htmlspecialchars(&to_string(&item_value(data)));
        let name = item_name(data);
        let id = unique_id("formengine-uuid-");
        if config
            .get(&Key::from("required"))
            .is_none_or(Value::is_null)
        {
            config.insert("required", true);
        }
        if filled(&config, "required") && !typo3_datahandler::is_uuid(&value) {
            return Err(Error::exception(
                "RuntimeException",
                1678895476,
                format!(
                    "Field \"{}\" in table \"{}\" of type \"uuid\" defines the field to be required but does not contain a valid uuid. Make sure to properly generate a valid uuid value.",
                    data.string(&["fieldName"]),
                    data.table()
                ),
            ));
        }
        let width = width_of(&config, 30);
        let mut attributes = Attributes::default();
        attributes.set("id", id.as_str());
        attributes.set("name", name.as_str());
        attributes.set("type", "text");
        attributes.set("readonly", "readonly");
        attributes.set("class", "form-control disabled");
        attributes.set("data-formengine-input-name", name.as_str());
        attributes.set(
            "data-formengine-validation-rules",
            validation_data(&config, self.timezone_offset()),
        );
        let mut element = format!(
            "\n            <input value=\"{value}\"\n                {}\n            />",
            attributes.implode()
        );
        let mut result = NodeResult::default();
        let information = self.element_information(data, Array::new(), &mut result)?;
        if !matches!(
            config.get(&Key::from("enableCopyToClipboard")),
            Some(Value::Bool(false))
        ) {
            let title = crate::form_engine::sprintf(
                &self.sl(
                    "LLL:EXT:backend/Resources/Private/Language/locallang_copytoclipboard.xlf:copyToClipboard.title",
                )?,
                &[Value::from("UUID")],
            );
            element = format!(
                "\n                <div class=\"input-group\">\n                    {element}\n                    <typo3-copy-to-clipboard\n                        class=\"btn btn-default\"\n                        title=\"{}\"\n                        text=\"{value}\"\n                    >\n                        {}\n                    </typo3-copy-to-clipboard>\n                </div>",
                htmlspecialchars(&title),
                self.icon_html("actions-clipboard")?
            );
            result.module(module("@typo3/backend/copy-to-clipboard.js"));
        }
        let control = self.element_control(data, Array::new(), &mut result)?;
        let mut html = vec![
            self.render_label(data, &id)?,
            "<div class=\"formengine-field-item t3js-formengine-field-item\">".into(),
            information,
            format!("<div class=\"form-control-wrap\" style=\"max-width: {width}px\">"),
            "<div class=\"form-wizards-wrap\">".into(),
            "<div class=\"form-wizards-item-element\">".into(),
            element,
            "</div>".into(),
        ];
        if !control.is_empty() {
            html.extend([
                "<div class=\"form-wizards-item-aside form-wizards-item-aside--field-control\">"
                    .into(),
                "<div class=\"btn-group\">".into(),
                control,
                "</div>".into(),
                "</div>".into(),
            ]);
        }
        html.extend(["</div>".to_string(), "</div>".into(), "</div>".into()]);
        result.html = html.join("\n");
        Ok(result)
    }

    /// `JsonElement`.
    pub(in super::super) fn json_element(&self, data: &FormData) -> Result<NodeResult, Error> {
        use typo3_php::format::{
            JSON_PRETTY_PRINT, JSON_UNESCAPED_SLASHES, JSON_UNESCAPED_UNICODE,
        };
        let config = config_of(data);
        let read_only = filled(&config, "readOnly");
        let placeholder = config_string(&config, &["placeholder"]).trim().to_string();
        let code_editor = config
            .get(&Key::from("enableCodeEditor"))
            .is_none_or(|v| v.is_null() || v.to_bool());
        let value = item_value(data);
        let value = if value.to_bool() {
            crate::shell::json(
                &value,
                JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRETTY_PRINT,
            )
        } else {
            String::new()
        };
        let wrap = match config.get(&Key::from("cols")).filter(|v| v.to_bool()) {
            Some(cols) => format!(
                "<div class=\"form-control-wrap\" style=\"max-width: {}px\">",
                form_max_width(force_integer_in_range(cols, 10, 50, 0))
            ),
            None => "<div class=\"form-control-wrap\">".into(),
        };
        let configured_rows = config
            .get(&Key::from("rows"))
            .filter(|v| v.to_bool())
            .cloned()
            .unwrap_or(Value::Int(5));
        let mut rows = force_integer_in_range(&configured_rows, 1, 20, 0);
        if value.len() > 80 {
            rows = rows.max(force_integer_in_range(
                &Value::Int((value.len() as f64 / 40.0).round() as i64),
                value.split('\n').count() as i64,
                20,
                0,
            ));
        }
        let id = unique_id("formengine-json-");
        let mut result = NodeResult::default();
        let information = self.element_information(data, Array::new(), &mut result)?;
        if read_only && !code_editor {
            result.html = [
                self.render_label(data, &id)?,
                "<div class=\"formengine-field-item t3js-formengine-field-item\">".into(),
                information,
                "<div class=\"form-wizards-wrap\">".into(),
                "<div class=\"form-wizards-item-element\">".into(),
                wrap,
                format!(
                    "<textarea class=\"form-control font-monospace\" id=\"{id}\" rows=\"{rows}\" disabled>"
                ),
                htmlspecialchars(&value),
                "</textarea>".into(),
                "</div>".into(),
                "</div>".into(),
                "</div>".into(),
                "</div>".into(),
            ]
            .join("\n");
            return Ok(result);
        }
        let mut attributes = vec![
            ("id", id.clone()),
            ("name", item_name(data)),
            ("wrap", "off".to_string()),
            ("rows", rows.to_string()),
            (
                "class",
                if code_editor {
                    "form-control font-monospace"
                } else {
                    "form-control font-monospace formengine-textarea t3js-enable-tab"
                }
                .to_string(),
            ),
            (
                "data-formengine-validation-rules",
                validation_data(&config, self.timezone_offset()),
            ),
        ];
        if read_only {
            attributes.push(("disabled", String::new()));
        }
        if !placeholder.is_empty() {
            attributes.push(("placeholder", placeholder.clone()));
        }
        let textarea = format!(
            "<textarea {}>{}</textarea>",
            implode_with_blank(&attributes),
            htmlspecialchars(&value)
        );
        let editor = if code_editor {
            let addons = self.register_code_editor_addons(&mut result);
            let modes = array_of(&self.shell.scope.backend.configuration.code_editor, "modes");
            let mode = match modes.get(&Key::from("json")) {
                Some(Value::Array(mode)) => mode.clone(),
                _ => {
                    return Err(Error::unsupported(
                        "a code editor without the mode for JSON",
                    ));
                }
            };
            let of_addons = |name: &str| -> Array {
                addons
                    .iter()
                    .filter_map(|addon| addon.get(&Key::from(name)))
                    .filter(|value| value.to_bool())
                    .cloned()
                    .collect()
            };
            let mut editor = vec![(
                "mode",
                json_attribute(mode.get(&Key::from("module")).unwrap_or(&Value::Null)),
            )];
            if read_only {
                editor.push(("readonly", String::new()));
            }
            if !placeholder.is_empty() {
                editor.push(("placeholder", placeholder));
            }
            for (attribute, name) in [("addons", "module"), ("keymaps", "keymap")] {
                let modules = of_addons(name);
                if !modules.is_empty() {
                    editor.push((attribute, json_attribute(&Value::Array(modules))));
                }
            }
            result.module(module(
                "@typo3/backend/code-editor/element/code-mirror-element.js",
            ));
            format!(
                "\n                <typo3-t3editor-codemirror {}>\n                    {textarea}\n                    <input type=\"hidden\" name=\"target\" value=\"0\" />\n                    <input type=\"hidden\" name=\"effectivePid\" value=\"{}\" />\n                </typo3-t3editor-codemirror>",
                implode_with_blank(&editor),
                data.int(&["effectivePid"])
            )
        } else {
            result.module(module("@typo3/backend/form-engine/element/json-element.js"));
            format!(
                "\n                <typo3-formengine-element-json recordFieldId=\"{id}\">\n                    {textarea}\n                </typo3-formengine-element-json>"
            )
        };
        let mut additional = Vec::new();
        if !read_only {
            let control = self.element_control(data, Array::new(), &mut result)?;
            if !control.is_empty() {
                additional.extend([
                    "<div class=\"form-wizards-item-aside form-wizards-item-aside--field-control\">"
                        .to_string(),
                    "<div class=\"btn-group\">".into(),
                    control,
                    "</div>".into(),
                    "</div>".into(),
                ]);
            }
            let wizard = self.element_wizard(data, standard_wizards(), &mut result)?;
            if !wizard.is_empty() {
                additional.extend([
                    "<div class=\"form-wizards-item-bottom\">".to_string(),
                    wizard,
                    "</div>".into(),
                ]);
            }
        }
        let html = [
            "<div class=\"formengine-field-item t3js-formengine-field-item\">".to_string(),
            information,
            wrap,
            "<div class=\"form-wizards-wrap\">".into(),
            "<div class=\"form-wizards-item-element\">".into(),
            editor,
            "</div>".into(),
            additional.join("\n"),
            "</div>".into(),
            "</div>".into(),
            "</div>".into(),
        ]
        .join("\n");
        result.html = self.wrap_with_fieldset_and_legend(data, &html)?;
        Ok(result)
    }
}
