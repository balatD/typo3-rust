//! `PropertyMappingConfiguration`. Not ported yet.

use typo3_php::Value;

use crate::{Error, Result};

/// Which properties may be mapped and with which converter options. The default allows none.
#[derive(Clone, Default)]
pub struct PropertyMappingConfiguration {
    _private: (),
}

fn unsupported<T>(method: &str) -> Result<T> {
    Err(Error::unsupported(format!(
        "the property mapping configuration: {method}()"
    )))
}

impl PropertyMappingConfiguration {
    /// `PropertyMappingConfigurationBuilder::build()`: the converter options for creating and
    /// changing objects are off.
    pub fn build() -> Self {
        Self::default()
    }

    /// `allowProperties()`.
    pub fn allow_properties(&mut self, names: &[&str]) -> Result<&mut Self> {
        let _ = names;
        unsupported("allowProperties")
    }

    /// `allowAllProperties()`.
    pub fn allow_all_properties(&mut self) -> Result<&mut Self> {
        unsupported("allowAllProperties")
    }

    /// `skipUnknownProperties()`.
    pub fn skip_unknown_properties(&mut self) -> Result<&mut Self> {
        unsupported("skipUnknownProperties")
    }

    /// `setTypeConverterOption()`.
    pub fn set_type_converter_option(
        &mut self,
        converter: &str,
        option: &str,
        value: Value,
    ) -> Result<&mut Self> {
        let _ = (converter, option, value);
        unsupported("setTypeConverterOption")
    }

    /// `getConfigurationValue()`.
    pub fn configuration_value(&self, converter: &str, option: &str) -> Result<Value> {
        let _ = (converter, option);
        unsupported("getConfigurationValue")
    }

    /// `forProperty()`: the configuration of a property path, created if needed.
    pub fn for_property(&mut self, path: &str) -> Result<&mut Self> {
        let _ = path;
        unsupported("forProperty")
    }
}
