//! The PHP objects conditions see, as [`Object`] implementations, and conversions of the
//! value models of `typo3-site` and `typo3-page` into PHP values.

mod context;
mod request;
mod site;

use typo3_page::{Field, Record};
use typo3_php::{Array, Key, Object, Value};

pub use context::{
    Aspects, Context, DateTimeAspect, DateTimeObject, Features, LanguageAspect, UserAspect,
    VisibilityAspect, WorkspaceAspect,
};
pub use request::{
    FrontendUser, NormalizedParams, PageArgumentsObject, Request, RequestWrapper, page_arguments,
};
pub(crate) use site::protected_method;
pub use site::{LocaleObject, SiteLanguageObject, SiteObject, SiteSettingsObject, UriObject};

/// An object with public properties only: `stdClass` and the readonly value classes.
pub struct PlainObject {
    class: &'static str,
    properties: Array,
}

impl PlainObject {
    pub fn new(class: &'static str, properties: Array) -> Self {
        Self { class, properties }
    }

    /// A `stdClass` with the given properties.
    pub fn std_class(properties: Array) -> Self {
        Self::new("stdClass", properties)
    }
}

impl Object for PlainObject {
    fn class_name(&self) -> &str {
        self.class
    }

    fn property(&self, name: &str) -> Option<Value> {
        self.properties.get(&Key::from(name)).cloned()
    }

    fn properties(&self) -> Array {
        self.properties.clone()
    }
}

/// A `typo3-site` value as PHP value; its objects are `stdClass` instances.
pub fn site_value(value: &typo3_site::Value) -> Value {
    use typo3_site::Value as Site;
    match value {
        Site::Null => Value::Null,
        Site::Bool(b) => Value::Bool(*b),
        Site::Int(i) => Value::Int(*i),
        Site::Float(f) => Value::Float(*f),
        Site::String(s) => Value::from(s.as_str()),
        Site::Array(array) => Value::Array(site_array(array)),
        Site::Object(properties) => Value::object(PlainObject::std_class(site_array(properties))),
    }
}

/// A `typo3-site` array as PHP array.
pub fn site_array(array: &typo3_site::Array) -> Array {
    array
        .iter()
        .map(|(key, value)| (site_key(key), site_value(value)))
        .collect()
}

fn site_key(key: &typo3_site::Key) -> Key {
    match key {
        typo3_site::Key::Int(i) => Key::Int(*i),
        typo3_site::Key::String(s) => Key::String(s.as_bytes().to_vec()),
    }
}

/// A PHP value as `typo3-site` value; strings that are not UTF-8 are converted lossily.
pub fn to_site_value(value: &Value) -> typo3_site::Value {
    use typo3_site::Value as Site;
    match value {
        Value::Null => Site::Null,
        Value::Bool(b) => Site::Bool(*b),
        Value::Int(i) => Site::Int(*i),
        Value::Float(f) => Site::Float(*f),
        Value::String(s) => Site::String(String::from_utf8_lossy(s).into_owned()),
        Value::Array(array) => Site::Array(to_site_array(array)),
        Value::Object(object) => Site::Object(to_site_array(&object.properties())),
    }
}

/// A PHP array as `typo3-site` array.
pub fn to_site_array(array: &Array) -> typo3_site::Array {
    array
        .iter()
        .map(|(key, value)| {
            let key = match key {
                Key::Int(i) => typo3_site::Key::Int(*i),
                Key::String(s) => typo3_site::Key::String(String::from_utf8_lossy(s).into_owned()),
            };
            (key, to_site_value(value))
        })
        .collect()
}

/// A page record of `typo3-page` as PHP array.
pub fn record(record: &Record) -> Array {
    record
        .iter()
        .map(|(column, field)| (Key::from(column.as_str()), field_value(field)))
        .collect()
}

fn field_value(field: &Field) -> Value {
    match field {
        Field::Null => Value::Null,
        Field::Bool(b) => Value::Bool(*b),
        Field::Int(i) => Value::Int(*i),
        Field::Float(f) => Value::Float(*f),
        Field::Text(s) => Value::from(s.as_str()),
        Field::Array(nested) => Value::Array(record(nested)),
        Field::Page(nested) => Value::object(PlainObject::new(
            "TYPO3\\CMS\\Core\\Domain\\Page",
            record(nested),
        )),
    }
}
