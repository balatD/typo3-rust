//! `FormDefinition`: the root of the form with what all its elements share.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use typo3_extbase::reflection::ObjectAccess;
use typo3_extbase::{Error, Extbase, Result};
use typo3_fluid_typo3::php::value_to_string;
use typo3_page_renderer::util::merge_recursive_with_overrule;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Value};

use super::class::finisher_class;
use super::{
    ElementKind, ProcessingRule, Renderable, assert_keys, duplicate_element, element_class,
    entries, finisher_not_found, form_exception, identifier_not_valid, string, type_error,
    type_not_found, validator_not_found,
};
use crate::array::{isset, set_value_by_path};
use crate::class;
use crate::elements::FormClass;
use crate::finisher::ConfiguredFinisher;

/// The definitions of a prototype.
struct Prototype {
    types: Array,
    validators: Array,
    finishers: Array,
}

pub struct FormDefinition {
    this: Weak<FormDefinition>,
    extbase: Rc<Extbase>,
    root: Rc<Renderable>,
    prototype: Prototype,
    persistence_identifier: String,
    renderer_class_name: RefCell<String>,
    finishers: RefCell<Vec<Rc<ConfiguredFinisher>>>,
    processing_rules: RefCell<Vec<(String, Rc<ProcessingRule>)>>,
    elements: RefCell<Vec<Rc<Renderable>>>,
    default_values: RefCell<Array>,
    /// The validators so far by element, so that a repeated one counts once.
    configured_validators: RefCell<Vec<(*const Renderable, Vec<u8>)>>,
}

impl FormDefinition {
    /// `new FormDefinition($identifier, $prototypeConfiguration, 'Form', $persistenceIdentifier)`.
    pub fn new(
        extbase: &Rc<Extbase>,
        identifier: &str,
        prototype: &Array,
        persistence_identifier: &str,
    ) -> Result<Rc<Self>> {
        if identifier.is_empty() {
            return Err(identifier_not_valid(
                1477082503,
                "The given identifier was empty.",
            ));
        }
        let definitions = |name: &str| prototype.array_at(&[name]).cloned().unwrap_or_default();
        let prototype = Prototype {
            types: definitions("formElementsDefinition"),
            validators: definitions("validatorsDefinition"),
            finishers: definitions("finishersDefinition"),
        };
        let form = Rc::new_cyclic(|this: &Weak<Self>| Self {
            this: this.clone(),
            extbase: extbase.clone(),
            root: Renderable::new(this.clone(), Rc::new(FormClass), identifier, "Form"),
            prototype,
            persistence_identifier: persistence_identifier.to_owned(),
            renderer_class_name: RefCell::default(),
            finishers: RefCell::default(),
            processing_rules: RefCell::default(),
            elements: RefCell::default(),
            default_values: RefCell::default(),
            configured_validators: RefCell::default(),
        });
        match form.prototype.types.at(&["Form"]) {
            Some(Value::Array(options)) => form.set_options(&options.clone(), false)?,
            _ => {
                return Err(type_not_found(
                    1474905835,
                    "Type \"Form\" not found. Probably some configuration is missing.",
                ));
            }
        }
        Ok(form)
    }

    pub fn extbase(&self) -> &Rc<Extbase> {
        &self.extbase
    }

    /// The form as a renderable.
    pub fn root(&self) -> &Rc<Renderable> {
        &self.root
    }

    pub fn identifier(&self) -> &str {
        self.root.identifier()
    }

    pub fn rendering_options(&self) -> Array {
        self.root.rendering_options()
    }

    pub fn persistence_identifier(&self) -> &str {
        &self.persistence_identifier
    }

    pub fn renderer_class_name(&self) -> String {
        self.renderer_class_name.borrow().clone()
    }

    pub(super) fn type_definitions(&self) -> &Array {
        &self.prototype.types
    }

    /// `setOptions()`. With `reset` the finishers replace the ones so far.
    pub fn set_options(&self, options: &Array, reset: bool) -> Result<()> {
        if let Some(class) = isset(options, "rendererClassName") {
            let method = class!("Domain\\Model\\FormDefinition::setRendererClassName()");
            *self.renderer_class_name.borrow_mut() = string(class, method, 1, "rendererClassName")?;
        }
        self.root.set_common_options(options)?;
        if isset(options, "finishers").is_some() {
            if reset {
                self.finishers.borrow_mut().clear();
            }
            for finisher in entries(options, "finishers")?.values() {
                let identifier = part(finisher, "identifier").unwrap_or(Value::Null);
                let method = class!("Domain\\Model\\FormDefinition::createFinisher()");
                let identifier = string(&identifier, method, 1, "finisherIdentifier")?;
                let options = match part(finisher, "options") {
                    None => Array::new(),
                    Some(Value::Array(options)) => options,
                    Some(value) => return Err(type_error(method, 2, "options", "array", &value)),
                };
                self.create_finisher(&identifier, &options)?;
            }
        }
        self.root.create_variants(options)?;
        assert_keys(
            options,
            &[
                "rendererClassName",
                "renderingOptions",
                "finishers",
                "formEditor",
                "label",
                "variants",
            ],
        )
    }

    pub fn pages(&self) -> Vec<Rc<Renderable>> {
        self.root.elements()
    }

    pub fn page(&self, index: usize) -> Option<Rc<Renderable>> {
        self.root.children.borrow().get(index).cloned()
    }

    /// `getPageByIndex()`.
    pub fn page_by_index(&self, index: i64) -> Result<Rc<Renderable>> {
        let page = usize::try_from(index)
            .ok()
            .and_then(|index| self.page(index));
        page.ok_or_else(|| {
            form_exception(
                1329233627,
                format!("There is no page with an index of {index}"),
            )
        })
    }

    /// `createPage()`: a page of a type of the prototype, at the end of the form.
    pub fn create_page(&self, identifier: &str, r#type: &str) -> Result<Rc<Renderable>> {
        let Some(Value::Array(definition)) = self.prototype.types.at(&[r#type]) else {
            return Err(type_not_found(
                1474905953,
                format!("Type \"{type}\" not found. Probably some configuration is missing."),
            ));
        };
        let class = isset(definition, "implementationClassName").ok_or_else(|| {
            type_not_found(
                1477083126,
                format!(
                    "The \"implementationClassName\" was not set in type definition \"{type}\"."
                ),
            )
        })?;
        let class = element_class(&self.extbase, &value_to_string(class)?)?;
        if identifier.is_empty() {
            return Err(identifier_not_valid(
                1477082501,
                "The given identifier was empty.",
            ));
        }
        let page = Renderable::new(self.this.clone(), class, identifier, r#type);
        page.set_common_options(definition)?;
        page.create_variants(definition)?;
        assert_keys(
            definition,
            &[
                "implementationClassName",
                "label",
                "renderingOptions",
                "formEditor",
                "variants",
            ],
        )?;
        if page.kind() != ElementKind::Page {
            return Err(Error::new(
                typo3_php::Error::TYPE_ERROR,
                0,
                format!(
                    "{}: Argument #1 ($page) must be of type {}, {} given",
                    class!("Domain\\Model\\FormDefinition::addPage()"),
                    class!("Domain\\Model\\FormElements\\Page"),
                    page.class().class_name()
                ),
            ));
        }
        self.root.add(page.clone())?;
        Ok(page)
    }

    /// `createFinisher()`.
    pub fn create_finisher(&self, identifier: &str, options: &Array) -> Result<()> {
        let definition = self.prototype.finishers.array_at(&[identifier]);
        let class = definition.and_then(|d| isset(d, "implementationClassName"));
        let (Some(definition), Some(class)) = (definition, class) else {
            return Err(finisher_not_found(
                1328709784,
                format!(
                    "The finisher preset identified by \"{identifier}\" could not be found, or the implementationClassName was not specified."
                ),
            ));
        };
        let mut merged = entries(definition, "options")?;
        merge_recursive_with_overrule(&mut merged, options);
        let finisher = finisher_class(&self.extbase, &value_to_string(class)?)?;
        self.finishers
            .borrow_mut()
            .push(Rc::new(ConfiguredFinisher::new(
                identifier, merged, finisher,
            )));
        Ok(())
    }

    pub fn finishers(&self) -> Vec<Rc<ConfiguredFinisher>> {
        self.finishers.borrow().clone()
    }

    pub(super) fn create_validator(
        &self,
        element: &Renderable,
        identifier: &str,
        options: &Array,
    ) -> Result<()> {
        let definition = self.prototype.validators.array_at(&[identifier]);
        let class = definition.and_then(|d| isset(d, "implementationClassName"));
        let (Some(definition), Some(class)) = (definition, class) else {
            return Err(validator_not_found(
                1328710202,
                format!(
                    "The validator preset identified by \"{identifier}\" could not be found, or the implementationClassName was not specified."
                ),
            ));
        };
        let mut merged = entries(definition, "options")?;
        merge_recursive_with_overrule(&mut merged, options);
        let resolver = self.extbase.validator_resolver();
        let validator = resolver.create_validator(&value_to_string(class)?, &merged)?;
        self.processing_rule(element.identifier())
            .add_validator(validator);
        Ok(())
    }

    /// The "validators" of `AbstractRenderable::setOptions()`.
    pub(super) fn create_validators(
        &self,
        element: &Renderable,
        validators: &Array,
        reset: bool,
    ) -> Result<()> {
        let mut known = self.configured_validators.borrow().clone();
        if reset {
            let rule = self.processing_rule(element.identifier());
            rule.validators.borrow_mut().clear();
            known.clear();
        }
        for validator in validators.values() {
            let json = typo3_php::format::json_encode(validator, 0).unwrap_or_default();
            let entry = (std::ptr::from_ref(element), json);
            if known.contains(&entry) {
                continue;
            }
            let method = class!("Domain\\Model\\Renderable\\AbstractRenderable::createValidator()");
            let identifier = part(validator, "identifier").unwrap_or(Value::Null);
            let identifier = string(&identifier, method, 1, "validatorIdentifier")?;
            let options = match part(validator, "options") {
                None => Array::new(),
                Some(Value::Array(options)) => options,
                Some(value) => return Err(type_error(method, 2, "options", "array", &value)),
            };
            self.create_validator(element, &identifier, &options)?;
            known.push(entry);
            self.configured_validators.borrow_mut().clone_from(&known);
        }
        Ok(())
    }

    /// `registerRenderable()`: identifiers of elements are unique in the form.
    pub(super) fn register(&self, element: &Rc<Renderable>) -> Result<()> {
        if self.element(element.identifier()).is_some() {
            return Err(duplicate_element(
                1325663761,
                format!(
                    "A form element with identifier \"{}\" is already part of the form.",
                    element.identifier()
                ),
            ));
        }
        self.elements.borrow_mut().push(element.clone());
        Ok(())
    }

    pub(super) fn unregister(&self, element: &Renderable) {
        if element.is_form_element() {
            self.elements
                .borrow_mut()
                .retain(|known| known.identifier() != element.identifier());
        }
    }

    /// `getElements()`: all elements, however deep.
    pub fn elements(&self) -> Vec<Rc<Renderable>> {
        self.elements.borrow().clone()
    }

    /// `getElementByIdentifier()`.
    pub fn element(&self, identifier: &str) -> Option<Rc<Renderable>> {
        let elements = self.elements.borrow();
        let element = elements.iter().find(|e| e.identifier() == identifier);
        element.cloned()
    }

    /// `getElementDefaultValueByIdentifier()`.
    pub fn default_value(&self, identifier: &str) -> Result<Value> {
        let values = Value::Array(self.default_values.borrow().clone());
        ObjectAccess::get_property_path(&values, identifier)
    }

    /// `addElementDefaultValue()`.
    pub fn set_default_value(&self, identifier: &str, value: Value) -> Result<()> {
        set_value_by_path(&mut self.default_values.borrow_mut(), identifier, value)
    }

    /// `getProcessingRule()`: created on first use.
    pub fn processing_rule(&self, path: &str) -> Rc<ProcessingRule> {
        if let Some(rule) = self.find_processing_rule(path) {
            return rule;
        }
        let rule = Rc::new(ProcessingRule::default());
        self.processing_rules
            .borrow_mut()
            .push((path.to_owned(), rule.clone()));
        rule
    }

    pub(crate) fn find_processing_rule(&self, path: &str) -> Option<Rc<ProcessingRule>> {
        let rules = self.processing_rules.borrow();
        let rule = rules.iter().find(|(known, _)| known == path);
        rule.map(|(_, rule)| rule.clone())
    }
}

/// `$configuration[$name] ?? null` of a finisher or validator.
fn part(configuration: &Value, name: &str) -> Option<Value> {
    match configuration {
        Value::Array(configuration) => isset(configuration, name).cloned(),
        _ => None,
    }
}
