//! `EventListener\DataStructureIdentifierListener`: the forms a content element offers and the sheets that override
//! the finishers of the chosen one. `Evaluation\EmailOrFormElementIdentifier` checks a field of such a sheet.

use typo3_extbase::event::{
    AfterFlexFormDataStructureIdentifierInitializedEvent, AfterFlexFormDataStructureParsedEvent,
};
use typo3_extbase::{Error, Extbase, Result};
use typo3_fluid_typo3::messaging::{FlashMessage, Severity};
use typo3_fluid_typo3::php::{php_empty, to_int, value_to_string};
use typo3_page_renderer::util::merge_recursive_with_overrule;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Value};

use crate::array::{isset, matching, value_by_path};
use crate::data::SearchCriteria;
use crate::translation::Translator;
use crate::{Forms, class};

pub(crate) const EVALUATION: &str = class!("Evaluation\\EmailOrFormElementIdentifier");

const PERSISTENCE_IDENTIFIER: &str = "ext-form-persistenceIdentifier";
const OVERRIDE_FINISHERS: &str = "ext-form-overrideFinishers";
const LABELS: &str = "LLL:EXT:form/Resources/Private/Language/Database.xlf:";

/// `evaluateFieldValue()`.
pub(crate) fn evaluate_email(value: &str) -> String {
    let is_identifier = typo3_php::pcre::preg_match(br"/^\{[^\}]+\}$/", value.as_bytes());
    if typo3_html::utility::valid_email(value.as_bytes()) || matches!(is_identifier, Ok(Some(_))) {
        return value.to_owned();
    }
    String::new()
}

/// `modifyDataStructureIdentifier()`: the chosen form and whether its finishers are overridden.
pub(crate) fn modify_identifier(
    event: &mut AfterFlexFormDataStructureIdentifierInitializedEvent,
    _: &Extbase,
) -> Result<()> {
    let content_type = isset(&event.row, "CType").and_then(Value::as_str);
    if content_type != Some("form_formframework")
        || event.table_name != "tt_content"
        || event.field_name != "pi_flexform"
    {
        return Ok(());
    }
    let values = match isset(&event.row, "pi_flexform") {
        None | Some(Value::Array(_)) => Array::new(),
        Some(xml) => {
            typo3_datahandler::flexform::xml2array(&value_to_string(xml)?).unwrap_or_default()
        }
    };
    let value = |field| values.at(&["data", "sDEF", "lDEF", field, "vDEF"]);
    let form = value("settings.persistenceIdentifier").filter(|form| form.to_bool());
    let is_overriding = value("settings.overrideFinishers").is_some_and(|flag| to_int(flag) == 1);
    let form = form.cloned().unwrap_or_else(|| "".into());
    event.identifier.insert(PERSISTENCE_IDENTIFIER, form);
    let flag = if is_overriding { "enabled" } else { "" };
    event.identifier.insert(OVERRIDE_FINISHERS, flag);
    Ok(())
}

fn label(extbase: &Extbase, name: &str) -> Result<String> {
    let fluid = extbase.services().fluid();
    let service = fluid.services().backend_language_service();
    Ok(service.sl(&format!("{LABELS}{name}"))?)
}

/// Adds an entry to the list of forms.
fn add_item(data_structure: &mut Array, item: Array) {
    const ITEMS: [&str; 7] = [
        "sheets",
        "sDEF",
        "ROOT",
        "el",
        "settings.persistenceIdentifier",
        "config",
        "items",
    ];
    let mut items = data_structure.array_at(&ITEMS).cloned().unwrap_or_default();
    items.push(item);
    data_structure.set_at(&ITEMS, items);
}

/// The chosen form that is not in the list.
fn add_inaccessible(extbase: &Extbase, data_structure: &mut Array, form: &str) -> Result<()> {
    let text = label(
        extbase,
        "tt_content.preview.inaccessiblePersistenceIdentifier",
    )?;
    let item = [
        ("label", text.replacen("%s", form, 1)),
        ("value", form.into()),
    ];
    add_item(data_structure, item.into_iter().collect());
    Ok(())
}

/// `modifyDataStructure()`.
pub(crate) fn modify_data_structure(
    event: &mut AfterFlexFormDataStructureParsedEvent,
    extbase: &Extbase,
) -> Result<()> {
    let Some(form) = isset(&event.identifier, PERSISTENCE_IDENTIFIER) else {
        return Ok(());
    };
    let form = value_to_string(form)?;
    let shared = extbase.shared();
    let services = extbase.services();
    let user = match services.request().is_frontend() {
        true => None,
        false => Some(services.backend_user()?),
    };
    let forms = Forms::new(&shared, user);
    forms.settings()?;
    let is_overriding = isset(&event.identifier, OVERRIDE_FINISHERS)
        .is_some_and(|flag| flag.as_str() == Some("enabled"));
    let result = add_forms(&forms, &mut event.data_structure, &form, is_overriding);
    match result {
        Err(Error::Exception(exception))
            if [
                class!("Mvc\\Configuration\\Exception\\NoSuchFileException"),
                class!("Mvc\\Configuration\\Exception\\ParseErrorException"),
            ]
            .contains(&&*exception.class) =>
        {
            if !php_empty(&form) {
                add_inaccessible(extbase, &mut event.data_structure, &form)?;
            }
            let name = "tt_content.preview.invalidFrameworkConfiguration.";
            let message = label(extbase, &format!("{name}text"))?;
            let message = message.replacen("%s", &form, 1);
            let message = FlashMessage {
                message: message.replacen("%s", &exception.message, 1),
                title: label(extbase, &format!("{name}title"))?,
                severity: Severity::Error,
                store_in_session: true,
            };
            let fluid = services.fluid();
            let queue = &fluid.services().flash_messages;
            Ok(queue.add_message("core.template.flashMessages", message)?)
        }
        result => result,
    }
}

fn add_forms(
    forms: &Forms,
    data_structure: &mut Array,
    form: &str,
    is_overriding: bool,
) -> Result<()> {
    let mut is_accessible = false;
    for metadata in forms.persistence().list_forms(&SearchCriteria::default())? {
        let identifier = metadata.persistence_identifier.unwrap_or_default();
        is_accessible |= identifier == form;
        let icon = match metadata.invalid {
            true => "overlay-missing",
            false => "content-form",
        };
        let item = [
            ("label", format!("{} ({identifier})", metadata.name)),
            ("value", identifier),
            ("icon", icon.into()),
        ];
        add_item(data_structure, item.into_iter().collect());
    }
    if php_empty(form) {
        return Ok(());
    }
    if !is_accessible {
        return add_inaccessible(&forms.extbase, data_structure, form);
    }
    let definition = forms.persistence().load(form, None, None)?;
    let mut sheets = Array::new();
    if let Some(Value::Array(finishers)) = isset(&definition, "finishers")
        && !finishers.is_empty()
    {
        let prototype = isset(&definition, "prototypeName").map(value_to_string);
        let prototype = prototype.transpose()?.unwrap_or_else(|| "standard".into());
        sheets = finisher_sheets(forms, form, &definition, finishers, &prototype)?;
    }
    let mut field = Array::new();
    let text = format!("{LABELS}tt_content.pi_flexform.formframework.overrideFinishers");
    field.insert("label", text.as_str());
    field.insert("onChange", "reload");
    field.set_at(&["config", "type"], "check");
    if sheets.is_empty() {
        field.insert("description", format!("{text}.empty"));
        field.set_at(&["config", "readOnly"], true);
    }
    let path = ["sheets", "sDEF", "ROOT", "el", "settings.overrideFinishers"];
    data_structure.set_at(&path, field);
    if is_overriding {
        merge_recursive_with_overrule(data_structure, &sheets);
    }
    Ok(())
}

/// `getAdditionalFinisherSheets()`: empty without finishers in the prototype.
fn finisher_sheets(
    forms: &Forms,
    form: &str,
    definition: &Array,
    finishers: &Array,
    prototype_name: &str,
) -> Result<Array> {
    let prototype = forms.prototype(prototype_name)?;
    let Some(Value::Array(definitions)) = isset(&prototype, "finishersDefinition") else {
        return Ok(Array::new());
    };
    if definitions.is_empty() {
        return Ok(Array::new());
    }
    let form_identifier = isset(definition, "identifier").map(value_to_string);
    let form_identifier = form_identifier.transpose()?.unwrap_or_default();
    let mut definitions = definitions.clone();
    let mut sheets = Array::new();
    for finisher in finishers.values() {
        let Value::Array(finisher) = finisher else {
            return Err(Error::unsupported("a finisher that is no mapping"));
        };
        let identifier = isset(finisher, "identifier").map(value_to_string);
        let identifier = identifier.transpose()?.unwrap_or_default();
        let path = [identifier.as_str(), "FormEngine"];
        let Some(form_engine) = definitions.array_at(&path).cloned() else {
            continue;
        };
        if isset(&form_engine, "elements").is_none() {
            continue;
        }
        let form_engine = translated(forms, form_engine, &prototype)?;
        definitions.set_at(&path, form_engine.clone());
        let title = isset(&form_engine, "label").map(value_to_string);
        let title = title.transpose()?.unwrap_or_default();
        if php_empty(&title) {
            return Err(Error::new(
                "InvalidArgumentException",
                1472060919,
                "$finisherName must not be empty.",
            ));
        }
        let setup = definitions.array_at(&[&identifier]).cloned();
        let elements = options(
            &forms.extbase,
            &identifier,
            &setup.unwrap_or_default(),
            finisher,
        )?;
        let mut root = Array::new();
        root.insert("sheetTitle", title);
        root.insert("type", "array");
        root.insert("el", elements);
        let name = format!("{form}{prototype_name}{form_identifier}{identifier}");
        let name = typo3_datahandler::php::md5(name.as_bytes());
        let mut sheet = Array::new();
        sheet.set_at(&[&name, "ROOT"], root);
        merge_recursive_with_overrule(&mut sheets, &sheet);
    }
    // The original has the key "sheets" even without a sheet, so that the field is not read only
    Ok([("sheets", sheets)].into_iter().collect())
}

/// `translateFinisherDefinitionByIdentifier()`.
fn translated(forms: &Forms, mut form_engine: Array, prototype: &Array) -> Result<Array> {
    let files = isset(&form_engine, "translationFiles")
        .or_else(|| prototype.at(&["formEngine", "translationFiles"]))
        .cloned();
    let files = match files {
        Some(Value::Array(files)) => files,
        _ => Array::new(),
    };
    let translator = Translator::new(&forms.extbase, &files)?;
    if let Some(label) = isset(&form_engine, "label").cloned() {
        form_engine.insert("label", translator.value(&label)?);
    }
    if let Some(Value::Array(elements)) = isset(&form_engine, "elements").cloned() {
        form_engine.insert("elements", translator.finisher_options(&elements)?);
    }
    Ok(form_engine)
}

/// `FinisherOptionGenerator` for each element: with the value of the form as default.
fn options(extbase: &Extbase, identifier: &str, setup: &Array, finisher: &Array) -> Result<Array> {
    let elements = setup.array_at(&["FormEngine", "elements"]);
    let elements = elements.cloned().unwrap_or_default();
    // The fields within a section belong to its container
    let mut top_level = elements.clone();
    for (key, element) in elements.iter() {
        if let Value::Array(element) = element
            && isset(element, "section").is_some_and(Value::to_bool)
        {
            let mut element = element.clone();
            element.remove(&"el".into());
            top_level.insert(key.clone(), element);
        }
    }
    let mut fields = Array::new();
    for (_, _, groups) in matching(&top_level, r"^(.*)(?:\.config\.type|\.section)$") {
        let key = &groups[1];
        let Some(Value::Array(mut element)) = value_by_path(&elements, key) else {
            continue;
        };
        let path = format!("options.{key}");
        let value = value_by_path(finisher, &path).or_else(|| value_by_path(setup, &path));
        let value = value.unwrap_or(Value::Null);
        if let Some(Value::Array(config)) = isset(&element, "config") {
            let mut config = config.clone();
            config.insert("default", value.clone());
            element.insert("config", config);
        }
        let text = match &value {
            value if !value.to_bool() => label(extbase, "empty")?,
            Value::Array(values) => {
                let values = values.values().map(value_to_string);
                values
                    .collect::<std::result::Result<Vec<_>, _>>()?
                    .join(",")
            }
            value => value_to_string(value)?,
        };
        let title = isset(&element, "label").map(value_to_string);
        let title = title.transpose()?.unwrap_or_default();
        let default = label(extbase, "default")?;
        element.insert("label", format!("{title} ({default}: \"{text}\")"));
        fields.insert(format!("settings.finishers.{identifier}.{key}"), element);
    }
    Ok(fields)
}

#[cfg(test)]
mod tests {
    use super::evaluate_email;

    #[test]
    fn an_email_or_an_identifier_is_kept() {
        for value in ["a@example.com", "{email-1}", "{a b}", "{email-1}\n"] {
            assert_eq!(evaluate_email(value), value);
        }
        for value in [
            "",
            "email",
            "{}",
            "{a}{b}",
            "{a",
            "x{a}",
            "a@",
            " a@example.com",
        ] {
            assert_eq!(evaluate_email(value), "", "{value}");
        }
    }
}
