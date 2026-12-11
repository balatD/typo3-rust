//! The elements of FormEngine and their field controls, wizards and information.

mod check;
mod controls;
mod group;
mod input;
mod wizards;

use typo3_php::{Array, Value};

use super::{NodeResult, form_max_width};
use crate::Error;
use crate::form_engine::{FormData, FormEngine};
use crate::php::htmlspecialchars;

/// `[renderType => ..., after => [...]]` entries of default expansions.
pub(crate) fn expansion(entries: &[(&str, &[&str], bool)]) -> Array {
    let mut result = Array::new();
    for (name, after, disabled) in entries {
        let mut entry = Array::new();
        entry.insert("renderType", *name);
        if *disabled {
            entry.insert("disabled", true);
        }
        if !after.is_empty() {
            entry.insert("after", crate::form_engine::list(after.iter().copied()));
        }
        result.insert(*name, entry);
    }
    result
}

/// The default field wizards of most elements.
pub(crate) fn standard_wizards() -> Array {
    expansion(&[
        ("localizationStateSelector", &[], false),
        (
            "otherLanguageContent",
            &["localizationStateSelector"],
            false,
        ),
        (
            "defaultLanguageDifferences",
            &["otherLanguageContent"],
            false,
        ),
    ])
}

/// What elements render around their main field.
pub(crate) struct Expansions {
    pub information: String,
    pub control: String,
    pub wizard: String,
}

impl FormEngine<'_, '_, '_> {
    /// `renderFieldInformation()` merged into the result, its HTML returned.
    pub(crate) fn element_information(
        &self,
        data: &FormData,
        defaults: Array,
        result: &mut NodeResult,
    ) -> Result<String, Error> {
        let information = self.render_expansion(data, "fieldInformation", defaults)?;
        let html = information.html.clone();
        result.merge(information, false);
        Ok(html)
    }

    /// `renderFieldControl()` merged into the result, its HTML returned.
    pub(crate) fn element_control(
        &self,
        data: &FormData,
        defaults: Array,
        result: &mut NodeResult,
    ) -> Result<String, Error> {
        let control = self.render_expansion(data, "fieldControl", defaults)?;
        let html = control.html.clone();
        result.merge(control, false);
        Ok(html)
    }

    /// `renderFieldWizard()` merged into the result, its HTML returned.
    pub(crate) fn element_wizard(
        &self,
        data: &FormData,
        defaults: Array,
        result: &mut NodeResult,
    ) -> Result<String, Error> {
        let wizard = self.render_expansion(data, "fieldWizard", defaults)?;
        let html = wizard.html.clone();
        result.merge(wizard, false);
        Ok(html)
    }

    /// `InputHiddenElement`.
    pub(super) fn input_hidden_element(&self, data: &FormData) -> Result<NodeResult, Error> {
        let mut result = NodeResult::default();
        result.html = format!(
            "<input type=\"hidden\" name=\"{}\" value=\"{}\" />",
            data.string(&["parameterArray", "itemFormElName"]),
            htmlspecialchars(&data.string(&["parameterArray", "itemFormElValue"]))
        );
        Ok(result)
    }

    /// `UnknownElement`.
    pub(super) fn unknown_element(
        &self,
        data: &FormData,
        render_type: &str,
    ) -> Result<NodeResult, Error> {
        let kind = data.string(&["parameterArray", "fieldConf", "config", "type"]);
        let mut result = NodeResult::default();
        let mut inner =
            format!("<div class=\"alert alert-warning\">Unknown type: <code>{kind}</code>");
        if !render_type.is_empty() && render_type != "0" {
            inner.push_str(&format!(", render type: <code>{render_type}</code>"));
        }
        inner.push_str("</div>");
        result.html = self.wrap_with_fieldset_and_legend(data, &inner)?;
        Ok(result)
    }

    /// `NoneElement` without formats.
    pub(super) fn none_element(&self, data: &FormData) -> Result<NodeResult, Error> {
        let config = data.array(&["parameterArray", "fieldConf", "config"]);
        if config
            .get(&typo3_php::Key::from("format"))
            .is_some_and(Value::to_bool)
        {
            return Err(Error::unsupported("formats of none fields"));
        }
        let size = config
            .get(&typo3_php::Key::from("size"))
            .cloned()
            .unwrap_or(Value::Int(30));
        let width = form_max_width(super::force_integer_in_range(&size, 5, 50, 0));
        let id = crate::form_engine::unique_id("formengine-textarea-");
        let mut result = NodeResult::default();
        let information = self.element_information(data, Array::new(), &mut result)?;
        result.html = [
            self.render_label(data, &id)?,
            "<div class=\"formengine-field-item t3js-formengine-field-item\">".into(),
            information,
            "<div class=\"form-wizards-wrap\">".into(),
            "<div class=\"form-wizards-item-element\">".into(),
            format!("<div class=\"form-control-wrap\" style=\"max-width: {width}px\">"),
            format!(
                "<input class=\"form-control\" id=\"{}\" value=\"{}\" type=\"text\" disabled>",
                htmlspecialchars(&id),
                htmlspecialchars(&data.string(&["parameterArray", "itemFormElValue"]))
            ),
            "</div>".into(),
            "</div>".into(),
            "</div>".into(),
            "</div>".into(),
        ]
        .join("\n");
        Ok(result)
    }

    /// The `nullable` handling of input-like elements: the null checkbox, with the placeholder
    /// variant of `useOrOverridePlaceholder`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn null_checkbox_wrap(
        &self,
        data: &FormData,
        value_is_null: bool,
        main_html: String,
        placeholder_field: impl FnOnce(&str) -> String,
        trim_placeholder: bool,
    ) -> Result<String, Error> {
        let config = data.array(&["parameterArray", "fieldConf", "config"]);
        let nullable = config
            .get(&typo3_php::Key::from("nullable"))
            .is_some_and(Value::to_bool);
        let mode = crate::form_engine::string_of(&config, "mode");
        if data.filled(&["flexFormDataStructureIdentifier"]) || !nullable {
            return Ok(main_html);
        }
        let table = data.table();
        let field = data.string(&["fieldName"]);
        let control = htmlspecialchars(&format!(
            "control[active][{table}][{}][{field}]",
            data.string(&["databaseRow", "uid"])
        ));
        let checked = if value_is_null {
            ""
        } else {
            " checked=\"checked\""
        };
        if mode != "useOrOverridePlaceholder" {
            return Ok([
                "<div class=\"t3-form-field-disable\"></div>".to_string(),
                "<div class=\"form-check t3-form-field-eval-null-checkbox\">".into(),
                format!("<input type=\"hidden\" name=\"{control}\" value=\"0\" />"),
                format!("<input type=\"checkbox\" class=\"form-check-input\" name=\"{control}\" id=\"{control}\" value=\"1\"{checked} />"),
                format!("<label class=\"form-check-label\" for=\"{control}\">"),
                self.sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.nullCheckbox")?,
                "</label>".into(),
                "</div>".into(),
                main_html,
            ]
            .join("\n"));
        }
        let mut placeholder = crate::form_engine::string_of(&config, "placeholder");
        if trim_placeholder {
            placeholder = placeholder.trim().to_string();
        }
        let mut shortened = placeholder.clone();
        let override_label = if !placeholder.is_empty() {
            shortened = typo3_backend_utility::php::fixed_lgd_cs(&placeholder, 20);
            let label = self.sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.placeholder.override")?;
            let argument = if placeholder != shortened {
                format!(
                    "<span title=\"{}\">{}</span>",
                    htmlspecialchars(&placeholder),
                    htmlspecialchars(&shortened)
                )
            } else {
                htmlspecialchars(&placeholder)
            };
            crate::form_engine::sprintf(&label, &[Value::from(argument)])
        } else {
            self.sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.placeholder.override_not_available")?
        };
        Ok([
            "<div class=\"form-check t3js-form-field-eval-null-placeholder-checkbox\">".to_string(),
            format!("<input type=\"hidden\" name=\"{control}\" value=\"0\" />"),
            format!("<input type=\"checkbox\" class=\"form-check-input\" name=\"{control}\" id=\"{control}\" value=\"1\"{checked} />"),
            format!("<label class=\"form-check-label\" for=\"{control}\">"),
            override_label,
            "</label>".into(),
            "</div>".into(),
            "<div class=\"t3js-formengine-placeholder-placeholder\">".into(),
            placeholder_field(&shortened),
            "</div>".into(),
            "<div class=\"t3js-formengine-placeholder-formfield\">".into(),
            main_html,
            "</div>".into(),
        ]
        .join("\n"))
    }
}

/// `GeneralUtility::renderTextarea($value, $attributes)`.
pub(crate) fn render_textarea(value: &str, attributes: &[(String, String)]) -> String {
    format!(
        "<textarea{}{}>{}{}</textarea>",
        if attributes.is_empty() { "" } else { " " },
        super::implode_attributes(attributes),
        if value.is_empty() { "" } else { "\n" },
        htmlspecialchars(value)
    )
}
