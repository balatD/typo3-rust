//! `Domain\Model\Constraint`: the filters of the list, and how the module keeps them for the user.

use std::rc::Rc;

use typo3_extbase::domain_object::DomainObject;
use typo3_extbase::reflection::{ClassSchema, Property, Type};
use typo3_extbase::{Error, Extbase, Result};
use typo3_fluid_typo3::date::PhpDateTime;
use typo3_php::datetime::{TimeZone, default_timezone};
use typo3_php::{Array, Key, Object, Value};

use crate::class;

pub(crate) const CONSTRAINT: &str = class!("Domain\\Model\\Constraint");

const PROPERTIES: [&str; 11] = [
    "userOrGroup",
    "number",
    "workspaceUid",
    "channel",
    "level",
    "startTimestamp",
    "endTimestamp",
    "manualDateStart",
    "manualDateStop",
    "pageId",
    "depth",
];

pub(crate) fn schema() -> ClassSchema {
    let date = || Type::date_time().nullable();
    [
        Property::new("userOrGroup", Type::string()).default("0"),
        Property::new("number", Type::int()).default(20),
        Property::new("workspaceUid", Type::int()).default(-99),
        Property::new("channel", Type::string()).default(""),
        Property::new("level", Type::string()).default("debug"),
        Property::new("startTimestamp", Type::int()).default(0),
        Property::new("endTimestamp", Type::int()).default(0),
        Property::new("manualDateStart", date()).default(Value::Null),
        Property::new("manualDateStop", date()).default(Value::Null),
        Property::new("pageId", Type::int()).default(0),
        Property::new("depth", Type::int()).default(0),
    ]
    .into_iter()
    .zip(PROPERTIES)
    .fold(
        ClassSchema::plain(CONSTRAINT),
        |schema, (property, name)| schema.property(property).accessors(name),
    )
}

/// An object as `serialize()` writes it.
struct Serialized {
    class: &'static str,
    properties: Array,
}

impl Object for Serialized {
    fn class_name(&self) -> &str {
        self.class
    }

    fn serialized_properties(&self) -> Option<Array> {
        Some(self.properties.clone())
    }
}

/// `serialize($constraint)`.
pub(crate) fn serialize(constraint: &DomainObject) -> Result<Vec<u8>> {
    let mut properties = Array::new();
    for name in PROPERTIES {
        let value = constraint.read(name)?;
        let value = match timestamp(&value) {
            Some(timestamp) => {
                let zone = default_timezone();
                let date = typo3_php::datetime::DateTime::new(timestamp, zone);
                let properties: Array = [
                    ("date", Value::String(date.format(b"Y-m-d H:i:s.u"))),
                    ("timezone_type", Value::Int(zone.kind())),
                    ("timezone", Value::from(zone.name())),
                ]
                .into_iter()
                .collect();
                Value::Object(Rc::new(Serialized {
                    class: "DateTime",
                    properties,
                }))
            }
            None => value,
        };
        properties.insert(format!("\0*\0{name}"), value);
    }
    let object = Serialized {
        class: CONSTRAINT,
        properties,
    };
    Ok(typo3_php::serialize::serialize(&Value::Object(Rc::new(
        object,
    ))))
}

/// `unserialize()` with `Constraint` and `DateTime` as allowed classes: `None` for nothing usable,
/// an error for anything that is not a constraint.
pub(crate) fn unserialize(data: &[u8], extbase: &Extbase) -> Result<Option<Rc<DomainObject>>> {
    let factory = |class: &[u8], properties: Array| -> Option<Value> {
        let class = [CONSTRAINT, "DateTime"]
            .into_iter()
            .find(|allowed| allowed.as_bytes() == class)
            .unwrap_or("__PHP_Incomplete_Class");
        Some(Value::Object(Rc::new(Serialized { class, properties })))
    };
    let stored = typo3_php::serialize::unserialize_with_objects(data, &factory);
    let Some(stored) = stored.filter(Value::to_bool) else {
        return Ok(None);
    };
    let properties = match &stored {
        Value::Object(object) if object.class_name() == CONSTRAINT => {
            object.serialized_properties().unwrap_or_default()
        }
        _ => {
            return Err(Error::new(
                "TypeError",
                0,
                format!("Return value must be of type {CONSTRAINT}"),
            ));
        }
    };
    let constraint = extbase.create(CONSTRAINT, Vec::new())?;
    for name in PROPERTIES {
        let Some(value) = properties.get(&Key::from(format!("\0*\0{name}").as_str())) else {
            continue;
        };
        let value = match value {
            Value::Object(date) => stored_date(&**date),
            value => value.clone(),
        };
        constraint.write(name, value)?;
    }
    Ok(Some(constraint))
}

/// A `DateTime` from its serialized properties, in the zone they name.
fn stored_date(date: &dyn Object) -> Value {
    let properties = date.serialized_properties().unwrap_or_default();
    let text = properties
        .get(&Key::from("date"))
        .map(typo3_datahandler::php::string)
        .unwrap_or_default();
    let text = text.split('.').next().unwrap_or_default();
    let zone = properties
        .get(&Key::from("timezone"))
        .map(typo3_datahandler::php::string)
        .and_then(|zone| TimeZone::parse(&zone))
        .unwrap_or_else(default_timezone);
    let date = typo3_php::datetime::DateTime::create_from_format(
        b"!Y-m-d H:i:s",
        text.as_bytes(),
        zone,
        0,
    );
    match date {
        Ok(Some(date)) => date_value(date.timestamp),
        _ => Value::Null,
    }
}

pub(crate) fn date_value(timestamp: i64) -> Value {
    Value::object(PhpDateTime::new(timestamp, default_timezone(), false))
}

/// `getTimestamp()` of a date.
pub(crate) fn timestamp(value: &Value) -> Option<i64> {
    match value {
        Value::Object(object) => object
            .as_any()?
            .downcast_ref::<PhpDateTime>()
            .map(|date| date.get().timestamp),
        _ => None,
    }
}
