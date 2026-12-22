//! `GenericObjectValidator` and `CollectionValidator`.
//!
//! Upstream keeps the current result in a property of the validator, which a nested validation
//! with the same validator replaces. Models with a collection of their own class therefore lose
//! errors: an object without title is valid if it contains a valid object. The port keeps that.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use indexmap::IndexMap;
use typo3_php::{Array, Key, Object, Value};

use super::{ConfiguredValidator, SupportedOption, Validator, complete_options, is_empty};
use crate::error::{ErrorResult, Message};
use crate::persistence::ObjectStorage;
use crate::reflection::{ObjectAccess, ucfirst};
use crate::{Error, Extbase, Result};

/// `spl_object_id()`, also the key `foreach` gives the objects of an object storage.
fn object_id(object: &Rc<dyn Object>) -> usize {
    Rc::as_ptr(object).cast::<()>() as usize
}

/// `$validatedInstancesContainer`: the objects that need no further validation.
#[derive(Clone, Default)]
pub struct ValidatedInstances(Rc<RefCell<HashMap<usize, Rc<dyn Object>>>>);

impl ValidatedInstances {
    /// Whether the object is new to the container, which has it from now on.
    fn insert(&self, object: &Rc<dyn Object>) -> bool {
        self.0
            .borrow_mut()
            .insert(object_id(object), object.clone())
            .is_none()
    }
}

/// What both validators keep of their `AbstractGenericObjectValidator`.
#[derive(Default)]
struct State {
    instances: RefCell<Option<ValidatedInstances>>,
    result: RefCell<Option<Rc<ErrorResult>>>,
}

impl State {
    fn start(&self) {
        *self.result.borrow_mut() = Some(ErrorResult::new());
    }

    fn result(&self) -> Result<Rc<ErrorResult>> {
        self.result.borrow().clone().ok_or_else(|| {
            Error::new(
                typo3_php::Error::ERROR,
                0,
                "Typed property TYPO3\\CMS\\Extbase\\Validation\\Validator\\AbstractValidator::$result must not be accessed before initialization",
            )
        })
    }

    fn instances(&self) -> ValidatedInstances {
        self.instances
            .borrow_mut()
            .get_or_insert_with(ValidatedInstances::default)
            .clone()
    }
}

/// Validates the properties of an object; an object counts only once.
#[derive(Default)]
pub struct GenericObjectValidator {
    validators: RefCell<IndexMap<String, Vec<ConfiguredValidator>>>,
    state: State,
}

impl GenericObjectValidator {
    /// `addPropertyValidator()`.
    pub fn add_property_validator(&self, property: &str, validator: ConfiguredValidator) {
        self.validators
            .borrow_mut()
            .entry(property.to_owned())
            .or_default()
            .push(validator);
    }

    pub(super) fn is_empty(&self) -> bool {
        self.validators.borrow().is_empty()
    }

    /// `checkProperty()`.
    fn check_property(
        &self,
        value: &Value,
        validators: &[ConfiguredValidator],
        property: &str,
        extbase: &Extbase,
    ) -> Result<()> {
        let mut result: Option<Rc<ErrorResult>> = None;
        for validator in validators {
            validator
                .validator
                .set_validated_instances(&self.state.instances());
            let current = validator.validate(value, extbase)?;
            if current.has_messages() {
                match &result {
                    None => result = Some(current),
                    Some(result) => result.merge(&current),
                }
            }
        }
        if let Some(result) = result {
            self.state.result()?.for_property(property).merge(&result);
        }
        Ok(())
    }
}

/// `getPropertyValue()`.
fn property_value(object: &Value, property: &str) -> Result<Value> {
    if ObjectAccess::is_property_gettable(object, property)? {
        return ObjectAccess::get_property(object, property);
    }
    let class = match object {
        Value::Object(object) => object.class_name().to_owned(),
        _ => String::new(),
    };
    let method = ucfirst(property);
    Err(Error::new(
        "RuntimeException",
        1546632293,
        format!(
            "Could not get value of property \"{class}::{property}\", make sure the property is either public or has a getter get{method}(), a hasser has{method}() or an isser is{method}()."
        ),
    ))
}

impl Validator for GenericObjectValidator {
    fn set_options(&self, options: &Array) -> Result<Array> {
        complete_options(options, Vec::new(), [1379981890, 1379981891])
    }

    fn validate(&self, value: &Value, _: &Array, extbase: &Extbase) -> Result<Rc<ErrorResult>> {
        if let Value::Object(object) = value
            && !self.state.instances().insert(object)
        {
            return self.state.result();
        }
        self.state.start();
        if is_empty(value) {
            return self.state.result();
        }
        if !matches!(value, Value::Object(_)) {
            let given: Array = [gettype(value)].into_iter().collect();
            self.state.result()?.add_error(
                Message::validation_error("Object expected, %1$s given.", 1241099149)
                    .with_arguments(given),
            );
            return self.state.result();
        }
        let validators = self.validators.borrow().clone();
        for (property, validators) in &validators {
            let property_value = property_value(value, property)?;
            self.check_property(&property_value, validators, property, extbase)?;
        }
        self.state.result()
    }

    fn is_object_validator(&self) -> bool {
        true
    }

    fn set_validated_instances(&self, instances: &ValidatedInstances) {
        *self.state.instances.borrow_mut() = Some(instances.clone());
    }
}

/// `gettype()`.
pub(super) fn gettype(value: &Value) -> &'static str {
    match value {
        Value::Null => "NULL",
        Value::Bool(_) => "boolean",
        Value::Int(_) => "integer",
        Value::Float(_) => "double",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

/// Validates the elements of a collection with one validator (`elementValidator`) or by their
/// class (`elementType`). The results of an object storage have the object ids as property names.
#[derive(Default)]
pub struct CollectionValidator {
    state: State,
}

impl CollectionValidator {
    /// `isValid()`.
    fn check_elements(
        &self,
        elements: Vec<(String, Value)>,
        options: &Array,
        extbase: &Extbase,
    ) -> Result<()> {
        let option = |name: &str| {
            options
                .get(&Key::from(name))
                .and_then(Value::as_str)
                .map(str::to_owned)
        };
        let resolver = extbase.validator_resolver();
        for (index, element) in elements {
            let validator = if let Some(class) = option("elementValidator") {
                resolver.create_validator(&class, &Array::new())?
            } else if let Some(class) = option("elementType") {
                ConfiguredValidator::new(
                    "TYPO3\\CMS\\Extbase\\Validation\\Validator\\ConjunctionValidator",
                    Rc::new(resolver.get_base_validator_conjunction(&class)?),
                    &Array::new(),
                )?
            } else {
                return Ok(());
            };
            if validator.validator.is_object_validator() {
                let instances = self.state.instances.borrow().clone().ok_or_else(|| {
                    let class = &validator.class_name;
                    let declaring = if class.ends_with("junctionValidator") {
                        "AbstractCompositeValidator"
                    } else {
                        "AbstractGenericObjectValidator"
                    };
                    Error::new(
                        typo3_php::Error::TYPE_ERROR,
                        0,
                        format!(
                            "TYPO3\\CMS\\Extbase\\Validation\\Validator\\{declaring}::setValidatedInstancesContainer(): Argument #1 ($validatedInstancesContainer) must be of type SplObjectStorage, null given"
                        ),
                    )
                })?;
                validator.validator.set_validated_instances(&instances);
            }
            // The place for the result is taken before a nested validation replaces the results.
            let place = self.state.result()?.for_property(&index);
            place.merge(&*validator.validate(&element, extbase)?);
        }
        Ok(())
    }
}

impl Validator for CollectionValidator {
    fn set_options(&self, options: &Array) -> Result<Array> {
        let supported = ["elementValidator", "elementType"];
        complete_options(
            options,
            supported
                .map(|name| SupportedOption::new(name, Value::Null))
                .into(),
            [1379981890, 1379981891],
        )
    }

    fn validate(
        &self,
        value: &Value,
        options: &Array,
        extbase: &Extbase,
    ) -> Result<Rc<ErrorResult>> {
        self.state.start();
        if is_empty(value) {
            return self.state.result();
        }
        let elements = match value {
            Value::Array(array) => array
                .iter()
                .map(|(key, element)| {
                    let key = match key {
                        Key::Int(int) => int.to_string(),
                        Key::String(key) => String::from_utf8_lossy(key).into_owned(),
                    };
                    (key, element.clone())
                })
                .collect(),
            Value::Object(object) => {
                let Some(storage) = ObjectStorage::from_value(value) else {
                    self.state.result()?.add_error(Message::validation_error(
                        "The given subject was not a collection.",
                        1317204797,
                    ));
                    return self.state.result();
                };
                if !storage.is_initialized() || !self.state.instances().insert(object) {
                    return self.state.result();
                }
                storage
                    .to_vec()?
                    .into_iter()
                    .map(|element| {
                        let id = match &element {
                            Value::Object(object) => object_id(object),
                            _ => 0,
                        };
                        (id.to_string(), element)
                    })
                    .collect()
            }
            other => {
                return Err(Error::unsupported(format!(
                    "the CollectionValidator for the type {}",
                    gettype(other)
                )));
            }
        };
        self.check_elements(elements, options, extbase)?;
        self.state.result()
    }

    fn is_object_validator(&self) -> bool {
        true
    }

    fn set_validated_instances(&self, instances: &ValidatedInstances) {
        *self.state.instances.borrow_mut() = Some(instances.clone());
    }
}
