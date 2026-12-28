//! `FormFrontendController`: the plugin "Form".

use typo3_datahandler::flexform::{flex_array_to_xml, xml2array};
use typo3_extbase::Result;
use typo3_extbase::configuration::ConfigurationType;
use typo3_extbase::mvc::{ActionArguments, ActionContext, Controller, Forward, Response};
use typo3_extbase::reflection::{ClassSchema, Method};
use typo3_fluid_typo3::php::{php_empty, value_to_string};
use typo3_php::array::ArrayPath;
use typo3_php::serialize::serialize;
use typo3_php::{Array, Value};

use crate::array::{isset, matching, set_value_by_path, value_by_path};
use crate::{Forms, class};

pub(crate) struct FormFrontendController;

fn text(array: &Array, name: &str) -> Result<String> {
    let text = isset(array, name).map(value_to_string).transpose()?;
    Ok(text.unwrap_or_default())
}

impl FormFrontendController {
    fn render(&self, context: &mut ActionContext) -> Result<Response> {
        let mut definition = Array::new();
        let identifier = text(&context.settings, "persistenceIdentifier")?;
        if !php_empty(&identifier) {
            let extbase = &context.extbase;
            let content = extbase.configuration_manager().plugin_content();
            let record = content
                .map(|content| content.data.clone())
                .unwrap_or_default();
            let settings = extbase.configuration_manager().get_configuration(
                ConfigurationType::Settings,
                Some("form"),
                None,
            )?;
            let forms = Forms::new(extbase, None);
            let request = extbase.services().request();
            let persistence = forms.persistence();
            definition = persistence.load(&identifier, Some(&settings), Some(&request))?;
            definition.insert("persistenceIdentifier", identifier);
            override_by_flex_form(&mut definition, &forms, &context.settings, &record)?;
            let original = text(&definition, "identifier")?;
            let option = "renderingOptions._originalIdentifier";
            set_value_by_path(&mut definition, option, original.as_str().into())?;
            let uid = text(&record, "uid")?;
            definition.insert("identifier", format!("{original}-{uid}"));
        }
        context.assign("formConfiguration", definition)?;
        context.html_response(None)
    }
}

impl Controller for FormFrontendController {
    fn schema(&self) -> ClassSchema {
        ClassSchema::controller(class!("Controller\\FormFrontendController"))
            .method(Method::action("renderAction"))
            .method(Method::action("performAction"))
    }

    fn call_action(
        &self,
        method: &str,
        context: &mut ActionContext,
        _: &ActionArguments,
    ) -> Result<Response> {
        match method {
            "renderAction" => self.render(context),
            "performAction" => Ok(Response::forward(Forward::to("render"))),
            _ => context.unknown_action(method),
        }
    }
}

/// `overrideByFlexFormSettings()`: the options of finishers in the content element.
fn override_by_flex_form(
    definition: &mut Array,
    forms: &Forms,
    settings: &Array,
    record: &Array,
) -> Result<()> {
    let flex_form = match record.at(&["pi_flexform"]) {
        Some(Value::Array(flex_form)) => flex_form.clone(),
        Some(Value::String(xml)) if !xml.is_empty() => {
            match xml2array(&String::from_utf8_lossy(xml)) {
                Ok(flex_form) => flex_form,
                // The message of the parser.
                Err(_) => return Ok(()),
            }
        }
        _ => return Ok(()),
    };
    let Some(Value::Array(finishers)) = isset(definition, "finishers").cloned() else {
        return Ok(());
    };
    if flex_form.is_empty() {
        return Ok(());
    }
    let prototype_name = match isset(definition, "prototypeName") {
        Some(name) => value_to_string(name)?,
        None => "standard".into(),
    };
    let prototype = forms.prototype(&prototype_name)?;
    if !isset(settings, "overrideFinishers").is_some_and(Value::to_bool) {
        return Ok(());
    }
    let mut result = finishers.clone();
    for (index, finisher) in finishers.iter() {
        let Value::Array(finisher) = finisher else {
            continue;
        };
        let identifier = text(finisher, "identifier")?;
        let sheet = [
            text(definition, "persistenceIdentifier")?,
            prototype_name.clone(),
            text(definition, "identifier")?,
            identifier.clone(),
        ];
        let sheet = typo3_datahandler::php::md5(sheet.concat().as_bytes());
        let sheet = sheet_settings(forms, &flex_form, &sheet)?;
        let Some(Value::Array(overrides)) = sheet.at(&["finishers", &identifier]) else {
            continue;
        };
        let elements =
            prototype.array_at(&["finishersDefinition", &identifier, "FormEngine", "elements"]);
        let finisher = override_finisher(finisher, overrides, elements)?;
        result.insert(index.clone(), finisher);
    }
    definition.insert("finishers", result);
    Ok(())
}

/// `getFlexFormSettingsFromSheet()`.
fn sheet_settings(forms: &Forms, flex_form: &Array, sheet: &str) -> Result<Array> {
    let Some(data) = flex_form.at(&["data", sheet]) else {
        return Ok(Array::new());
    };
    let mut only = Array::new();
    only.set_at(&["data", sheet], data.clone());
    let xml = flex_array_to_xml(&only);
    let content = forms.extbase().services().flex_form(&xml)?;
    Ok(content.array_at(&["settings"]).cloned().unwrap_or_default())
}

/// `FinisherOptionsFlexFormOverridesConverter` for all fields of the finisher.
fn override_finisher(
    finisher: &Array,
    overrides: &Array,
    elements: Option<&Array>,
) -> Result<Array> {
    let mut finisher = finisher.clone();
    let Some(elements) = elements else {
        return Ok(finisher);
    };
    for (_, _, matches) in matching(elements, r"^(.*)(?:\.config\.type|\.section)$") {
        let option = &matches[1];
        let Some(mut value) = value_by_path(overrides, option) else {
            continue;
        };
        let field = elements.array_at(&[option]).cloned().unwrap_or_default();
        if isset(&field, "section").is_some_and(Value::to_bool) {
            let Value::Array(rows) = &value else {
                continue;
            };
            if rows.is_empty() {
                continue;
            }
            let (key, label) = (
                text(&field, "sectionItemKey")?,
                text(&field, "sectionItemValue")?,
            );
            let mut processed = Array::new();
            for row in rows.values() {
                if let Value::Array(row) = row {
                    let label = row.at(&[&label]).cloned().unwrap_or(Value::Null);
                    processed.insert(text(row, &key)?.as_str(), label);
                }
            }
            value = processed.into();
        }
        let path = format!("options.{option}");
        let before = value_by_path(&finisher, &path);
        // An editor's own text is not replaced by a label.
        if before.is_none_or(|before| serialize(&before) != serialize(&value)) {
            let excluded = "options.translation.propertiesExcludedFromTranslation";
            let mut names = match value_by_path(&finisher, excluded) {
                Some(Value::Array(names)) => names,
                _ => Array::new(),
            };
            names.push(option.as_str());
            set_value_by_path(&mut finisher, excluded, names.into())?;
        }
        set_value_by_path(&mut finisher, &path, value)?;
    }
    Ok(finisher)
}
