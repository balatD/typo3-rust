//! `ObjectConverter`, `PersistentObjectConverter` and `ObjectStorageConverter`.

use std::rc::Rc;

use typo3_php::{Array, Key, Value};

use super::{
    CREATION_ALLOWED, MODIFICATION_ALLOWED, OBJECT_CONVERTER, OVERRIDE_TARGET_TYPE_ALLOWED,
    PERSISTENT_OBJECT_CONVERTER, TARGET_TYPE,
};
use crate::domain_object::{self, DomainObject};
use crate::persistence::{OBJECT_STORAGE, ObjectStorage};
use crate::property::{
    Converted, PropertyMappingConfiguration, TypeConverter, exception, normalize_type,
};
use crate::reflection::{ObjectAccess, ucfirst};
use crate::{Error, Extbase, Result};

const IDENTITY: &str = "__identity";
const TYPE: &str = "__type";
const ABSTRACT_DOMAIN_OBJECT: &str = "TYPO3\\CMS\\Extbase\\DomainObject\\AbstractDomainObject";
const ABSTRACT_VALUE_OBJECT: &str = "TYPO3\\CMS\\Extbase\\DomainObject\\AbstractValueObject";

fn invalid_target(code: i64, message: String) -> Error {
    exception("InvalidTargetException", code, message)
}

/// `GeneralUtility::getClassName()`: the class that replaces another one (XCLASS).
pub(in crate::property) fn class_name(class: &str, extbase: &Extbase) -> Result<String> {
    let class = class.trim_start_matches('\\');
    let variables = extbase.services().configuration_variables();
    let child = |array: &Array, name: &str| match array.get(&Key::from(name)) {
        Some(Value::Array(child)) => Some(child.clone()),
        _ => None,
    };
    let Some(objects) = child(&variables, "SYS").and_then(|sys| child(&sys, "Objects")) else {
        return Ok(class.to_owned());
    };
    let mut class = class.to_owned();
    while let Some(implementation) = child(&objects, &class)
        .and_then(|object| object.get(&Key::from("className")).cloned())
        .filter(Value::to_bool)
    {
        class = String::from_utf8_lossy(&domain_object::string(&implementation)?).into_owned();
    }
    Ok(class)
}

/// The configured type of a child property.
fn configured_type(
    configuration: &PropertyMappingConfiguration,
    converter: &str,
    property: &str,
) -> Result<Option<String>> {
    let value = configuration
        .configuration_for(property)
        .configuration_value(converter, TARGET_TYPE)?;
    if value.is_null() {
        return Ok(None);
    }
    Ok(Some(
        String::from_utf8_lossy(&domain_object::string(&value)?).into_owned(),
    ))
}

/// `getTargetTypeForSource()`: "__type" of the source, if overriding is allowed and it is a
/// subtype.
fn target_type(
    source: &Value,
    original: &str,
    configuration: &PropertyMappingConfiguration,
    extbase: &Extbase,
) -> Result<String> {
    let requested = match source {
        Value::Array(source) => source.get(&Key::from(TYPE)),
        _ => None,
    };
    let Some(requested) = requested else {
        return class_name(original, extbase);
    };
    if !configuration.is_allowed(OBJECT_CONVERTER, OVERRIDE_TARGET_TYPE_ALLOWED)? {
        return Err(exception(
            "InvalidPropertyMappingConfigurationException",
            1317050430,
            "Override of target type not allowed. To enable this, you need to set the PropertyMappingConfiguration Value \"CONFIGURATION_OVERRIDE_TARGET_TYPE_ALLOWED\" to TRUE.",
        ));
    }
    let requested = String::from_utf8_lossy(&domain_object::string(requested)?).into_owned();
    // A class without declaration is refused like one that does not exist.
    let registry = extbase.registry();
    let is_subtype =
        registry.has_class(&requested) && registry.class_schema(&requested)?.is_a(original);
    if requested != original && !is_subtype {
        return Err(exception(
            "InvalidDataTypeException",
            1317048056,
            format!("The given type \"{requested}\" is not a subtype of \"{original}\"."),
        ));
    }
    class_name(&requested, extbase)
}

/// `buildObject()`: uses the values the constructor takes and leaves the others.
fn build_object(values: &mut Array, class: &str, extbase: &Extbase) -> Result<Rc<DomainObject>> {
    let schema = extbase.class_schema(class)?;
    let implementation = class_name(class, extbase)?;
    if values.is_empty() || !schema.has_method("__construct") {
        return extbase.create(&implementation, Vec::new());
    }
    let mut arguments = Vec::new();
    for parameter in schema.get_method("__construct")?.parameters() {
        if let Some(value) = values.remove(&Key::from(parameter.name())) {
            arguments.push(value);
        } else if let Some(default) = parameter.default_value() {
            arguments.push(default.clone());
        } else {
            return Err(invalid_target(
                1268734872,
                format!(
                    "Missing constructor argument \"{}\" for object of type \"{class}\".",
                    parameter.name()
                ),
            ));
        }
    }
    extbase.create(&implementation, arguments)
}

fn set_properties(
    object: &Rc<DomainObject>,
    values: &Array,
    target_type: &str,
    code: i64,
) -> Result<Value> {
    let subject = object.to_value();
    for (name, value) in values.iter() {
        let name = domain_object::string(&name.to_value())?;
        let name = String::from_utf8_lossy(&name);
        if !ObjectAccess::set_property(&subject, &name, value.clone())? {
            return Err(invalid_target(
                code,
                format!(
                    "Property \"{name}\" having a value of type \"{}\" could not be set in target object of type \"{target_type}\". Make sure that the property is accessible properly, for example via an appropriate setter method.",
                    typo3_php::php::type_name(value)
                ),
            ));
        }
    }
    Ok(subject)
}

/// The source without a key.
fn without(source: &Value, key: &str) -> Array {
    let Value::Array(source) = source else {
        return Array::new();
    };
    let mut source = source.clone();
    if source.get(&Key::from(key)).is_some_and(|v| !v.is_null()) {
        source.remove(&Key::from(key));
    }
    source
}

/// Maps arrays to objects that are not persisted.
pub(super) struct ObjectConverter;

impl TypeConverter for ObjectConverter {
    fn source_types(&self) -> &[&str] {
        &["array"]
    }

    fn target_type(&self) -> &str {
        "object"
    }

    fn priority(&self) -> i64 {
        10
    }

    fn target_type_for_source(
        &self,
        source: &Value,
        original_target_type: &str,
        configuration: &PropertyMappingConfiguration,
        extbase: &Extbase,
    ) -> Result<String> {
        target_type(source, original_target_type, configuration, extbase)
    }

    fn source_child_properties(&self, source: &Value) -> Result<Array> {
        Ok(without(source, TYPE))
    }

    /// The type of the setter or of the constructor argument.
    fn type_of_child_property(
        &self,
        target_type: &str,
        property: &str,
        configuration: &PropertyMappingConfiguration,
        extbase: &Extbase,
    ) -> Result<String> {
        if let Some(configured) = configured_type(configuration, OBJECT_CONVERTER, property)? {
            return Ok(configured);
        }
        let without_constructor = || {
            invalid_target(
                1582385098,
                format!(
                    "Type of child property \"{property}\" of class \"{target_type}\" could not be derived from constructor arguments as said class does not have a constructor defined."
                ),
            )
        };
        if extbase.registry().enumeration(target_type).is_some() {
            return Err(without_constructor());
        }
        let schema = extbase.class_schema(target_type)?;
        let setter = format!("set{}", ucfirst(property));
        if schema.has_method(&setter) {
            let Some(parameter) = schema.get_method(&setter)?.parameters().first() else {
                return Err(Error::unsupported(format!(
                    "the setter {target_type}::{setter}() without parameter"
                )));
            };
            let Some(parameter_type) = parameter.type_name() else {
                return Err(invalid_target(
                    1303379158,
                    format!(
                        "Setter for property \"{property}\" had no type hint or documentation in target object of type \"{target_type}\"."
                    ),
                ));
            };
            let element = schema
                .get_property(property)?
                .primary_collection_value_type();
            return Ok(match element {
                Some(element) => format!("{parameter_type}<{}>", element.name()),
                None => parameter_type,
            });
        }
        if !schema.has_method("__construct") {
            return Err(without_constructor());
        }
        let constructor = schema.get_method("__construct")?;
        let Some(parameter) = constructor
            .parameters()
            .iter()
            .find(|p| p.name() == property)
        else {
            return Err(invalid_target(
                1303379126,
                format!(
                    "Type of child property \"{property}\" of class \"{target_type}\" could not be derived from constructor arguments as the constructor of said class does not have a parameter with property name \"{property}\"."
                ),
            ));
        };
        parameter.type_name().ok_or_else(|| {
            invalid_target(
                1582385619,
                format!(
                    "Type of child property \"{property}\" of class \"{target_type}\" could not be derived from constructor argument \"{property}\". This usually happens if the argument misses a type hint."
                ),
            )
        })
    }

    fn convert_from(
        &self,
        _: &Value,
        target_type: &str,
        converted_child_properties: &Array,
        _: &PropertyMappingConfiguration,
        extbase: &Extbase,
    ) -> Result<Converted> {
        let mut values = converted_child_properties.clone();
        let object = build_object(&mut values, target_type, extbase)?;
        set_properties(&object, &values, target_type, 1304538165).map(Converted::Value)
    }
}

/// Finds an object by identifier and class (`PersistenceManager::getObjectByIdentifier()`).
pub type ObjectLoader = Rc<dyn Fn(&Extbase, &str, &str) -> Result<Option<Rc<DomainObject>>>>;

/// Loads domain objects by their identity and creates or changes them, where the configuration
/// allows it.
pub struct PersistentObjectConverter {
    loader: ObjectLoader,
}

impl Default for PersistentObjectConverter {
    fn default() -> Self {
        Self::with_loader(Rc::new(|extbase, identifier, class| {
            extbase
                .persistence_manager()
                .get_object_by_identifier(identifier, class)
        }))
    }
}

impl PersistentObjectConverter {
    /// A converter with another source of objects, to be registered in the place of
    /// [`PERSISTENT_OBJECT_CONVERTER`].
    pub fn with_loader(loader: ObjectLoader) -> Self {
        Self { loader }
    }

    /// `fetchObjectFromPersistence()`.
    fn fetch(
        &self,
        identity: &Value,
        target_type: &str,
        extbase: &Extbase,
    ) -> Result<Rc<DomainObject>> {
        let identity = domain_object::string(identity)?;
        let identity = String::from_utf8_lossy(&identity);
        // "12_13" names a record and its translation.
        let uid = identity.split('_').next().unwrap_or_default();
        if uid.is_empty() || !uid.bytes().all(|c| c.is_ascii_digit()) {
            return Err(exception(
                "InvalidSourceException",
                1297931020,
                format!("The identity property \"{identity}\" is no UID."),
            ));
        }
        (self.loader)(extbase, uid, target_type)?.ok_or_else(|| {
            exception(
                "TargetNotFoundException",
                1297933823,
                format!("Object of type {target_type} with identity \"{identity}\" not found."),
            )
        })
    }

    /// `handleArrayData()`.
    fn handle_array(
        &self,
        source: &Array,
        target_type: &str,
        values: &mut Array,
        configuration: &PropertyMappingConfiguration,
        extbase: &Extbase,
    ) -> Result<Rc<DomainObject>> {
        let identity = source
            .get(&Key::from(IDENTITY))
            .filter(|identity| !identity.is_null());
        let Some(identity) = identity else {
            if !configuration.is_allowed(PERSISTENT_OBJECT_CONVERTER, CREATION_ALLOWED)? {
                return Err(exception(
                    "InvalidPropertyMappingConfigurationException",
                    1476044961,
                    "Creation of objects not allowed. To enable this, you need to set the PropertyMappingConfiguration Value \"CONFIGURATION_CREATION_ALLOWED\" to TRUE",
                ));
            }
            return build_object(values, target_type, extbase);
        };
        let object = self.fetch(identity, target_type, extbase)?;
        if source.len() > 1
            && !configuration.is_allowed(PERSISTENT_OBJECT_CONVERTER, MODIFICATION_ALLOWED)?
        {
            return Err(exception(
                "InvalidPropertyMappingConfigurationException",
                1297932028,
                "Modification of persistent objects not allowed. To enable this, you need to set the PropertyMappingConfiguration Value \"CONFIGURATION_MODIFICATION_ALLOWED\" to TRUE.",
            ));
        }
        Ok(object)
    }
}

impl TypeConverter for PersistentObjectConverter {
    fn source_types(&self) -> &[&str] {
        &["integer", "string", "array"]
    }

    fn target_type(&self) -> &str {
        ABSTRACT_DOMAIN_OBJECT
    }

    fn priority(&self) -> i64 {
        20
    }

    fn target_type_for_source(
        &self,
        source: &Value,
        original_target_type: &str,
        configuration: &PropertyMappingConfiguration,
        extbase: &Extbase,
    ) -> Result<String> {
        target_type(source, original_target_type, configuration, extbase)
    }

    fn source_child_properties(&self, source: &Value) -> Result<Array> {
        Ok(without(&without(source, IDENTITY).into(), TYPE))
    }

    /// The type of the property.
    fn type_of_child_property(
        &self,
        target_type: &str,
        property: &str,
        configuration: &PropertyMappingConfiguration,
        extbase: &Extbase,
    ) -> Result<String> {
        if let Some(configured) =
            configured_type(configuration, PERSISTENT_OBJECT_CONVERTER, property)?
        {
            return Ok(configured);
        }
        let schema = extbase.class_schema(target_type)?;
        if !schema.has_property(property) {
            return Err(invalid_target(
                1297978366,
                format!(
                    "Property \"{property}\" was not found in target object of type \"{target_type}\"."
                ),
            ));
        }
        let Some(primary) = schema.get_property(property)?.primary_type() else {
            return Err(Error::new(
                "TYPO3\\CMS\\Extbase\\Reflection\\ClassSchema\\Exception\\NoPropertyTypesException",
                1660215606,
                format!("Property {target_type}::${property} does not have any types defined"),
            ));
        };
        let element = primary.collection.as_ref().and_then(|c| c.values.first());
        Ok(match element {
            Some(element) => format!("{}<{}>", primary.name(), element.name()),
            None => primary.name().to_owned(),
        })
    }

    fn convert_from(
        &self,
        source: &Value,
        target_type: &str,
        converted_child_properties: &Array,
        configuration: &PropertyMappingConfiguration,
        extbase: &Extbase,
    ) -> Result<Converted> {
        let mut values = converted_child_properties.clone();
        let object = match source {
            Value::Array(array) => {
                let source = if extbase
                    .class_schema(target_type)?
                    .is_a(ABSTRACT_VALUE_OBJECT)
                {
                    without(source, IDENTITY)
                } else {
                    array.clone()
                };
                self.handle_array(&source, target_type, &mut values, configuration, extbase)?
            }
            Value::String(_) | Value::Int(_) if !source.to_bool() => {
                return Ok(Converted::Value(Value::Null));
            }
            Value::String(_) | Value::Int(_) => self.fetch(source, target_type, extbase)?,
            _ => {
                return Err(Error::new(
                    "InvalidArgumentException",
                    1305630314,
                    "Only integers, strings and arrays are accepted.",
                ));
            }
        };
        set_properties(&object, &values, target_type, 1297935345).map(Converted::Value)
    }
}

pub(super) struct ObjectStorageConverter;

impl TypeConverter for ObjectStorageConverter {
    fn source_types(&self) -> &[&str] {
        &["string", "array"]
    }

    fn target_type(&self) -> &str {
        OBJECT_STORAGE
    }

    fn priority(&self) -> i64 {
        10
    }

    fn source_child_properties(&self, source: &Value) -> Result<Array> {
        Ok(match source {
            Value::Array(source) => source.clone(),
            _ => Array::new(),
        })
    }

    fn type_of_child_property(
        &self,
        target_type: &str,
        _: &str,
        _: &PropertyMappingConfiguration,
        _: &Extbase,
    ) -> Result<String> {
        element_type(target_type)
            .map(|element| normalize_type(element).to_owned())
            .ok_or_else(|| {
                Error::new(
                    typo3_php::Error::TYPE_ERROR,
                    0,
                    "TYPO3\\CMS\\Extbase\\Property\\TypeConverter\\ObjectStorageConverter::getTypeOfChildProperty(): Return value must be of type string, null returned",
                )
            })
    }

    fn convert_from(
        &self,
        _: &Value,
        _: &str,
        converted_child_properties: &Array,
        _: &PropertyMappingConfiguration,
        _: &Extbase,
    ) -> Result<Converted> {
        let storage = ObjectStorage::new();
        for value in converted_child_properties.values() {
            if matches!(value, Value::Object(_)) {
                storage.attach(value, Value::Null)?;
            }
        }
        Ok(Converted::Value(storage.to_value()))
    }
}

/// The element type `TypeHandlingUtility::parseType()` finds; names with underscore are none.
fn element_type(target_type: &str) -> Option<&str> {
    let element = target_type.split_once('<')?.1.split_once('>')?.0;
    let element = element.strip_prefix('\\').unwrap_or(element);
    let valid = |c: u8| c.is_ascii_alphanumeric() || c == b'\\';
    (!element.is_empty() && element.bytes().all(valid)).then_some(element)
}
