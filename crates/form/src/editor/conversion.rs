//! `FormDefinitionConversionService` and the transformations of `FormEditorController` and
//! `FormDefinitionArrayConverter`: the definition of the storage and that of the editor.

use std::collections::HashMap;

use typo3_authentication::php::random_hex;
use typo3_extbase::mvc::{ModuleHost, RichTextTarget};
use typo3_extbase::{Error, Extbase, Result};
use typo3_fluid_typo3::php::value_to_string;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use super::setup::Subject;
use super::validation::{Signatures, signature_path, type_error};
use crate::array::{
    as_array, flatten_plain, isset, key_string, map_arrays, matching, path_segments,
    set_value_by_path, value_by_path,
};
use crate::conversion::{Fields, RichTextFields, sanitize_html};
use crate::signature::hash_service;

const SESSION_KEY: &str = "extFormProtectionSessionTokens";
/// The identifier of the form whose token signs the definition.
pub(super) const FORM: &str = "_formPersistenceIdentifier";

/// `retrieveSessionToken()`: of the last time the user opened or saved the form.
pub(super) fn signatures(extbase: &Extbase, form: &str) -> Result<Signatures> {
    let tokens = extbase.services().backend_user()?.session_data(SESSION_KEY);
    let token = match tokens {
        Some(Value::Array(tokens)) => tokens.get(&form.into()).cloned(),
        _ => None,
    };
    Ok(Signatures {
        hashes: hash_service(extbase)?,
        token: token
            .and_then(|token| token.as_str().map(str::to_owned))
            .unwrap_or_default(),
    })
}

/// `generateSessionToken()` and `persistSessionToken()`.
fn new_signatures(extbase: &Extbase, host: &dyn ModuleHost, form: &str) -> Result<Signatures> {
    let token = random_hex(64);
    let utility = host.utility();
    if let Some(user) = utility.user.borrow_mut().as_mut() {
        let mut tokens = match user.session_data(SESSION_KEY) {
            Some(Value::Array(tokens)) => tokens,
            _ => Array::new(),
        };
        tokens.insert(form, token.as_str());
        user.set_and_save_session_data(&utility.auth, SESSION_KEY, tokens.into())?;
    }
    Ok(Signatures {
        hashes: hash_service(extbase)?,
        token,
    })
}

/// `filterEmptyArrays()`.
pub(super) fn filter_empty_arrays(array: &Array) -> Array {
    let entries = array.iter().filter_map(|(key, value)| {
        let value = match value {
            Value::Array(nested) => {
                let nested = filter_empty_arrays(nested);
                (!nested.is_empty()).then_some(Value::Array(nested))?
            }
            value => value.clone(),
        };
        Some((key.clone(), value))
    });
    entries.collect()
}

/// `transformMultiValueElementsForFormFramework()`: rows with "_label" and "_value" become entries.
pub(super) fn values_for_storage(input: &Array) -> Result<Array> {
    let mut output = Array::new();
    for (key, value) in input.iter() {
        let row = as_array(value).filter(|_| matches!(key, Key::Int(_)));
        let row = row.and_then(|row| Some((isset(row, "_label")?, isset(row, "_value")?)));
        let (key, value) = match row {
            Some((label, value)) => (array_key(value)?, label),
            None => (key.clone(), value),
        };
        let value = match value {
            Value::Array(nested) => values_for_storage(nested)?.into(),
            value => value.clone(),
        };
        output.insert(key, value);
    }
    Ok(output)
}

fn array_key(value: &Value) -> Result<Key> {
    Ok(typo3_php::php::array_key(
        value,
        &mut typo3_php::error::Warnings(&mut Vec::new()),
    )?)
}

/// What the storage gets of the validated definition of the editor.
pub(super) fn for_storage(
    extbase: &Extbase,
    host: &dyn ModuleHost,
    definition: &Array,
    prototype: &Array,
) -> Result<Array> {
    let target = RichTextTarget::Persistence;
    let definition = transform_rich_text(host, definition, prototype, target)?;
    let mut definition = sanitize_html(extbase, &definition, prototype)?;
    definition.remove(&FORM.into());
    remove_signatures(&mut definition)?;
    Ok(filter_empty_arrays(&definition))
}

fn remove_signatures(definition: &mut Array) -> Result<()> {
    for (path, _, _) in matching(definition, r"(_orig_.*|.*\._orig_.*)\.hmac") {
        if let Some((path, _)) = path.rsplit_once('.') {
            remove_by_path(definition, path)?;
        }
    }
    Ok(())
}

/// `ArrayUtility::removeByPath()` with dots.
fn remove_by_path(array: &mut Array, path: &str) -> Result<()> {
    fn remove(array: &mut Array, segments: &[Vec<u8>]) -> bool {
        let Some((segment, rest)) = segments.split_first() else {
            return false;
        };
        let segment = Key::from_bytes(segment);
        if rest.is_empty() {
            return array.remove(&segment).is_some();
        }
        let Some(Value::Array(nested)) = array.get(&segment) else {
            return false;
        };
        let mut nested = nested.clone();
        let is_removed = remove(&mut nested, rest);
        array.insert(segment, nested);
        is_removed
    }
    match remove(array, &path_segments(path)) {
        true => Ok(()),
        false => Err(Error::new(
            "TYPO3\\CMS\\Core\\Utility\\Exception\\MissingArrayPathException",
            1371758436,
            "Path does not exist in array",
        )),
    }
}

/// `transformRteContentRecursively()`.
fn transform_rich_text(
    host: &dyn ModuleHost,
    definition: &Array,
    prototype: &Array,
    target: RichTextTarget,
) -> Result<Array> {
    let fields = RichTextFields::new(prototype);
    RichText {
        host,
        fields,
        target,
    }
    .element(definition)
}

struct RichText<'h> {
    host: &'h dyn ModuleHost,
    fields: RichTextFields,
    target: RichTextTarget,
}

impl RichText<'_> {
    fn element(&self, element: &Array) -> Result<Array> {
        let mut result = element.clone();
        let element_type = isset(element, "type").and_then(Value::as_str);
        if let Some(fields) = element_type.and_then(|name| self.fields.elements.get(name)) {
            self.transform(&mut result, fields)?;
        }
        self.each(&mut result, "renderables", |child| self.element(child))?;
        self.each(&mut result, "finishers", |finisher| {
            let mut result = finisher.clone();
            let identifier = isset(finisher, "identifier").and_then(Value::as_str);
            if let Some(fields) = identifier.and_then(|name| self.fields.finishers.get(name)) {
                self.transform(&mut result, fields)?;
            }
            Ok(result)
        })?;
        Ok(result)
    }

    fn each(
        &self,
        element: &mut Array,
        name: &str,
        transform: impl Fn(&Array) -> Result<Array>,
    ) -> Result<()> {
        if let Some(Value::Array(list)) = isset(element, name) {
            let list = map_arrays(list, transform)?;
            element.insert(name, list);
        }
        Ok(())
    }

    fn transform(&self, element: &mut Array, fields: &Fields) -> Result<()> {
        for (path, preset) in fields {
            let path: Vec<&str> = path.split('.').collect();
            let Some(html) = element.at(&path).and_then(Value::as_str) else {
                continue;
            };
            if html.is_empty() {
                continue;
            }
            let configuration = self.host.rich_text_configuration(preset)?;
            let processing = configuration.array_at(&["proc."]);
            let processing = processing.cloned().unwrap_or_default();
            let html = self
                .host
                .transform_rich_text(html, &processing, self.target)?;
            element.set_at(&path, html);
        }
        Ok(())
    }
}

/// `transformFormDefinitionForFormEditor()`: every value gets a signature of a new session.
pub(super) fn for_editor(
    extbase: &Extbase,
    host: &dyn ModuleHost,
    definition: &Array,
    prototype: &Array,
    form: &str,
) -> Result<Array> {
    let definition = migrate_recipients(&filter_empty_arrays(definition))?;
    let elements = grid_properties_of_elements(prototype)?;
    let definition = values_for_editor(&definition, "type", &elements)?;
    let finishers = grid_properties_of_finishers(prototype)?;
    let definition = values_for_editor(&definition, "identifier", &finishers)?;
    let definition = transform_rich_text(host, &definition, prototype, RichTextTarget::Editor)?;
    let definition = sanitize_html(extbase, &definition, prototype)?;
    let mut definition = add_signatures(&new_signatures(extbase, host, form)?, &definition)?;
    definition.insert(FORM, form);
    migrate_finisher_languages(&mut definition)?;
    Ok(definition)
}

/// Property paths by type of the element or identifier of the finisher.
type GridProperties = HashMap<String, Vec<String>>;

fn arrays(array: Option<&Array>) -> impl Iterator<Item = &Array> {
    let values = array.into_iter().flat_map(Array::values);
    values.filter_map(as_array)
}

fn grid_properties(editors: Option<&Array>) -> Result<Vec<String>> {
    let is_grid = |editor: &&Array| {
        isset(editor, "templateName").and_then(Value::as_str)
            == Some("Inspector-PropertyGridEditor")
    };
    let paths = arrays(editors).filter(is_grid);
    let paths = paths.map(|editor| {
        let path = isset(editor, "propertyPath").unwrap_or(&Value::Null);
        Ok(value_to_string(path)?)
    });
    paths.collect()
}

fn grid_properties_of_elements(prototype: &Array) -> Result<GridProperties> {
    let mut properties = GridProperties::new();
    let definitions = prototype.array_at(&["formElementsDefinition"]);
    for (name, element) in definitions.into_iter().flat_map(Array::iter) {
        let editors = as_array(element);
        let editors = editors.and_then(|element| element.array_at(&["formEditor", "editors"]));
        properties.insert(key_string(name), grid_properties(editors)?);
    }
    Ok(properties)
}

fn grid_properties_of_finishers(prototype: &Array) -> Result<GridProperties> {
    let mut properties = GridProperties::new();
    let finishers = prototype.array_at(&[
        "formElementsDefinition",
        "Form",
        "formEditor",
        "propertyCollections",
        "finishers",
    ]);
    for finisher in arrays(finishers) {
        let identifier = isset(finisher, "identifier").unwrap_or(&Value::Null);
        let paths = properties.entry(value_to_string(identifier)?).or_default();
        paths.extend(grid_properties(finisher.array_at(&["editors"]))?);
    }
    Ok(properties)
}

/// `transformMultiValuePropertiesForFormEditor()`: JavaScript would sort the keys of an object.
fn values_for_editor(array: &Array, name: &str, properties: &GridProperties) -> Result<Array> {
    let mut output = Array::new();
    for (key, value) in array.iter() {
        let Value::Array(element) = value else {
            output.insert(key.clone(), value.clone());
            continue;
        };
        let mut element = element.clone();
        let identifier = isset(&element, name).and_then(Value::as_str);
        let paths = identifier.and_then(|identifier| properties.get(identifier));
        for path in paths.into_iter().flatten() {
            if let Some(Value::Array(values)) = value_by_path(&element, path) {
                let rows = values.iter().map(|(value, label)| {
                    let row = [("_label", label.clone()), ("_value", value.to_value())];
                    Value::Array(row.into_iter().collect())
                });
                let rows: Array = rows.collect();
                set_value_by_path(&mut element, path, rows.into())?;
            }
        }
        output.insert(key.clone(), values_for_editor(&element, name, properties)?);
    }
    Ok(output)
}

/// `migrateEmailFinisherRecipients()`: single addresses become lists.
fn migrate_recipients(definition: &Array) -> Result<Array> {
    let mut definition = definition.clone();
    let Some(Value::Array(finishers)) = isset(&definition, "finishers").cloned() else {
        return Ok(definition);
    };
    let mut migrated = finishers.clone();
    for (key, finisher) in finishers.iter() {
        let Some(finisher) = as_array(finisher) else {
            continue;
        };
        let identifier = isset(finisher, "identifier").and_then(Value::as_str);
        if !matches!(identifier, Some("EmailToSender" | "EmailToReceiver")) {
            continue;
        }
        let mut finisher = finisher.clone();
        let mut options = match isset(&finisher, "options") {
            Some(Value::Array(options)) => options.clone(),
            _ => Array::new(),
        };
        let name = isset(&options, "recipientName").cloned();
        let name = name.unwrap_or_else(|| "".into());
        for (old, new, name) in [
            ("recipientAddress", "recipients", name),
            ("carbonCopyAddress", "carbonCopyRecipients", "".into()),
            (
                "blindCarbonCopyAddress",
                "blindCarbonCopyRecipients",
                "".into(),
            ),
            ("replyToAddress", "replyToRecipients", "".into()),
        ] {
            if let Some(address) = isset(&options, old).filter(|address| address.to_bool()) {
                let address = array_key(address)?;
                let mut recipients = match isset(&options, new) {
                    Some(Value::Array(recipients)) => recipients.clone(),
                    _ => Array::new(),
                };
                recipients.insert(address, name);
                options.insert(new, recipients);
            }
        }
        for name in [
            "recipientAddress",
            "recipientName",
            "carbonCopyAddress",
            "blindCarbonCopyAddress",
            "replyToAddress",
        ] {
            options.remove(&name.into());
        }
        if finisher.contains_key(&"options".into()) || !options.is_empty() {
            finisher.insert("options", options);
        }
        migrated.insert(key.clone(), finisher);
    }
    definition.insert("finishers", migrated);
    Ok(definition)
}

/// `migrateFinisherConfiguration()`: a finisher without language uses the one of the website.
fn migrate_finisher_languages(definition: &mut Array) -> Result<()> {
    for (path, value, _) in matching(
        definition,
        r"^finishers\.([\d]+)\.options.translation.language$",
    ) {
        if !value.to_bool() {
            set_value_by_path(definition, &path, "default".into())?;
            let signature = signature_path(&path);
            if value_by_path(definition, &signature).is_some() {
                remove_by_path(definition, &signature)?;
            }
        }
    }
    Ok(())
}

/// `addHmacData()`.
fn add_signatures(signatures: &Signatures, definition: &Array) -> Result<Array> {
    let mut signed = definition.clone();
    for (path, identifier, _) in matching(
        definition,
        r"(^identifier$|renderables\.([\d]+)\.identifier$)",
    ) {
        let parent = path.rsplit_once('.').map(|(parent, _)| parent);
        let element = match parent {
            Some(parent) => value_by_path(definition, parent),
            None => Some(definition.clone().into()),
        };
        let Some(Value::Array(element)) = element else {
            continue;
        };
        let prefix = parent.map_or(String::new(), |parent| format!("{parent}."));
        let element_type = isset(&element, "type").and_then(Value::as_str);
        let collection = isset(&element, "finishers").or_else(|| isset(&element, "validators"));
        let collection_name = match element_type {
            Some("Form") => "finishers",
            _ => "validators",
        };
        let mut own = element.clone();
        for name in ["renderables", "finishers", "validators"] {
            own.remove(&name.into());
        }
        let text = identifier.as_str().ok_or_else(|| {
            type_error("Domain\\Configuration\\FormDefinition\\Converters\\ConverterDto::setFormElementIdentifier(): Argument #1 ($formElementIdentifier) must be of type string", &identifier)
        })?;
        let mut subject = Subject {
            element_type: String::new(),
            element: text.into(),
            collection: None,
        };
        sign_properties(signatures, &mut signed, &own, &subject, &prefix)?;
        let parts = collection.and_then(as_array);
        for (index, part) in parts.into_iter().flat_map(Array::iter) {
            let Value::Array(part) = part else {
                continue;
            };
            let identifier = isset(part, "identifier").unwrap_or(&Value::Null);
            let identifier = identifier.as_str().ok_or_else(|| {
                type_error("Domain\\Configuration\\FormDefinition\\Converters\\ConverterDto::setPropertyCollectionElementIdentifier(): Argument #1 ($propertyCollectionElementIdentifier) must be of type string", identifier)
            })?;
            subject.collection = Some((collection_name.into(), identifier.into()));
            let index = match index {
                Key::Int(index) => *index,
                Key::String(_) => 0,
            };
            let prefix = format!("{prefix}{collection_name}.{index}.");
            sign_properties(signatures, &mut signed, part, &subject, &prefix)?;
        }
    }
    Ok(signed)
}

fn sign_properties(
    signatures: &Signatures,
    definition: &mut Array,
    properties: &Array,
    subject: &Subject,
    prefix: &str,
) -> Result<()> {
    for (path, value) in flatten_plain(properties).iter() {
        let path = key_string(path);
        let is_grid_row = path.ends_with("._label") || path.ends_with("._value");
        if is_grid_row && subject.collection.is_some() {
            continue;
        }
        let hash = signatures.sign(&subject.signed_content(&path), value)?;
        let data = [("value", value.clone()), ("hmac", hash.into())];
        let data: Array = data.into_iter().collect();
        let path = format!("{prefix}{}", signature_path(&path));
        set_value_by_path(definition, &path, data.into())?;
    }
    Ok(())
}
