//! `TYPO3\CMS\Extbase\Property`: `PropertyMapper`, `PropertyMappingConfiguration`,
//! `TypeConverterRegistry` and the converters of `TypeConverter\`; with the trusted properties
//! of forms and the file uploads of the MVC part, which decide what reaches the objects.
//!
//! `CoreTypeConverter` has no counterpart: the classes of `TypeInterface` are not declared, so
//! converting to one answers `Unsupported`.

mod configuration;
mod converter;
pub mod file_upload;
mod registry;
pub mod trusted_properties;
mod type_converter;

use std::cell::{OnceCell, RefCell};
use std::rc::{Rc, Weak};

use typo3_php::{Array, Value};

pub use configuration::{PropertyMappingConfiguration, PropertyMappingConfigurationBuilder};
pub use converter::{
    ARRAY_CONVERTER, COUNTRY_CONVERTER, CREATION_ALLOWED, DATE_TIME_CONVERTER, FLOAT_CONVERTER,
    MODIFICATION_ALLOWED, OBJECT_CONVERTER, OVERRIDE_TARGET_TYPE_ALLOWED, ObjectLoader,
    PERSISTENT_OBJECT_CONVERTER, PersistentObjectConverter, TARGET_TYPE,
};
pub(crate) use registry::{is_simple_type, normalize_type};
pub use type_converter::{Converted, TypeConverter};

use crate::error::ErrorResult;
use crate::exception::is_php_error;
use crate::{Error, Extbase, Result};
use registry::TypeConverterRegistry;

/// An exception of `TYPO3\CMS\Extbase\Property\Exception`.
fn exception(class: &str, code: i64, message: impl Into<String>) -> Error {
    Error::new(
        format!("TYPO3\\CMS\\Extbase\\Property\\Exception\\{class}"),
        code,
        message,
    )
}

const TARGET_NOT_FOUND: &str = "TYPO3\\CMS\\Extbase\\Property\\Exception\\TargetNotFoundException";

/// Converts request arguments to objects and simple types.
pub struct PropertyMapper {
    extbase: Weak<Extbase>,
    registry: OnceCell<TypeConverterRegistry>,
    messages: RefCell<Rc<ErrorResult>>,
}

impl PropertyMapper {
    pub(crate) fn new(extbase: Weak<Extbase>) -> Self {
        Self {
            extbase,
            registry: OnceCell::new(),
            messages: RefCell::new(ErrorResult::new()),
        }
    }

    /// `convert()`. Null when the conversion failed with a message, see
    /// [`PropertyMapper::messages`]; a missing object throws a `TargetNotFoundException`. Without
    /// configuration everything may be mapped, see [`PropertyMappingConfigurationBuilder`].
    pub fn convert(
        &self,
        source: &Value,
        target_type: &str,
        configuration: Option<&PropertyMappingConfiguration>,
    ) -> Result<Value> {
        let extbase = self
            .extbase
            .upgrade()
            .ok_or_else(|| Error::unsupported("property mapping after the end of the request"))?;
        let default;
        let configuration = match configuration {
            Some(configuration) => configuration,
            None => {
                default = PropertyMappingConfigurationBuilder::build();
                &default
            }
        };
        // Competing converters fail like the container does it upstream, not as failed mapping.
        self.registry(&extbase)?;
        let mut path = Vec::new();
        match self.map(source, target_type, configuration, &mut path, &extbase) {
            Ok(Converted::Value(value)) => Ok(value),
            Ok(Converted::Error(_)) => Ok(Value::Null),
            Err(Error::Exception(e)) if e.class != TARGET_NOT_FOUND && !is_php_error(&e.class) => {
                Err(Error::new(
                    "TYPO3\\CMS\\Extbase\\Property\\Exception",
                    1297759968,
                    format!(
                        "Exception while property mapping at property path \"{}\": {}",
                        path.join("."),
                        e.message
                    ),
                ))
            }
            Err(error) => Err(error),
        }
    }

    /// `getMessages()`: of all mappings since the last reset.
    pub fn messages(&self) -> Rc<ErrorResult> {
        self.messages.borrow().clone()
    }

    /// `resetMessages()`.
    pub fn reset_messages(&self) {
        *self.messages.borrow_mut() = ErrorResult::new();
    }

    fn registry(&self, extbase: &Extbase) -> Result<&TypeConverterRegistry> {
        if self.registry.get().is_none() {
            let _ = self.registry.set(TypeConverterRegistry::new(extbase)?);
        }
        self.registry
            .get()
            .ok_or_else(|| Error::unsupported("the type converters"))
    }

    /// `doMapping()`. The path keeps the property where an exception was thrown.
    fn map(
        &self,
        source: &Value,
        target_type: &str,
        configuration: &PropertyMappingConfiguration,
        path: &mut Vec<String>,
        extbase: &Extbase,
    ) -> Result<Converted> {
        let mut target_type = target_type;
        if let Value::Object(object) = source {
            target_type = without_element_type(target_type);
            if object.instance_of(target_type.trim_start_matches('\\')) {
                return Ok(Converted::Value(source.clone()));
            }
        }
        let empty = Value::from("");
        let source = if source.is_null() { &empty } else { source };
        let converter = match configuration.type_converter() {
            Some(converter) => converter.clone(),
            None => self.registry(extbase)?.find(
                source_type(source)?,
                normalize_type(without_element_type(target_type)),
                extbase,
            )?,
        };
        let target_type =
            converter.target_type_for_source(source, target_type, configuration, extbase)?;
        let mut converted = Array::new();
        for (name, value) in converter.source_child_properties(source)?.iter() {
            let name = String::from_utf8_lossy(&crate::domain_object::string(&name.to_value())?)
                .into_owned();
            let name = configuration.target_property_name(&name);
            if configuration.should_skip(name) {
                continue;
            }
            if !configuration.should_map(name) {
                if configuration.should_skip_unknown_properties() {
                    continue;
                }
                return Err(exception(
                    "InvalidPropertyMappingConfigurationException",
                    1355155913,
                    format!(
                        "It is not allowed to map property \"{name}\". You need to use $propertyMappingConfiguration->allowProperties('{name}') to enable mapping of this property."
                    ),
                ));
            }
            let property_type =
                converter.type_of_child_property(&target_type, name, configuration, extbase)?;
            path.push(name.to_owned());
            let value = self.map(
                value,
                &property_type,
                &configuration.configuration_for(name),
                path,
                extbase,
            )?;
            path.pop();
            if let Converted::Value(value) = value {
                converted.insert(name, value);
            }
        }
        let result =
            converter.convert_from(source, &target_type, &converted, configuration, extbase)?;
        if let Converted::Error(error) = &result {
            self.messages()
                .for_property(&path.join("."))
                .add_error(error.clone());
        }
        Ok(result)
    }
}

/// `parseCompositeType()`: "Storage<Element>" to "Storage".
fn without_element_type(composite: &str) -> &str {
    composite.split('<').next().unwrap_or_default()
}

/// `determineSourceType()`.
fn source_type(source: &Value) -> Result<&'static str> {
    Ok(match source {
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Float(_) => "float",
        Value::Int(_) => "integer",
        Value::Bool(_) => "boolean",
        Value::Null | Value::Object(_) => {
            return Err(exception(
                "InvalidSourceException",
                1297773150,
                format!(
                    "The source is not of type string, array, float, integer or boolean, but of type \"{}\"",
                    if source.is_null() { "NULL" } else { "object" }
                ),
            ));
        }
    })
}
