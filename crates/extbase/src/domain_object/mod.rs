//! `TYPO3\CMS\Extbase\DomainObject`: one generic object driven by its class schema.

mod enumeration;
mod object;
mod serialize;

pub use enumeration::BackedEnum;
pub use object::DomainObject;
pub(crate) use serialize::{serialize, unserialize};

use typo3_php::{Value, php};

use crate::reflection::{ClassSchema, Method, Parameter, Property, Type};
use crate::{Error, Result};

pub const DOMAIN_OBJECT_INTERFACE: &str =
    "TYPO3\\CMS\\Extbase\\DomainObject\\DomainObjectInterface";
const ABSTRACT_DOMAIN_OBJECT: &str = "TYPO3\\CMS\\Extbase\\DomainObject\\AbstractDomainObject";

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

/// `AbstractDomainObject` with its public methods, for callers that only know their names.
fn abstract_domain_object() -> ClassSchema {
    let nullable_int = |name| Property::new(name, Type::int().nullable()).default(Value::Null);
    let property_name = || Parameter::new("propertyName", Type::string());
    let optional_name =
        || Parameter::new("propertyName", Type::string().nullable()).default(Value::Null);
    ClassSchema::domain_object(ABSTRACT_DOMAIN_OBJECT)
        .property(nullable_int("uid"))
        .property(nullable_int("_localizedUid"))
        .property(nullable_int("_languageUid"))
        .property(nullable_int("_versionedUid"))
        .property(nullable_int("pid").documented(Type::int().nullable()))
        .getter("uid")
        .getter("pid")
        .setter("pid", Type::int())
        .method(
            Method::new("_setProperty", |object, arguments| {
                object
                    .set_property(text(&arguments[0]), arguments[1].clone())
                    .map(Value::Bool)
            })
            .parameter(property_name())
            .parameter(Parameter::new("value", Type::mixed())),
        )
        .method(
            Method::new("_getProperty", |object, arguments| {
                Ok(object.get_property(text(&arguments[0])))
            })
            .parameter(property_name()),
        )
        .method(Method::new("_getProperties", |object, _| {
            Ok(object.get_properties().into())
        }))
        .method(
            Method::new("_hasProperty", |object, arguments| {
                Ok(object.schema().has_property(text(&arguments[0])).into())
            })
            .parameter(property_name()),
        )
        .method(Method::new("_isNew", |object, _| {
            Ok(object.is_new().into())
        }))
        .method(
            Method::new("_memorizeCleanState", |object, arguments| {
                object.memorize_clean_state(arguments[0].as_str());
                Ok(Value::Null)
            })
            .parameter(optional_name()),
        )
        .method(
            Method::new("_memorizePropertyCleanState", |object, arguments| {
                object.memorize_clean_state(arguments[0].as_str());
                Ok(Value::Null)
            })
            .parameter(property_name()),
        )
        .method(Method::new("_getCleanProperties", |object, _| {
            Ok(object.clean_properties().into())
        }))
        .method(
            Method::new("_getCleanProperty", |object, arguments| {
                Ok(object.clean_property(text(&arguments[0])))
            })
            .parameter(property_name()),
        )
        .method(
            Method::new("_isDirty", |object, arguments| {
                object.is_dirty(arguments[0].as_str()).map(Value::Bool)
            })
            .parameter(optional_name()),
        )
        .method(
            Method::new("isPropertyDirty", |_, _| {
                Err(Error::unsupported("isPropertyDirty() of a domain object"))
            })
            .protected()
            .parameter(Parameter::new("previousValue", Type::mixed()))
            .parameter(Parameter::new("currentValue", Type::mixed())),
        )
        .method(Method::new("_isClone", |object, _| {
            Ok(object.is_clone().into())
        }))
        .method(
            Method::new("_setClone", |object, arguments| {
                object.set_clone(arguments[0].to_bool());
                Ok(Value::Null)
            })
            .parameter(Parameter::new("clone", Type::bool())),
        )
        .method(Method::new("__clone", |object, _| {
            object.set_clone(true);
            Ok(Value::Null)
        }))
        .method(Method::new("__toString", |object, _| {
            let uid = object.uid().map(|uid| uid.to_string()).unwrap_or_default();
            Ok(format!("{}:{uid}", object.schema().class_name()).into())
        }))
}

pub(crate) fn abstract_entity() -> ClassSchema {
    ClassSchema::extending(
        "TYPO3\\CMS\\Extbase\\DomainObject\\AbstractEntity",
        &abstract_domain_object(),
    )
}

pub(crate) fn abstract_value_object() -> ClassSchema {
    ClassSchema::extending(
        "TYPO3\\CMS\\Extbase\\DomainObject\\AbstractValueObject",
        &abstract_domain_object(),
    )
    .method(Method::new("getValue", |object, _| {
        object.call("__toString", Vec::new())
    }))
}

/// The string PHP's concatenation makes of a value, for methods of models.
pub fn string(value: &Value) -> Result<Vec<u8>> {
    Ok(php::to_string(
        value,
        &mut typo3_php::Warnings(&mut Vec::new()),
    )?)
}
