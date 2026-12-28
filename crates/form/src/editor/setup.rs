//! `ConfigurationService::buildFormDefinitionValidationConfigurationFromFormEditorSetup()`: what the form editor
//! offers of the elements, finishers and validators of a prototype. Everything else needs a signature.

use std::collections::HashMap;

use typo3_extbase::{Error, Extbase, Result};
use typo3_fluid_typo3::php::value_to_string;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Value};

use crate::array::{as_array, flatten_plain, isset, key_string, value_at_path};
use crate::translation::Translator;

/// The values of a property with their translations to the language of the user.
#[derive(Default)]
struct Values {
    translated: Vec<Value>,
    untranslated: Vec<Value>,
}

#[derive(Default)]
struct Properties {
    is_creatable: bool,
    /// `propertyPaths`, `additionalElementPropertyPaths`.
    paths: Vec<String>,
    multi_value: Vec<String>,
    select_options: HashMap<String, Values>,
    predefined_defaults: HashMap<String, Values>,
}

/// "finishers" or "validators" with an identifier.
type Collection = (String, String);

#[derive(Default)]
struct Element {
    properties: Properties,
    collections: HashMap<Collection, Properties>,
}

pub(super) struct EditorSetup<'e> {
    elements: HashMap<String, Element>,
    /// The original keeps values of collections apart from the elements that offer them.
    collections: HashMap<Collection, Properties>,
    translator: Translator<'e>,
}

/// The element, finisher or validator whose properties are checked.
#[derive(Debug, Clone)]
pub(super) struct Subject {
    pub element_type: String,
    pub element: String,
    pub collection: Option<Collection>,
}

const EDITORS: &str = r"^formElementsDefinition\.(.*)\.formEditor\.editors\.([\d]+)\.";
const COLLECTION_EDITORS: &str = r"^formElementsDefinition\.(.*)\.formEditor\.propertyCollections\.(finishers|validators)\.([\d]+)\.editors\.([\d]+)\.";

fn captures(expression: &str, path: &str) -> Option<Vec<String>> {
    let expression = format!("#{expression}#");
    let found = typo3_php::pcre::preg_match(expression.as_bytes(), path.as_bytes()).ok()??;
    let group = |index| String::from_utf8_lossy(found.get(index).unwrap_or_default()).into_owned();
    Some((0..found.len()).map(group).collect())
}

fn missing(path: &str) -> Error {
    Error::new(
        "TYPO3\\CMS\\Core\\Utility\\Exception\\MissingArrayPathException",
        1341397869,
        format!("The path {path} does not exist in the prototype"),
    )
}

struct Builder<'p, 'e> {
    prototype: &'p Array,
    setup: EditorSetup<'e>,
}

impl Builder<'_, '_> {
    fn text(&self, path: &str) -> Result<String> {
        let value = value_at_path(self.prototype, path).ok_or_else(|| missing(path))?;
        Ok(value_to_string(value)?)
    }

    fn element(&mut self, name: &str) -> &mut Element {
        self.setup.elements.entry(name.to_owned()).or_default()
    }

    /// The finisher or validator an element offers, by the groups of [`COLLECTION_EDITORS`].
    fn collection(&self, groups: &[String]) -> Result<Collection> {
        let identifier = self.text(&format!(
            "formElementsDefinition.{}.formEditor.propertyCollections.{}.{}.identifier",
            groups[1], groups[2], groups[3]
        ))?;
        Ok((groups[2].clone(), identifier))
    }

    fn add(&mut self, path: &str, value: &Value) -> Result<()> {
        if let Some(groups) = captures(
            r"^(validatorsDefinition|finishersDefinition)\.(.*)\.formEditor\.predefinedDefaults\.(.+)$",
            path,
        ) {
            let collection = (groups[1].replace("Definition", ""), groups[2].clone());
            let properties = self.setup.collections.entry(collection).or_default();
            properties.set_default(&groups[3], value);
        }
        if !path.starts_with("formElementsDefinition.") {
            return Ok(());
        }
        if let Some(groups) = captures(&format!(r"{EDITORS}(propertyPath|.*\.propertyPath)$"), path)
        {
            self.add_property_path(&groups, &value_to_string(value)?)?;
        }
        if let Some(groups) = captures(
            &format!(r"{EDITORS}additionalElementPropertyPaths\.([\d]+)"),
            path,
        )
        .or_else(|| {
            captures(
                &format!(r"{COLLECTION_EDITORS}additionalElementPropertyPaths\.([\d]+)"),
                path,
            )
        }) {
            let value = value_to_string(value)?;
            self.element(&groups[1]).properties.paths.push(value);
        }
        let template = value.as_str().unwrap_or_default();
        if let Some(groups) = captures(&format!("{EDITORS}templateName$"), path) {
            self.add_multi_value_property(&groups, template)?;
            self.add_creatable_collections(&groups, template)?;
        }
        if let Some(groups) = captures(&format!(r"{EDITORS}selectOptions\.([\d]+)\.value$"), path) {
            self.add_select_option(&groups, value)?;
        }
        if let Some(groups) = captures(
            r"^formElementsDefinition\.(.*)\.formEditor\.predefinedDefaults\.(.+)$",
            path,
        ) {
            let element = self.element(&groups[1]);
            element.properties.set_default(&groups[2], value);
        }
        if let Some(groups) = captures(r"^formElementsDefinition\.(.*)\.formEditor.group$", path) {
            self.add_creatable_element(&groups[1], value);
        }
        self.add_collection_editor(path, value, template)
    }

    fn add_property_path(&mut self, groups: &[String], path: &str) -> Result<()> {
        let editor = format!(
            "formElementsDefinition.{}.formEditor.editors.{}",
            groups[1], groups[2]
        );
        let mut paths = vec![path.to_owned()];
        if self.text(&format!("{editor}.templateName"))?
            == "Inspector-GridColumnViewPortConfigurationEditor"
        {
            let view_ports = format!("{editor}.configurationOptions.viewPorts");
            let view_ports =
                value_at_path(self.prototype, &view_ports).ok_or_else(|| missing(&view_ports))?;
            paths.clear();
            if let Value::Array(view_ports) = view_ports {
                for view_port in view_ports.values() {
                    let identifier = as_array(view_port)
                        .and_then(|view_port| isset(view_port, "viewPortIdentifier"));
                    let identifier = identifier.map(value_to_string).transpose()?;
                    let identifier = identifier.unwrap_or_default();
                    paths.push(path.replace("{@viewPortIdentifier}", &identifier));
                }
            }
        }
        self.element(&groups[1]).properties.paths.extend(paths);
        Ok(())
    }

    fn add_multi_value_property(&mut self, groups: &[String], template: &str) -> Result<()> {
        if ![
            "Inspector-PropertyGridEditor",
            "Inspector-MultiSelectEditor",
            "Inspector-CountrySelectEditor",
            "Inspector-ValidationErrorMessageEditor",
            "Inspector-RequiredValidatorEditor",
        ]
        .contains(&template)
        {
            return Ok(());
        }
        let property = value_at_path(self.prototype, &self.property_path_of(groups, template));
        let property = property.map(value_to_string).transpose()?;
        let multi_value = &mut self.element(&groups[1]).properties.multi_value;
        multi_value.extend(property);
        if template == "Inspector-PropertyGridEditor" {
            multi_value.push("defaultValue".into());
        }
        Ok(())
    }

    /// Where an editor of an element has the path of its property.
    fn property_path_of(&self, groups: &[String], template: &str) -> String {
        let option = match template {
            "Inspector-RequiredValidatorEditor" => "configurationOptions.validationErrorMessage.",
            _ => "",
        };
        format!(
            "formElementsDefinition.{}.formEditor.editors.{}.{option}propertyPath",
            groups[1], groups[2]
        )
    }

    fn add_creatable_collections(&mut self, groups: &[String], template: &str) -> Result<()> {
        let editor = format!(
            "formElementsDefinition.{}.formEditor.editors.{}",
            groups[1], groups[2]
        );
        let name = match template {
            "Inspector-FinishersEditor" => "finishers",
            "Inspector-ValidatorsEditor" | "Inspector-RequiredValidatorEditor" => "validators",
            _ => return Ok(()),
        };
        let mut identifiers = Vec::new();
        if template == "Inspector-RequiredValidatorEditor" {
            let path = format!("{editor}.validatorIdentifier");
            identifiers.extend(value_at_path(self.prototype, &path));
        } else if let Some(Value::Array(options)) =
            value_at_path(self.prototype, &format!("{editor}.selectOptions"))
        {
            let values = options
                .values()
                .filter_map(as_array)
                .filter_map(|option| isset(option, "value"));
            identifiers.extend(values.filter(|value| value.to_bool()));
        }
        for identifier in identifiers {
            let collection = (name.to_owned(), value_to_string(identifier)?);
            let collections = &mut self.element(&groups[1]).collections;
            collections.entry(collection).or_default().is_creatable = true;
        }
        Ok(())
    }

    fn add_select_option(&mut self, groups: &[String], value: &Value) -> Result<()> {
        let template = self.text(&format!(
            "formElementsDefinition.{}.formEditor.editors.{}.templateName",
            groups[1], groups[2]
        ))?;
        let property = match template.as_str() {
            "Inspector-FinishersEditor" => "_finishers".to_owned(),
            "Inspector-ValidatorsEditor" => "_validators".to_owned(),
            template => self.text(&self.property_path_of(groups, template))?,
        };
        let properties = &mut self.element(&groups[1]).properties;
        properties.add_option(&property, value);
        Ok(())
    }

    fn add_creatable_element(&mut self, name: &str, group: &Value) {
        let sorting = format!("formElementsDefinition.{name}.formEditor.groupSorting");
        let groups = self
            .prototype
            .array_at(&["formEditor", "formElementGroups"]);
        let is_known = |group: &str| {
            groups.is_some_and(|groups| groups.keys().any(|key| key_string(key) == group))
        };
        let is_creatable = value_at_path(self.prototype, &sorting).is_some()
            && group.as_str().is_some_and(is_known);
        self.element(name).properties.is_creatable = is_creatable;
    }

    fn add_collection_editor(&mut self, path: &str, value: &Value, template: &str) -> Result<()> {
        if let Some(groups) = captures(
            &format!(r"{COLLECTION_EDITORS}(propertyPath|.*\.propertyPath)$"),
            path,
        ) {
            let collection = self.collection(&groups)?;
            let value = value_to_string(value)?;
            let collections = &mut self.element(&groups[1]).collections;
            collections.entry(collection).or_default().paths.push(value);
        }
        let property_path = |groups: &[String]| {
            format!(
                "formElementsDefinition.{}.formEditor.propertyCollections.{}.{}.editors.{}.propertyPath",
                groups[1], groups[2], groups[3], groups[4]
            )
        };
        if let Some(groups) = captures(&format!("{COLLECTION_EDITORS}templateName$"), path) {
            match template {
                "Inspector-PropertyGridEditor" | "Inspector-MultiSelectEditor" => {
                    let property = self.text(&property_path(&groups))?;
                    let collection = self.collection(&groups)?;
                    let collections = &mut self.element(&groups[1]).collections;
                    let multi_value = &mut collections.entry(collection).or_default().multi_value;
                    multi_value.push(property);
                    if template == "Inspector-PropertyGridEditor" {
                        multi_value.push("defaultValue".into());
                    }
                }
                "Inspector-CountrySelectEditor" | "Inspector-ValidationErrorMessageEditor" => {
                    let property = self.text(&property_path(&groups))?;
                    let element = self.element(&groups[1]);
                    element.properties.multi_value.push(property);
                }
                _ => {}
            }
        }
        if let Some(groups) = captures(
            &format!(r"{COLLECTION_EDITORS}selectOptions\.([\d]+)\.value$"),
            path,
        ) {
            let property = self.text(&property_path(&groups))?;
            let collection = self.collection(&groups)?;
            let properties = self.setup.collections.entry(collection).or_default();
            properties.add_option(&property, value);
        }
        Ok(())
    }
}

impl Properties {
    fn add_option(&mut self, property: &str, value: &Value) {
        let options = self.select_options.entry(property.to_owned()).or_default();
        options.untranslated.push(value.clone());
    }

    fn set_default(&mut self, property: &str, value: &Value) {
        let default = Values {
            untranslated: vec![value.clone()],
            ..Values::default()
        };
        self.predefined_defaults
            .insert(property.to_owned(), default);
    }

    fn translate(&mut self, translator: &Translator) -> Result<()> {
        let options = self.select_options.values_mut();
        for values in options.chain(self.predefined_defaults.values_mut()) {
            let translated = values.untranslated.iter();
            let translated = translated.map(|value| translator.value(value));
            values.translated = translated.collect::<Result<_>>()?;
        }
        Ok(())
    }

    /// `isPropertyDefinedInFormEditorSetup()`.
    fn offers(&self, property: &str) -> bool {
        self.paths.iter().any(|path| path == property)
            || self
                .multi_value
                .iter()
                .any(|path| property.starts_with(path))
    }

    /// `getBasePropertyPathFromMultiValue…()`.
    fn base_path<'p>(&'p self, property: &'p str) -> &'p str {
        self.multi_value.iter().fold(property, |property, path| {
            match property.starts_with(path.as_str()) {
                true => path,
                false => property,
            }
        })
    }
}

impl<'e> EditorSetup<'e> {
    pub(super) fn new(extbase: &'e Extbase, prototype: &Array) -> Result<Self> {
        if has_hooks(extbase) {
            return Err(Error::unsupported(
                "the hook buildFormDefinitionValidationConfiguration of ext/form",
            ));
        }
        let files = prototype.array_at(&["formEditor", "translationFiles"]);
        let translator = Translator::new(extbase, &files.cloned().unwrap_or_default())?;
        let mut builder = Builder {
            prototype,
            setup: Self {
                elements: HashMap::new(),
                collections: HashMap::new(),
                translator,
            },
        };
        for (path, value) in flatten_plain(prototype).iter() {
            builder.add(&key_string(path), value)?;
        }
        let mut setup = builder.setup;
        for element in setup.elements.values_mut() {
            element.properties.translate(&setup.translator)?;
        }
        for properties in setup.collections.values_mut() {
            properties.translate(&setup.translator)?;
        }
        Ok(setup)
    }

    fn element(&self, subject: &Subject) -> Option<&Element> {
        self.elements.get(&subject.element_type)
    }

    /// `isFormElementTypeCreatableByFormEditor()`.
    pub(super) fn is_creatable_element(&self, subject: &Subject) -> bool {
        let element = self.element(subject);
        subject.element_type == "Form"
            || element.is_some_and(|element| element.properties.is_creatable)
    }

    /// `isPropertyCollectionElementIdentifierCreatableByFormEditor()`.
    pub(super) fn is_creatable_collection(&self, subject: &Subject) -> bool {
        self.offered(subject)
            .is_some_and(|properties| properties.is_creatable)
    }

    /// What the element offers for itself, or for its finisher or validator.
    fn offered(&self, subject: &Subject) -> Option<&Properties> {
        let element = self.element(subject)?;
        match &subject.collection {
            Some(collection) => element.collections.get(collection),
            None => Some(&element.properties),
        }
    }

    /// Where the allowed values and defaults are.
    fn values(&self, subject: &Subject) -> Option<&Properties> {
        match &subject.collection {
            Some(collection) => self.collections.get(collection),
            None => Some(&self.element(subject)?.properties),
        }
    }

    pub(super) fn offers(&self, subject: &Subject, property: &str) -> bool {
        self.offered(subject)
            .is_some_and(|properties| properties.offers(property))
    }

    /// Whether the value is one of those the editor offers, in any language; `None` without a list.
    pub(super) fn allows(
        &self,
        subject: &Subject,
        property: &str,
        value: &Value,
    ) -> Result<Option<bool>> {
        let Some(options) = self.values(subject).and_then(|properties| {
            let property = properties.base_path(property);
            properties.select_options.get(property)
        }) else {
            return Ok(None);
        };
        let has = |values: &[Value]| {
            let mut values = values.iter();
            values.any(|allowed| typo3_php::compare::identical(allowed, value))
        };
        if has(&options.translated) || has(&options.untranslated) {
            return Ok(Some(true));
        }
        for option in &options.untranslated {
            if self.is_translation(option, value)? {
                return Ok(Some(true));
            }
        }
        Ok(Some(false))
    }

    /// Whether the value is the default of a new element, in any language; `Err` has the default.
    pub(super) fn is_default(
        &self,
        subject: &Subject,
        property: &str,
        value: &Value,
    ) -> Result<Option<std::result::Result<(), Value>>> {
        let default = self
            .values(subject)
            .and_then(|properties| properties.predefined_defaults.get(property));
        let default = default.filter(|default| !default.translated[0].is_null());
        let Some(default) = default else {
            return Ok(None);
        };
        let translated = &default.translated[0];
        let is_default = typo3_php::compare::identical(translated, value)
            || translated.as_str().is_some()
                && self.is_translation(&default.untranslated[0], value)?;
        Ok(Some(match is_default {
            true => Ok(()),
            false => Err(translated.clone()),
        }))
    }

    /// `getAllBackendTranslationsForTranslationKey()`.
    fn is_translation(&self, key: &Value, value: &Value) -> Result<bool> {
        let Some(key) = key.as_str() else {
            return Ok(false);
        };
        let translations = self.translator.all_languages(key)?;
        let mut translations = translations.values();
        Ok(translations.any(|label| typo3_php::compare::identical(label, value)))
    }
}

fn has_hooks(extbase: &Extbase) -> bool {
    let variables = extbase.services().configuration_variables();
    let path = [
        "SC_OPTIONS",
        "ext/form",
        "buildFormDefinitionValidationConfiguration",
    ];
    variables.at(&path).is_some_and(Value::to_bool)
}
