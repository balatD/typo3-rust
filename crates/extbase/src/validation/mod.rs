//! `TYPO3\CMS\Extbase\Validation`: `ValidatorResolver` and the validators of `Validator\`.

mod composite;
mod constraint;
mod object;
mod simple;
mod upload;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use typo3_php::{Array, Key, Value};

pub use composite::{ConjunctionValidator, DisjunctionValidator};
pub use constraint::{Constraint, Violation};
pub use object::{CollectionValidator, GenericObjectValidator, ValidatedInstances};
pub use upload::format_size;

use crate::error::{ErrorResult, Message};
use crate::persistence::OBJECT_STORAGE;
use crate::property::is_simple_type;
use crate::reflection::{Property, ValidatorDefinition, validator_class_name};
use crate::{Error, Extbase, Result, translation};

/// The name of a validator of Extbase.
macro_rules! class {
    ($name:literal) => {
        concat!("TYPO3\\CMS\\Extbase\\Validation\\Validator\\", $name)
    };
}

pub(crate) const CONSTRAINT_DECORATING_VALIDATOR: &str = class!("ConstraintDecoratingValidator");
const COLLECTION_VALIDATOR: &str = class!("CollectionValidator");
const EXCEPTIONS: &str = "TYPO3\\CMS\\Extbase\\Validation\\Exception\\";

/// `ValidatorInterface`. The options come with each call; what else a validator keeps between
/// calls is up to it. Most validators implement [`AbstractValidator`] instead.
pub trait Validator {
    /// `setOptions()`: the options completed with the defaults, or an exception for wrong ones.
    fn set_options(&self, options: &Array) -> Result<Array> {
        Ok(options.clone())
    }

    /// `validate()` after `setOptions()`.
    fn validate(
        &self,
        value: &Value,
        options: &Array,
        extbase: &Extbase,
    ) -> Result<Rc<ErrorResult>>;

    /// Whether it is an `ObjectValidatorInterface`.
    fn is_object_validator(&self) -> bool {
        false
    }

    /// `ObjectValidatorInterface::setValidatedInstancesContainer()`.
    fn set_validated_instances(&self, instances: &ValidatedInstances) {
        let _ = instances;
    }
}

/// An entry of `$supportedOptions`.
pub struct SupportedOption {
    pub name: &'static str,
    pub default: Value,
    pub required: bool,
}

impl SupportedOption {
    pub fn new(name: &'static str, default: impl Into<Value>) -> Self {
        Self {
            name,
            default: default.into(),
            required: false,
        }
    }

    pub fn required(mut self) -> Self {
        self.required = true;
        self
    }
}

/// `AbstractValidator`: implementing it makes a [`Validator`].
pub trait AbstractValidator {
    /// `$acceptsEmptyValues`: null and "" are valid without asking [`Self::is_valid`].
    fn accepts_empty_values(&self) -> bool {
        true
    }

    /// `$supportedOptions`; other options are refused.
    fn supported_options(&self) -> Vec<SupportedOption> {
        Vec::new()
    }

    /// `isValid()`: adds errors to the validation.
    fn is_valid(&self, value: &Value, validation: &Validation) -> Result<()>;
}

/// What `isValid()` finds in `$this`.
pub struct Validation<'a> {
    pub result: Rc<ErrorResult>,
    pub options: &'a Array,
    pub extbase: &'a Extbase,
}

impl Validation<'_> {
    /// `$this->options[$name]`, null if it is not set.
    pub fn option(&self, name: &str) -> &Value {
        self.options.get(&Key::from(name)).unwrap_or(&Value::Null)
    }

    /// `addError()`.
    pub fn add_error(&self, message: impl Into<String>, code: i64) {
        self.add_error_with(message, code, Array::new());
    }

    /// `addError()` with arguments for the placeholders of the message.
    pub fn add_error_with(&self, message: impl Into<String>, code: i64, arguments: Array) {
        self.result
            .add_error(Message::validation_error(message, code).with_arguments(arguments));
    }

    /// `translateErrorMessage()`.
    pub fn translate(&self, key: &str, extension_name: &str, arguments: &Array) -> Result<String> {
        translation::translate_error_message(self.extbase, key, extension_name, arguments)
    }

    /// The translation of the message an option names, or of the default label (a key of the
    /// labels of Extbase).
    fn message(&self, option: &str, label: &str, arguments: &Array) -> Result<String> {
        let label = format!("LLL:EXT:extbase/Resources/Private/Language/locallang.xlf:{label}");
        let key = match self.option(option) {
            Value::Null => &label,
            Value::String(key) => &String::from_utf8_lossy(key).into_owned(),
            _ => {
                return Err(Error::unsupported(format!(
                    "the validator option {option} that is no string"
                )));
            }
        };
        self.translate(key, "", arguments)
    }
}

/// `isEmpty()`.
fn is_empty(value: &Value) -> bool {
    value.is_null() || value.as_str() == Some("")
}

fn invalid_options(code: i64, message: impl Into<String>) -> Error {
    Error::new(
        format!("{EXCEPTIONS}InvalidValidationOptionsException"),
        code,
        message,
    )
}

/// `initializeDefaultOptions()` with the codes of its exceptions.
fn complete_options(
    options: &Array,
    supported: Vec<SupportedOption>,
    codes: [i64; 2],
) -> Result<Array> {
    let unsupported: Vec<String> = options
        .keys()
        .filter(|key| !supported.iter().any(|o| Key::from(o.name) == **key))
        .map(|key| match key {
            Key::Int(int) => int.to_string(),
            Key::String(name) => String::from_utf8_lossy(name).into_owned(),
        })
        .collect();
    if !unsupported.is_empty() {
        return Err(invalid_options(
            codes[0],
            format!(
                "Unsupported validation option(s) found: {}",
                unsupported.join(", ")
            ),
        ));
    }
    let mut completed = Array::new();
    for option in supported {
        let given = options.get(&Key::from(option.name));
        if option.required && given.is_none() {
            return Err(invalid_options(
                codes[1],
                format!("Required validation option not set: {}", option.name),
            ));
        }
        completed.insert(option.name, given.cloned().unwrap_or(option.default));
    }
    Ok(completed)
}

impl<T: AbstractValidator> Validator for T {
    fn set_options(&self, options: &Array) -> Result<Array> {
        complete_options(options, self.supported_options(), [1379981890, 1379981891])
    }

    fn validate(
        &self,
        value: &Value,
        options: &Array,
        extbase: &Extbase,
    ) -> Result<Rc<ErrorResult>> {
        let validation = Validation {
            result: ErrorResult::new(),
            options,
            extbase,
        };
        if !self.accepts_empty_values() || !is_empty(value) {
            self.is_valid(value, &validation)?;
        }
        Ok(validation.result)
    }
}

/// A validator with its options, as `createValidator()` returns it.
#[derive(Clone)]
pub struct ConfiguredValidator {
    pub class_name: String,
    pub validator: Rc<dyn Validator>,
    pub options: Array,
}

impl ConfiguredValidator {
    /// `new $class()` with `setOptions()`.
    pub fn new(class: &str, validator: Rc<dyn Validator>, options: &Array) -> Result<Self> {
        Ok(Self {
            class_name: class.to_owned(),
            options: validator.set_options(options)?,
            validator,
        })
    }

    pub fn validate(&self, value: &Value, extbase: &Extbase) -> Result<Rc<ErrorResult>> {
        self.validator.validate(value, &self.options, extbase)
    }
}

/// The validators of Extbase, `None` for other classes.
fn built_in(class: &str) -> Option<Rc<dyn Validator>> {
    Some(match class {
        class!("AlphanumericValidator") => Rc::new(simple::Alphanumeric),
        class!("BooleanValidator") => Rc::new(simple::Boolean),
        COLLECTION_VALIDATOR => Rc::new(CollectionValidator::default()),
        class!("ConjunctionValidator") => Rc::new(ConjunctionValidator::default()),
        class!("DateTimeValidator") => Rc::new(simple::DateTime),
        class!("DisjunctionValidator") => Rc::new(DisjunctionValidator::default()),
        class!("EmailAddressValidator") => Rc::new(simple::EmailAddress),
        class!("FileExtensionMimeTypeConsistencyValidator") => {
            Rc::new(upload::FileExtensionMimeTypeConsistency)
        }
        class!("FileExtensionValidator") => Rc::new(upload::FileExtension),
        class!("FileNameValidator") => Rc::new(upload::FileName),
        class!("FileSizeValidator") => Rc::new(upload::FileSize),
        class!("FloatValidator") => Rc::new(simple::Float),
        class!("GenericObjectValidator") => Rc::new(GenericObjectValidator::default()),
        class!("ImageDimensionsValidator") => Rc::new(upload::ImageDimensions),
        class!("IntegerValidator") => Rc::new(simple::Integer),
        class!("MimeTypeValidator") => Rc::new(upload::MimeType),
        class!("NotEmptyValidator") => Rc::new(simple::NotEmpty),
        class!("NumberRangeValidator") => Rc::new(simple::NumberRange),
        class!("NumberValidator") => Rc::new(simple::Number),
        class!("RegularExpressionValidator") => Rc::new(simple::RegularExpression),
        class!("StringLengthValidator") => Rc::new(simple::StringLength),
        class!("StringValidator") => Rc::new(simple::StringType),
        class!("TextValidator") => Rc::new(simple::Text),
        class!("UrlValidator") => Rc::new(simple::Url),
        _ => return None,
    })
}

/// Creates validators by name and the base validators of model classes.
pub struct ValidatorResolver {
    extbase: Weak<Extbase>,
    base_validators: RefCell<HashMap<String, ConjunctionValidator>>,
}

impl ValidatorResolver {
    pub(crate) fn new(extbase: Weak<Extbase>) -> Self {
        Self {
            extbase,
            base_validators: RefCell::new(HashMap::new()),
        }
    }

    fn extbase(&self) -> Result<Rc<Extbase>> {
        self.extbase
            .upgrade()
            .ok_or_else(|| Error::unsupported("validation after the end of the request"))
    }

    /// `createValidator()` by class or short name: Extbase's own validators or one of an
    /// extension.
    pub fn create_validator(&self, class: &str, options: &Array) -> Result<ConfiguredValidator> {
        let class = validator_class_name(class);
        let extbase = self.extbase()?;
        let validator = match built_in(&class) {
            Some(validator) => validator,
            None if class.starts_with(class!("")) && !extbase.registry().has_validator(&class) => {
                return Err(Error::new(
                    format!("{EXCEPTIONS}NoSuchValidatorException"),
                    1365799920,
                    format!("Validator class {class} does not exist"),
                ));
            }
            None => extbase.registry().validator(&class)?,
        };
        ConfiguredValidator::new(&class, validator, options)
    }

    /// The validator of a `#[Validate]` attribute or a constraint of symfony/validator.
    pub(crate) fn create_defined_validator(
        &self,
        definition: &ValidatorDefinition,
    ) -> Result<ConfiguredValidator> {
        match &definition.constraint {
            Some(constraint) => ConfiguredValidator::new(
                CONSTRAINT_DECORATING_VALIDATOR,
                Rc::new(constraint::ConstraintDecoratingValidator(
                    constraint.clone(),
                )),
                &Array::new(),
            ),
            None => self.create_validator(&definition.class_name, &definition.options),
        }
    }

    /// `getBaseValidatorConjunction()`: what `#[Validate]` of the properties of a class demands,
    /// also of the objects it refers to; empty for simple types. The validators are created once,
    /// they remember the objects they validated.
    pub fn get_base_validator_conjunction(&self, target: &str) -> Result<ConjunctionValidator> {
        let target = target.trim_start_matches('\\');
        if let Some(known) = self.base_validators.borrow().get(target) {
            return Ok(known.clone());
        }
        // A class that refers to itself finds the empty conjunction meanwhile.
        self.base_validators
            .borrow_mut()
            .insert(target.to_owned(), ConjunctionValidator::default());
        let built = match self.build(target) {
            Ok(built) => built,
            Err(error) => {
                self.base_validators.borrow_mut().remove(target);
                return Err(error);
            }
        };
        self.base_validators
            .borrow_mut()
            .insert(target.to_owned(), built.clone());
        Ok(built)
    }

    /// `buildBaseValidatorConjunction()`.
    fn build(&self, target: &str) -> Result<ConjunctionValidator> {
        let mut conjunction = ConjunctionValidator::default();
        let extbase = self.extbase()?;
        if is_simple_type(target) || is_without_validators(target, &extbase) {
            return Ok(conjunction);
        }
        let schema = extbase.class_schema(target)?;
        let validator = Rc::new(GenericObjectValidator::default());
        for property in schema.properties() {
            for of_property in self.property_validators(target, property, &extbase)? {
                validator.add_property_validator(property.name(), of_property);
            }
        }
        if !validator.is_empty() {
            conjunction.add_validator(ConfiguredValidator::new(
                class!("GenericObjectValidator"),
                validator,
                &Array::new(),
            )?);
        }
        Ok(conjunction)
    }

    fn property_validators(
        &self,
        target: &str,
        property: &Property,
        extbase: &Extbase,
    ) -> Result<Vec<ConfiguredValidator>> {
        let mut validators = Vec::new();
        let Some(primary) = property.primary_type() else {
            return Err(Error::new(
                "InvalidArgumentException",
                1363778104,
                format!(
                    "There is no @var annotation or type declaration for property \"{}\" in class \"{target}\".",
                    property.name()
                ),
            ));
        };
        let class = primary.name();
        if !is_simple_type(class) && !property.is_transient() {
            if let Some(element) = property.primary_collection_value_type() {
                let options = [("elementType", element.name())].into_iter().collect();
                validators.push(self.create_validator(COLLECTION_VALIDATOR, &options)?);
            } else if primary.class_name.is_some() && !is_singleton(class, extbase)? {
                let conjunction = self.get_base_validator_conjunction(class)?;
                if !conjunction.validators.is_empty() {
                    validators.push(ConfiguredValidator::new(
                        class!("ConjunctionValidator"),
                        Rc::new(conjunction),
                        &Array::new(),
                    )?);
                }
            }
        }
        for definition in property.validators() {
            validators.push(self.create_defined_validator(definition)?);
        }
        Ok(validators)
    }
}

/// Classes of PHP and TYPO3 without `#[Validate]` attributes, for which there is no schema.
fn is_without_validators(class: &str, extbase: &Extbase) -> bool {
    !extbase.registry().has_class(class)
        && (extbase.registry().enumeration(class).is_some()
            || class.starts_with("TYPO3\\CMS\\Core\\")
            || matches!(
                class,
                "DateTime"
                    | "DateTimeImmutable"
                    | "DateTimeInterface"
                    | "object"
                    | "mixed"
                    | "iterable"
                    | OBJECT_STORAGE
            ))
}

fn is_singleton(class: &str, extbase: &Extbase) -> Result<bool> {
    Ok(extbase.registry().has_class(class)
        && extbase
            .class_schema(class)?
            .is_a("TYPO3\\CMS\\Core\\SingletonInterface"))
}
