//! `TYPO3\CMS\Extbase\Property`: `PropertyMapper`, `PropertyMappingConfiguration`,
//! `TypeConverterRegistry` and the converters of `TypeConverter\`. Not ported yet.

mod configuration;
mod type_converter;

use std::rc::{Rc, Weak};

use typo3_php::Value;

pub use configuration::PropertyMappingConfiguration;
pub use type_converter::{Converted, TypeConverter};

use crate::error::ErrorResult;
use crate::{Error, Extbase, Result};

/// Converts request arguments to objects and simple types.
pub struct PropertyMapper {
    #[allow(dead_code)]
    extbase: Weak<Extbase>,
}

impl PropertyMapper {
    pub(crate) fn new(extbase: Weak<Extbase>) -> Self {
        Self { extbase }
    }

    /// `convert()`. Null when the conversion failed with a message, see
    /// [`PropertyMapper::messages`]; a missing object throws a `TargetNotFoundException`. Without
    /// configuration nothing but the identity of an object may be mapped.
    pub fn convert(
        &self,
        source: &Value,
        target_type: &str,
        configuration: Option<&PropertyMappingConfiguration>,
    ) -> Result<Value> {
        let _ = (source, target_type, configuration);
        Err(Error::unsupported("the Extbase property mapper"))
    }

    /// `getMessages()` of the last mapping.
    pub fn messages(&self) -> Rc<ErrorResult> {
        ErrorResult::new()
    }

    /// `resetMessages()`.
    pub fn reset_messages(&self) {}
}
