//! `PropertyMappingConfiguration`, `MvcPropertyMappingConfiguration` and
//! `PropertyMappingConfigurationBuilder`.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use indexmap::IndexMap;
use typo3_php::{Array, Key, Value};

use super::TypeConverter;
use super::converter::{
    CREATION_ALLOWED, MODIFICATION_ALLOWED, PERSISTENT_OBJECT_CONVERTER, TARGET_TYPE,
    converter_with_parents,
};
use crate::Result;

const PLACEHOLDER: &str = "*";

/// Which properties may be mapped and with which converter options.
///
/// The default allows neither to map properties nor to create or change persistent objects. It
/// is what the arguments of an action start with; only the trusted properties of the form (see
/// [`super::trusted_properties`]) and the controller open it.
#[derive(Clone, Default)]
pub struct PropertyMappingConfiguration {
    options: HashMap<String, Array>,
    properties: IndexMap<String, PropertyMappingConfiguration>,
    mapping: HashMap<String, String>,
    type_converter: Option<Rc<dyn TypeConverter>>,
    allowed: HashSet<String>,
    skipped: HashSet<String>,
    denied: HashSet<String>,
    skip_unknown: bool,
    map_unknown: bool,
}

/// `PropertyMappingConfigurationBuilder`.
pub struct PropertyMappingConfigurationBuilder;

impl PropertyMappingConfigurationBuilder {
    /// `build()`: allows ALL properties and to create and change objects. The property mapper
    /// takes it when it is called without configuration, so never use it for request data.
    pub fn build() -> PropertyMappingConfiguration {
        let options = [(CREATION_ALLOWED, true), (MODIFICATION_ALLOWED, true)];
        let mut configuration = PropertyMappingConfiguration {
            map_unknown: true,
            ..PropertyMappingConfiguration::default()
        };
        for class in converter_with_parents(PERSISTENT_OBJECT_CONVERTER) {
            configuration
                .options
                .insert(class.to_owned(), options.into_iter().collect());
        }
        configuration
    }
}

impl PropertyMappingConfiguration {
    /// `shouldMap()`.
    pub fn should_map(&self, property: &str) -> bool {
        !self.denied.contains(property)
            && (self.allowed.contains(property)
                || self.properties.contains_key(PLACEHOLDER)
                || self.map_unknown)
    }

    /// `shouldSkip()`.
    pub fn should_skip(&self, property: &str) -> bool {
        self.skipped.contains(property)
    }

    /// `shouldSkipUnknownProperties()`.
    pub fn should_skip_unknown_properties(&self) -> bool {
        self.skip_unknown
    }

    /// `allowProperties()`.
    pub fn allow_properties(&mut self, names: &[&str]) -> Result<&mut Self> {
        self.allowed.extend(names.iter().map(|&n| n.to_owned()));
        Ok(self)
    }

    /// `allowAllProperties()`.
    pub fn allow_all_properties(&mut self) -> Result<&mut Self> {
        self.map_unknown = true;
        Ok(self)
    }

    /// `allowAllPropertiesExcept()`.
    pub fn allow_all_properties_except(&mut self, names: &[&str]) -> &mut Self {
        self.map_unknown = true;
        self.denied.extend(names.iter().map(|&n| n.to_owned()));
        self
    }

    /// `skipProperties()`: they are neither mapped nor an error.
    pub fn skip_properties(&mut self, names: &[&str]) -> &mut Self {
        self.skipped.extend(names.iter().map(|&n| n.to_owned()));
        self
    }

    /// `skipUnknownProperties()`.
    pub fn skip_unknown_properties(&mut self) -> Result<&mut Self> {
        self.skip_unknown = true;
        Ok(self)
    }

    /// `setMapping()`.
    pub fn set_mapping(&mut self, source: &str, target: &str) -> &mut Self {
        self.mapping.insert(source.to_owned(), target.to_owned());
        self
    }

    /// `getTargetPropertyName()`.
    pub fn target_property_name<'a>(&'a self, source: &'a str) -> &'a str {
        self.mapping.get(source).map_or(source, String::as_str)
    }

    /// `setTypeConverterOptions()`: replaces the options of the converter and its parent classes.
    pub fn set_type_converter_options(&mut self, converter: &str, options: &Array) -> &mut Self {
        for class in converter_with_parents(converter) {
            self.options.insert(class.to_owned(), options.clone());
        }
        self
    }

    /// `setTypeConverterOption()`: also for the parent classes, which are known of the
    /// converters of Extbase only.
    pub fn set_type_converter_option(
        &mut self,
        converter: &str,
        option: &str,
        value: Value,
    ) -> Result<&mut Self> {
        for class in converter_with_parents(converter) {
            self.options
                .entry(class.to_owned())
                .or_default()
                .insert(option, value.clone());
        }
        Ok(self)
    }

    /// `getConfigurationValue()`: null for unknown options.
    pub fn configuration_value(&self, converter: &str, option: &str) -> Result<Value> {
        let options = self.options.get(converter);
        Ok(options
            .and_then(|options| options.get(&Key::from(option)))
            .cloned()
            .unwrap_or(Value::Null))
    }

    /// Whether an option is exactly `true`.
    pub(crate) fn is_allowed(&self, converter: &str, option: &str) -> Result<bool> {
        let value = self.configuration_value(converter, option)?;
        Ok(matches!(value, Value::Bool(true)))
    }

    /// `getConfigurationFor()`: that of the property, of "*" or an empty one.
    pub fn configuration_for(&self, property: &str) -> Cow<'_, Self> {
        self.properties
            .get(property)
            .or_else(|| self.properties.get(PLACEHOLDER))
            .map_or_else(|| Cow::Owned(Self::default()), Cow::Borrowed)
    }

    /// `forProperty()`: the configuration of a property path, created if needed.
    pub fn for_property(&mut self, path: &str) -> Result<&mut Self> {
        let mut configuration = self;
        for name in path.split('.') {
            let placeholder = configuration.properties.get(PLACEHOLDER).cloned();
            configuration = configuration
                .properties
                .entry(name.to_owned())
                .or_insert_with(|| placeholder.unwrap_or_default());
        }
        Ok(configuration)
    }

    /// `getTypeConverter()`.
    pub fn type_converter(&self) -> Option<&Rc<dyn TypeConverter>> {
        self.type_converter.as_ref()
    }

    /// `setTypeConverter()`.
    pub fn set_type_converter(&mut self, converter: Rc<dyn TypeConverter>) -> &mut Self {
        self.type_converter = Some(converter);
        self
    }

    /// `MvcPropertyMappingConfiguration::allowCreationForSubProperty()`.
    pub fn allow_creation_for_sub_property(&mut self, path: &str) -> Result<()> {
        self.set_for_sub_property(path, CREATION_ALLOWED, true.into())
    }

    /// `MvcPropertyMappingConfiguration::allowModificationForSubProperty()`.
    pub fn allow_modification_for_sub_property(&mut self, path: &str) -> Result<()> {
        self.set_for_sub_property(path, MODIFICATION_ALLOWED, true.into())
    }

    /// `MvcPropertyMappingConfiguration::setTargetTypeForSubProperty()`.
    pub fn set_target_type_for_sub_property(&mut self, path: &str, class: &str) -> Result<()> {
        self.set_for_sub_property(path, TARGET_TYPE, class.into())
    }

    fn set_for_sub_property(&mut self, path: &str, option: &str, value: Value) -> Result<()> {
        self.for_property(path)?.set_type_converter_option(
            PERSISTENT_OBJECT_CONVERTER,
            option,
            value,
        )?;
        Ok(())
    }
}
