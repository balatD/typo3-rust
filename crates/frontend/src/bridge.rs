//! Conversions between the PHP value models of the ported crates.

use typo3_page::{Field, Record};
use typo3_typoscript::{ArrayValue, TypoScriptArray};

use crate::{Array, Value};

/// A page record as the array `ContentObjectRenderer` and the request attributes see.
pub(crate) fn record_to_array(record: &Record) -> Array {
    record
        .iter()
        .map(|(key, field)| (key.clone(), field_to_value(field)))
        .collect()
}

pub(crate) fn field_to_value(field: &Field) -> Value {
    match field {
        Field::Null => Value::Null,
        Field::Bool(b) => Value::Bool(*b),
        Field::Int(i) => Value::Int(*i),
        Field::Float(f) => Value::Float(*f),
        Field::Text(s) => Value::String(s.clone()),
        Field::Array(record) => Value::Array(record_to_array(record)),
        Field::Page(record) => Value::Array(record_to_array(record)),
    }
}

pub(crate) fn site_value(value: &typo3_site::Value) -> Value {
    match value {
        typo3_site::Value::Null => Value::Null,
        typo3_site::Value::Bool(b) => Value::Bool(*b),
        typo3_site::Value::Int(i) => Value::Int(*i),
        typo3_site::Value::Float(f) => Value::Float(*f),
        typo3_site::Value::String(s) => Value::String(s.clone()),
        typo3_site::Value::Array(array) | typo3_site::Value::Object(array) => {
            Value::Array(site_array(array))
        }
    }
}

pub(crate) fn site_array(array: &typo3_site::Array) -> Array {
    array
        .iter()
        .map(|(key, value)| (key.to_php_string(), site_value(value)))
        .collect()
}

/// A frontend array as `typo3-site` array (request parameters for routing).
pub(crate) fn site_array_from(array: &Array) -> typo3_site::Array {
    let mut result = typo3_site::Array::new();
    for (key, value) in array {
        let key = match key.parse::<i64>() {
            Ok(int) if int.to_string() == *key => typo3_site::Key::Int(int),
            _ => typo3_site::Key::from(key.as_str()),
        };
        let value = match value {
            Value::Null => typo3_site::Value::Null,
            Value::Bool(b) => typo3_site::Value::Bool(*b),
            Value::Int(i) => typo3_site::Value::Int(*i),
            Value::Float(f) => typo3_site::Value::Float(*f),
            Value::String(s) => typo3_site::Value::String(s.clone()),
            Value::Array(nested) => typo3_site::Value::Array(site_array_from(nested)),
        };
        result.insert(key, value);
    }
    result
}

pub(crate) fn php_value(value: &Value) -> typo3_php::Value {
    match value {
        Value::Null => typo3_php::Value::Null,
        Value::Bool(b) => typo3_php::Value::Bool(*b),
        Value::Int(i) => typo3_php::Value::Int(*i),
        Value::Float(f) => typo3_php::Value::Float(*f),
        Value::String(s) => typo3_php::Value::from(s.as_str()),
        Value::Array(array) => typo3_php::Value::Array(php_array(array)),
    }
}

pub(crate) fn php_array(array: &Array) -> typo3_php::Array {
    let mut result = typo3_php::Array::new();
    for (key, value) in array {
        result.insert(key.as_str(), php_value(value));
    }
    result
}

pub(crate) fn typoscript_to_php(array: &TypoScriptArray) -> typo3_php::Array {
    let mut result = typo3_php::Array::new();
    for (key, value) in array {
        match value {
            ArrayValue::Value(value) => result.insert(key.as_str(), value.as_str()),
            ArrayValue::Array(nested) => result.insert(key.as_str(), typoscript_to_php(nested)),
        }
    }
    result
}

/// `(int)$value` of a `typo3_php` value.
pub(crate) fn php_int(value: &typo3_php::Value) -> i64 {
    let mut warnings = Vec::new();
    typo3_php::operators::to_int(value, &mut typo3_php::Warnings(&mut warnings))
}

/// `(float)$value` of a `typo3_php` value.
pub(crate) fn php_float(value: &typo3_php::Value) -> f64 {
    let mut warnings = Vec::new();
    typo3_php::operators::to_float(value, &mut typo3_php::Warnings(&mut warnings))
}

/// `(string)$value` of a `typo3_php` value; arrays and objects give an empty string.
pub(crate) fn php_string(value: &typo3_php::Value) -> String {
    match value {
        typo3_php::Value::Null | typo3_php::Value::Bool(false) => String::new(),
        typo3_php::Value::Bool(true) => "1".to_string(),
        typo3_php::Value::Int(i) => i.to_string(),
        typo3_php::Value::Float(f) => crate::php::float_to_string(*f),
        typo3_php::Value::String(s) => String::from_utf8_lossy(s).into_owned(),
        typo3_php::Value::Array(_) | typo3_php::Value::Object(_) => String::new(),
    }
}

pub(crate) fn php_to_site_value(value: &typo3_php::Value) -> typo3_site::Value {
    match value {
        typo3_php::Value::Null | typo3_php::Value::Object(_) => typo3_site::Value::Null,
        typo3_php::Value::Bool(b) => typo3_site::Value::Bool(*b),
        typo3_php::Value::Int(i) => typo3_site::Value::Int(*i),
        typo3_php::Value::Float(f) => typo3_site::Value::Float(*f),
        typo3_php::Value::String(s) => {
            typo3_site::Value::String(String::from_utf8_lossy(s).into_owned())
        }
        typo3_php::Value::Array(array) => typo3_site::Value::Array(php_to_site_array(array)),
    }
}

pub(crate) fn php_to_site_array(array: &typo3_php::Array) -> typo3_site::Array {
    let mut result = typo3_site::Array::new();
    for (key, value) in array.iter() {
        let key = match key {
            typo3_php::Key::Int(i) => typo3_site::Key::Int(*i),
            typo3_php::Key::String(s) => typo3_site::Key::from(String::from_utf8_lossy(s).as_ref()),
        };
        result.insert(key, php_to_site_value(value));
    }
    result
}

/// `$array[$a][$b]...` of a configuration array.
pub(crate) fn php_path<'a>(
    array: &'a typo3_php::Array,
    path: &[&str],
) -> Option<&'a typo3_php::Value> {
    let (first, rest) = path.split_first()?;
    let value = array.get(&typo3_php::Key::from(*first))?;
    if rest.is_empty() {
        return Some(value);
    }
    match value {
        typo3_php::Value::Array(nested) => php_path(nested, rest),
        _ => None,
    }
}

/// `$conf[$key]` of a TypoScript array as string, `None` if missing or an array.
pub(crate) fn ts_string<'a>(array: &'a TypoScriptArray, key: &str) -> Option<&'a str> {
    match array.get(key) {
        Some(ArrayValue::Value(value)) => Some(value),
        _ => None,
    }
}

pub(crate) fn ts_array<'a>(array: &'a TypoScriptArray, key: &str) -> Option<&'a TypoScriptArray> {
    match array.get(key) {
        Some(ArrayValue::Array(value)) => Some(value),
        _ => None,
    }
}

/// PHP truthiness of `$conf[$key] ?? false` (arrays are truthy when not empty).
pub(crate) fn ts_truthy(array: &TypoScriptArray, key: &str) -> bool {
    match array.get(key) {
        Some(ArrayValue::Value(value)) => !value.is_empty() && value != "0",
        Some(ArrayValue::Array(value)) => !value.is_empty(),
        None => false,
    }
}

/// A request parameter array (`typo3-site` values) as PHP array.
pub(crate) fn site_to_php_array(array: &typo3_site::Array) -> typo3_php::Array {
    array
        .iter()
        .map(|(key, value)| {
            let key = match key {
                typo3_site::Key::Int(i) => typo3_php::Key::Int(*i),
                typo3_site::Key::String(s) => typo3_php::Key::from(s.as_str()),
            };
            (key, site_to_php_value(value))
        })
        .collect()
}

fn site_to_php_value(value: &typo3_site::Value) -> typo3_php::Value {
    match value {
        typo3_site::Value::Null => typo3_php::Value::Null,
        typo3_site::Value::Bool(b) => typo3_php::Value::Bool(*b),
        typo3_site::Value::Int(i) => typo3_php::Value::Int(*i),
        typo3_site::Value::Float(f) => typo3_php::Value::Float(*f),
        typo3_site::Value::String(s) => typo3_php::Value::from(s.as_str()),
        typo3_site::Value::Array(a) | typo3_site::Value::Object(a) => {
            typo3_php::Value::Array(site_to_php_array(a))
        }
    }
}
