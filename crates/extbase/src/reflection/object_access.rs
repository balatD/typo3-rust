//! `Reflection\ObjectAccess` with the part of symfony/property-access it relies on.
//!
//! Getters that PHP finds by their return type (a method named like the property that returns the
//! class itself or nothing) are not told apart: class schemas do not declare return types.

use std::rc::Rc;

use typo3_fluid_typo3::date::PhpDateTime;
use typo3_php::{Array, Key, Object, Value, compare};

use super::attributes::ucfirst;
use super::class_schema::lcfirst;
use super::inflector::singularize;
use super::{ClassSchema, Method, Types, Visibility};
use crate::domain_object::DomainObject;
use crate::persistence::{LazyLoadingProxy, ObjectStorage};
use crate::{Error, Result};

const NOT_ACCESSIBLE: i64 = 1476109666;
const SYMFONY: &str = "Symfony\\Component\\PropertyAccess\\Exception\\";

/// An element of a `PropertyPath`.
struct Segment {
    name: String,
    /// "[name]" instead of "name".
    index: bool,
}

/// `new PropertyPath($path)`.
fn parse_path(path: &str) -> Result<Vec<Segment>> {
    let invalid =
        |message: String| Error::new(format!("{SYMFONY}InvalidPropertyPathException"), 0, message);
    if path.is_empty() {
        return Err(invalid("The property path should not be empty.".into()));
    }
    let mut segments = Vec::new();
    let mut rest = path;
    while !rest.is_empty() {
        let unexpected = || {
            invalid(format!(
                "Could not parse property path \"{path}\". Unexpected token \"{}\" at position {}.",
                rest.chars().next().unwrap_or_default(),
                path.len() - rest.len()
            ))
        };
        let (name, index, after) = if let Some(inner) = rest.strip_prefix('[') {
            let end = inner
                .find(']')
                .filter(|end| *end > 0)
                .ok_or_else(unexpected)?;
            (&inner[..end], true, &inner[end + 1..])
        } else {
            let start = match rest.strip_prefix('.') {
                Some(start) if !segments.is_empty() => start,
                None if segments.is_empty() => rest,
                _ => return Err(unexpected()),
            };
            let end = start.find(['.', '[']).unwrap_or(start.len());
            if end == 0 {
                return Err(unexpected());
            }
            (&start[..end], false, &start[end..])
        };
        if name.contains('\\') || name.ends_with('?') || name.contains('\n') {
            return Err(Error::unsupported(format!(
                "the property path \"{path}\" with escaped or optional elements"
            )));
        }
        segments.push(Segment {
            name: name.to_owned(),
            index,
        });
        rest = after;
    }
    Ok(segments)
}

/// `ReflectionExtractor::camelize()`.
fn camelize(name: &str) -> String {
    if name.trim_start_matches('_').is_empty() {
        return name.to_owned();
    }
    name.split(['_', ' ']).map(ucfirst).collect()
}

fn required_parameters(method: &Method) -> usize {
    method
        .parameters()
        .iter()
        .filter(|p| !p.is_optional())
        .count()
}

/// The names `getReadInfo()` tries as getters.
fn getters(name: &str) -> [String; 5] {
    let camelized = camelize(name);
    [
        format!("get{camelized}"),
        lcfirst(&camelized),
        format!("is{camelized}"),
        format!("has{camelized}"),
        format!("can{camelized}"),
    ]
}

/// `PropertyAccessor::readProperty()`, `None` where `isReadable()` is false.
fn read_property(object: &Rc<dyn Object>, name: &str) -> Result<Option<Value>> {
    let value = Value::Object(object.clone());
    let read = if let Some(object) = DomainObject::from_value(&value) {
        let schema = object.schema();
        let getter = getters(name).into_iter().find(|getter| {
            schema.callable(getter).is_some_and(|method| {
                method.visibility() == Visibility::Public && required_parameters(method) == 0
            })
        });
        match getter {
            Some(getter) => object.call(&getter, Vec::new()),
            None if is_public(schema, name) => object.read(name),
            None => return Ok(None),
        }
    } else if let Some(proxy) = LazyLoadingProxy::from_value(&value) {
        if name == "uid" {
            return Ok(Some(proxy.uid().into()));
        }
        // __isset() and __get()
        let instance = proxy.load_real_instance()?;
        return Ok(DomainObject::from_value(&instance)
            .map(|object| object.get_property(name))
            .filter(|value| !value.is_null()));
    } else {
        let getter = getters(name)
            .into_iter()
            .find(|getter| object.has_method(getter));
        match getter {
            Some(getter) => object.call_method(&getter, Vec::new()).map_err(Error::from),
            None => return Ok(object.public_properties().get(&Key::from(name)).cloned()),
        }
    };
    match read {
        // UninitializedPropertyException
        Err(Error::Exception(e))
            if e.class == typo3_php::Error::ERROR && e.message.starts_with("Typed property ") =>
        {
            Ok(None)
        }
        other => other.map(Some),
    }
}

fn is_public(schema: &ClassSchema, name: &str) -> bool {
    schema
        .get_property(name)
        .is_ok_and(|property| property.visibility() == Visibility::Public)
}

/// One step of `PropertyAccessor::readPropertiesUntil()`.
fn read_segment(subject: &Value, segment: &Segment) -> Result<Option<Value>> {
    match subject {
        Value::Object(object) if !segment.index => read_property(object, &segment.name),
        Value::Array(array) if segment.index => {
            Ok(array.get(&Key::from(segment.name.as_str())).cloned())
        }
        Value::Object(object) if object.is_array_access() => {
            let offset = Value::from(segment.name.as_str());
            if !object.offset_exists(&offset) {
                return Ok(None);
            }
            Ok(Some(object.offset_get(&offset)?))
        }
        _ => Ok(None),
    }
}

/// `isReadable()` and `getValue()` in one: `None` if the path is not readable.
fn read_path(subject: &Value, path: &[Segment]) -> Result<Option<Value>> {
    let mut value = subject.clone();
    for segment in path {
        match read_segment(&value, segment)? {
            Some(next) => value = next,
            None => return Ok(None),
        }
    }
    Ok(Some(value))
}

/// How `PropertyAccessor` writes a property (`PropertyWriteInfo`).
enum Mutator {
    Setter(String),
    AdderAndRemover(String, String),
    Property,
    /// With the errors of the exception.
    None(Vec<String>),
}

/// `ReflectionExtractor::isMethodAccessible()` with one parameter.
fn accepts_one_argument(schema: &ClassSchema, name: &str, errors: &mut Vec<String>) -> bool {
    let Some(method) = schema.callable(name) else {
        return false;
    };
    let class = schema.class_name();
    let required = required_parameters(method);
    if method.visibility() != Visibility::Public {
        errors.push(format!(
            "The method \"{name}\" in class \"{class}\" was found but does not have public access."
        ));
        return false;
    }
    if required > 1 || method.parameters().is_empty() {
        errors.push(format!(
            "The method \"{name}\" in class \"{class}\" requires {required} arguments, but should accept only 1."
        ));
        return false;
    }
    true
}

/// `ReflectionExtractor::getWriteInfo()`.
fn mutator(schema: &ClassSchema, name: &str, iterable: bool) -> Mutator {
    let class = schema.class_name();
    let camelized = camelize(name);
    let mut errors = Vec::new();
    let mut found = None;
    for singular in singularize(&camelized) {
        let adder = format!("add{singular}");
        let remover = format!("remove{singular}");
        let has_adder = accepts_one_argument(schema, &adder, &mut errors);
        let has_remover = accepts_one_argument(schema, &remover, &mut errors);
        match (has_adder, has_remover) {
            (true, true) => {
                found = Some((adder, remover));
                errors.clear();
                break;
            }
            (true, false) => errors.push(format!(
                "The add method \"{adder}\" in class \"{class}\" was found, but the corresponding remove method \"{remover}\" was not found"
            )),
            (false, true) => errors.push(format!(
                "The remove method \"{remover}\" in class \"{class}\" was found, but the corresponding add method \"{adder}\" was not found"
            )),
            (false, false) => {}
        }
    }
    if iterable && let Some((adder, remover)) = found {
        return Mutator::AdderAndRemover(adder, remover);
    }
    let mut candidates = vec![camelized.clone()];
    if ucfirst(name) != camelized {
        candidates.push(ucfirst(name));
    }
    for candidate in &candidates {
        for prefix in ["add", "remove", "set"] {
            let method = format!("{prefix}{candidate}");
            if accepts_one_argument(schema, &method, &mut errors) && prefix == "set" {
                return Mutator::Setter(method);
            }
        }
    }
    for candidate in &candidates {
        let method = lcfirst(candidate);
        if accepts_one_argument(schema, &method, &mut errors) {
            return Mutator::Setter(method);
        }
    }
    if is_public(schema, name) {
        return Mutator::Property;
    }
    if let Some((adder, remover)) = found {
        errors.push(format!(
            "The property \"{name}\" in class \"{class}\" can be defined with the methods \"{adder}()\", \"{remover}()\" but the new value must be an array or an instance of \\Traversable"
        ));
    }
    Mutator::None(errors)
}

/// The items of an iterable value.
fn items(value: &Value) -> Result<Option<Vec<Value>>> {
    if let Some(storage) = ObjectStorage::from_value(value) {
        return storage.to_vec().map(Some);
    }
    Ok(match value {
        Value::Array(array) => Some(array.values().cloned().collect()),
        Value::Object(object) if object.instance_of("Traversable") => Some(
            object
                .iterate()
                .ok_or_else(|| Error::unsupported(format!("iteration of {}", object.class_name())))?
                .into_iter()
                .map(|(_, item)| item)
                .collect(),
        ),
        _ => None,
    })
}

/// `PropertyAccessor::throwInvalidArgumentException()`: the exception for a value that the setter
/// or property does not take.
fn invalid_type(types: &Types, value: &Value, path: &str) -> Error {
    Error::new(
        format!("{SYMFONY}InvalidTypeException"),
        0,
        format!(
            "Expected argument of type \"{types}\", \"{}\" given at property path \"{path}\".",
            super::value_name(value)
        ),
    )
}

/// The value as PHP passes it from a file without strict types to something of the given type,
/// or an exception. Where only the other date class fits, the date is converted.
fn accepted(types: Option<&Types>, value: Value, path: &str) -> Result<Value> {
    let Some(types) = types else {
        return Ok(value);
    };
    let value = types.coerce(value);
    if types.assign(value.clone()).is_some() {
        return Ok(value);
    }
    other_date_class(&value)
        .filter(|other| types.assign(other.clone()).is_some())
        .ok_or_else(|| invalid_type(types, &value, path))
}

/// `$object->$method($value)`.
fn call_with(object: &DomainObject, method: &str, value: Value, path: &str) -> Result<()> {
    let parameter = object
        .schema()
        .callable(method)
        .and_then(|method| method.parameters().first());
    let value = accepted(parameter.and_then(|p| p.declared()), value, path)?;
    object.call(method, vec![value])?;
    Ok(())
}

/// `PropertyAccessor::writeCollection()`.
fn write_collection(
    object: &Rc<DomainObject>,
    name: &str,
    collection: Vec<Value>,
    [adder, remover]: [&str; 2],
    path: &str,
) -> Result<()> {
    let subject: Rc<dyn Object> = object.clone();
    let previous = read_property(&subject, name)?.ok_or_else(|| {
        Error::new(
            format!("{SYMFONY}NoSuchPropertyException"),
            0,
            format!(
                "Can't get a way to read the property \"{name}\" in class \"{}\".",
                object.schema().class_name()
            ),
        )
    })?;
    let is_in = |item: &Value, list: &[Value]| list.iter().any(|i| compare::identical(i, item));
    let mut kept = Vec::new();
    for item in items(&previous)?.unwrap_or_default() {
        if is_in(&item, &collection) {
            kept.push(item);
        } else {
            call_with(object, remover, item, path)?;
        }
    }
    for item in collection {
        if !is_in(&item, &kept) {
            call_with(object, adder, item, path)?;
        }
    }
    Ok(())
}

/// `PropertyAccessor::writeProperty()`.
fn write_property(object: &Rc<DomainObject>, name: &str, path: &str, value: Value) -> Result<()> {
    let schema = object.schema();
    let items = items(&value)?;
    match mutator(schema, name, items.is_some()) {
        Mutator::Setter(setter) => call_with(object, &setter, value, path),
        Mutator::AdderAndRemover(adder, remover) => write_collection(
            object,
            name,
            items.unwrap_or_default(),
            [&adder, &remover],
            path,
        ),
        Mutator::Property => {
            let declared = schema.get_property(name)?.declared();
            object.write(name, accepted(declared, value, path)?)
        }
        Mutator::None(errors) => Err(Error::new(
            format!("{SYMFONY}NoSuchPropertyException"),
            0,
            if errors.is_empty() {
                format!(
                    "Could not determine access type for property \"{name}\" in class \"{}\".",
                    schema.class_name()
                )
            } else {
                format!("{}.", errors.join(". "))
            },
        )),
    }
}

/// `DateTimeImmutable::createFromMutable()` and `DateTime::createFromImmutable()`.
fn other_date_class(value: &Value) -> Option<Value> {
    let Value::Object(object) = value else {
        return None;
    };
    let date = object.as_any()?.downcast_ref::<PhpDateTime>()?;
    let time = date.get();
    Some(Value::object(PhpDateTime::new(
        time.timestamp,
        time.timezone,
        !date.is_immutable(),
    )))
}

fn is_writable(object: &DomainObject, name: &str) -> bool {
    [true, false]
        .iter()
        .any(|iterable| !matches!(mutator(object.schema(), name, *iterable), Mutator::None(_)))
}

/// Reads and writes properties through getters, setters, adders and public properties.
pub struct ObjectAccess;

fn not_accessible(property_name: &str) -> Error {
    Error::new(
        "TYPO3\\CMS\\Extbase\\Reflection\\Exception\\PropertyNotAccessibleException",
        NOT_ACCESSIBLE,
        format!("The property \"{property_name}\" on the subject does not exist."),
    )
}

impl ObjectAccess {
    /// `getProperty()`: fails with a `PropertyNotAccessibleException` (1476109666).
    pub fn get_property(subject: &Value, property_name: &str) -> Result<Value> {
        let list = match ObjectStorage::from_value(subject) {
            Some(storage) => Some(storage.to_vec()?.into_iter().collect::<Array>()),
            None => None,
        };
        let path = parse_path(property_name)?;
        let array = match (&list, subject) {
            (Some(list), _) => list,
            (None, Value::Array(array)) => array,
            (None, Value::Object(object)) if !object.is_array_access() => {
                return read_path(subject, &path)?.ok_or_else(|| not_accessible(property_name));
            }
            // An ArrayAccess: what is no property is an offset.
            (None, Value::Object(_)) => {
                if let Some(value) = read_path(subject, &path)? {
                    return Ok(value);
                }
                let offset: Vec<Segment> = path
                    .into_iter()
                    .map(|segment| Segment {
                        index: true,
                        ..segment
                    })
                    .collect();
                return read_path(subject, &offset)?.ok_or_else(|| not_accessible(property_name));
            }
            _ => {
                return Err(Error::new(
                    typo3_php::Error::TYPE_ERROR,
                    0,
                    format!(
                        "TYPO3\\CMS\\Extbase\\Reflection\\ObjectAccess::getPropertyInternal(): Argument #1 ($subject) must be of type object|array, {} given",
                        super::value_name(subject)
                    ),
                ));
            }
        };
        let [segment] = path.as_slice() else {
            let wrapped: Vec<String> = path.iter().map(|s| format!("[{}]", s.name)).collect();
            return Err(parse_path(&wrapped.join(".")).err().unwrap_or_else(|| {
                Error::unsupported(format!("the property path \"{property_name}\" of an array"))
            }));
        };
        Ok(array
            .get(&Key::from(segment.name.as_str()))
            .cloned()
            .unwrap_or(Value::Null))
    }

    /// `getPropertyPath()`: null if a part of the path is not accessible.
    pub fn get_property_path(subject: &Value, property_path: &str) -> Result<Value> {
        let mut value = subject.clone();
        for segment in parse_path(property_path)? {
            value = match Self::get_property(&value, &segment.name) {
                Err(Error::Exception(e))
                    if e.class == typo3_php::Error::TYPE_ERROR || e.code == NOT_ACCESSIBLE =>
                {
                    return Ok(Value::Null);
                }
                other => other?,
            };
        }
        Ok(value)
    }

    /// `setProperty()` of an object: whether the property could be set. Scalars are converted to
    /// the type of the setter like PHP does it in files without strict types.
    pub fn set_property(subject: &Value, property_name: &str, value: Value) -> Result<bool> {
        let mut path = parse_path(property_name)?;
        let Some(last) = path.pop().filter(|segment| !segment.index) else {
            return Ok(false);
        };
        let Some(parent) = read_path(subject, &path)? else {
            return Ok(false);
        };
        let Some(object) = DomainObject::from_value(&parent) else {
            return match parent {
                Value::Object(object) => Err(Error::unsupported(format!(
                    "ObjectAccess::setProperty() of {}",
                    object.class_name()
                ))),
                _ => Ok(false),
            };
        };
        if !is_writable(&object, &last.name) {
            return Ok(false);
        }
        write_property(&object, &last.name, property_name, value)?;
        Ok(true)
    }

    /// `isPropertyGettable()`.
    pub fn is_property_gettable(subject: &Value, property_name: &str) -> Result<bool> {
        match subject {
            Value::Array(array) => Ok(array.contains_key(&Key::from(property_name))),
            _ => Ok(read_path(subject, &parse_path(property_name)?)?.is_some()),
        }
    }

    /// `isPropertySettable()`.
    pub fn is_property_settable(object: &DomainObject, property_name: &str) -> bool {
        let schema = object.schema();
        is_public(schema, property_name)
            || schema
                .callable(&format!("set{}", ucfirst(property_name)))
                .is_some_and(|method| method.visibility() == Visibility::Public)
    }

    /// `getGettablePropertyNames()`: also of getters without property.
    pub fn get_gettable_property_names(schema: &ClassSchema) -> Vec<String> {
        let gettable = |method: &Method| {
            method.visibility() == Visibility::Public && required_parameters(method) == 0
        };
        let mut names: Vec<String> = schema
            .properties()
            .filter(|property| {
                property.visibility() == Visibility::Public
                    || ["get", "has", "is"].iter().any(|prefix| {
                        schema
                            .get_method(&format!("{prefix}{}", ucfirst(property.name())))
                            .is_ok_and(gettable)
                    })
            })
            .map(|property| property.name().to_owned())
            .collect();
        for method in schema.methods().filter(|method| gettable(method)) {
            let name = method.name();
            if let Some(name) = ["get", "has", "is"]
                .iter()
                .find_map(|p| name.strip_prefix(p))
            {
                names.push(lcfirst(name));
            }
        }
        names.sort();
        names.dedup();
        names
    }

    /// `getGettableProperties()`.
    pub fn get_gettable_properties(subject: &Value) -> Result<Array> {
        let object = DomainObject::from_value(subject).ok_or_else(|| {
            Error::unsupported(format!(
                "ObjectAccess::getGettableProperties() of {}",
                super::value_name(subject)
            ))
        })?;
        let mut properties = Array::new();
        for name in Self::get_gettable_property_names(object.schema()) {
            let value = Self::get_property(subject, &name)?;
            properties.insert(name.as_str(), value);
        }
        Ok(properties)
    }
}
