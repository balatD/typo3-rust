//! `Reflection\ObjectAccess`. Not ported yet.

use typo3_php::{Array, Value};

use crate::{Error, Result};

/// Reads and writes properties through getters, setters, adders and public properties.
pub struct ObjectAccess;

impl ObjectAccess {
    /// `getProperty()`: fails with a `PropertyNotAccessibleException` (1476109666).
    pub fn get_property(subject: &Value, property_name: &str) -> Result<Value> {
        let _ = (subject, property_name);
        Err(Error::unsupported("ObjectAccess::getProperty()"))
    }

    /// `getPropertyPath()`.
    pub fn get_property_path(subject: &Value, property_path: &str) -> Result<Value> {
        let _ = (subject, property_path);
        Err(Error::unsupported("ObjectAccess::getPropertyPath()"))
    }

    /// `setProperty()` of an object: whether the property could be set.
    pub fn set_property(subject: &Value, property_name: &str, value: Value) -> Result<bool> {
        let _ = (subject, property_name, value);
        Err(Error::unsupported("ObjectAccess::setProperty()"))
    }

    /// `getGettableProperties()`.
    pub fn get_gettable_properties(subject: &Value) -> Result<Array> {
        let _ = subject;
        Err(Error::unsupported("ObjectAccess::getGettableProperties()"))
    }
}
