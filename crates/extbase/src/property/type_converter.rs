//! `TypeConverterInterface`.

use std::rc::Rc;

use typo3_php::{Array, Value};

use super::PropertyMappingConfiguration;
use crate::error::Message;
use crate::{Extbase, Result};

/// What `convertFrom()` returns.
pub enum Converted {
    Value(Value),
    /// The conversion failed, with a message for the user.
    Error(Rc<Message>),
}

/// A type converter. Which source and target types it takes with which priority is its
/// registration (the `extbase.type_converter` tag).
pub trait TypeConverter {
    /// The source types, e.g. "string" and "array".
    fn source_types(&self) -> &[&str];

    /// The target type: a simple type, class or interface.
    fn target_type(&self) -> &str;

    fn priority(&self) -> i64;

    /// `getTargetTypeForSource()`.
    fn target_type_for_source(
        &self,
        source: &Value,
        original_target_type: &str,
        configuration: &PropertyMappingConfiguration,
        extbase: &Extbase,
    ) -> Result<String> {
        let _ = (source, configuration, extbase);
        Ok(original_target_type.to_owned())
    }

    /// `getSourceChildPropertiesToBeConverted()`.
    fn source_child_properties(&self, source: &Value) -> Result<Array> {
        let _ = source;
        Ok(Array::new())
    }

    /// `getTypeOfChildProperty()`.
    fn type_of_child_property(
        &self,
        target_type: &str,
        property: &str,
        configuration: &PropertyMappingConfiguration,
        extbase: &Extbase,
    ) -> Result<String> {
        let _ = (target_type, property, configuration, extbase);
        Ok(String::new())
    }

    /// `convertFrom()`.
    fn convert_from(
        &self,
        source: &Value,
        target_type: &str,
        converted_child_properties: &Array,
        configuration: &PropertyMappingConfiguration,
        extbase: &Extbase,
    ) -> Result<Converted>;
}
