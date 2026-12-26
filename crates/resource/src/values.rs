//! Access to rows and property arrays (`typo3_php::Array`) and their conversion from and to
//! database rows.

use typo3_database::{Row, Value as DbValue};
use typo3_php::{Array, Key, Value};

pub fn key(name: &str) -> Key {
    Key::from(name)
}

pub fn get<'a>(array: &'a Array, name: &str) -> Option<&'a Value> {
    array.get(&key(name))
}

/// `(int)$array[$name]`.
pub fn int_at(array: &Array, name: &str) -> i64 {
    get(array, name).map_or(0, int)
}

/// `(string)$array[$name]`.
pub fn string_at(array: &Array, name: &str) -> String {
    get(array, name).map_or_else(String::new, string)
}

/// `!empty($array[$name])`.
pub fn truthy_at(array: &Array, name: &str) -> bool {
    get(array, name).is_some_and(Value::to_bool)
}

pub fn int(value: &Value) -> i64 {
    typo3_php::operators::to_int(value, &mut typo3_php::Warnings(&mut Vec::new()))
}

pub fn string(value: &Value) -> String {
    match value {
        Value::Null | Value::Bool(false) => String::new(),
        Value::Bool(true) => "1".into(),
        Value::Int(i) => i.to_string(),
        Value::Float(f) => typo3_php::php::float_to_string(*f),
        Value::String(bytes) => String::from_utf8_lossy(bytes).into_owned(),
        Value::Array(_) => "Array".into(),
        Value::Object(object) => object.class_name().to_string(),
    }
}

pub fn key_string(key: &Key) -> String {
    match key {
        Key::Int(i) => i.to_string(),
        Key::String(bytes) => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// `MathUtility::canBeInterpretedAsInteger()`.
pub fn can_be_interpreted_as_integer(value: &Value) -> bool {
    match value {
        Value::Array(_) | Value::Object(_) => false,
        Value::String(bytes) if bytes.is_empty() => false,
        other => int(other).to_string() == string(other),
    }
}

/// `(string)(int)$value === (string)$value` for a string.
pub fn is_integer_string(value: &str) -> bool {
    value
        .parse::<i64>()
        .is_ok_and(|parsed| parsed.to_string() == value)
}

/// A column value as PHP's PDO SQLite driver returns it.
pub fn from_db(value: &DbValue) -> Value {
    match value {
        DbValue::Null => Value::Null,
        DbValue::Int(i) => Value::Int(*i),
        DbValue::Float(f) => Value::Float(*f),
        DbValue::Text(s) => Value::from(s.as_str()),
        DbValue::Bool(b) => Value::Bool(*b),
        DbValue::Blob(b) => Value::String(b.clone()),
    }
}

/// A fetched row as PHP array.
pub fn row_to_array(row: &Row) -> Array {
    row.iter()
        .map(|(column, value)| (column.as_str(), from_db(value)))
        .collect()
}

/// A PHP value as statement parameter before the column type conversion of the connection.
pub fn to_db(value: &Value) -> DbValue {
    match value {
        Value::Null => DbValue::Null,
        Value::Bool(true) => DbValue::Int(1),
        Value::Bool(false) => DbValue::Int(0),
        Value::Int(i) => DbValue::Int(*i),
        Value::Float(f) => DbValue::Text(typo3_php::php::float_to_string(*f)),
        Value::String(bytes) => match String::from_utf8(bytes.clone()) {
            Ok(text) => DbValue::Text(text),
            Err(error) => DbValue::Blob(error.into_bytes()),
        },
        other => DbValue::Text(string(other)),
    }
}

/// A PHP field array as database row.
pub fn array_to_row(array: &Array) -> Row {
    array
        .iter()
        .map(|(key, value)| (key_string(key), to_db(value)))
        .collect()
}

/// An array of string keys and values.
pub fn array<const N: usize>(entries: [(&str, Value); N]) -> Array {
    entries.into_iter().collect()
}

/// `array_merge($a, $b)` for arrays with string keys (numeric keys are renumbered).
pub fn merge(a: &Array, b: &Array) -> Array {
    typo3_php::array::array_merge(&[a, b])
}

/// `array_intersect_key($array, array_flip($names))`.
pub fn only(array: &Array, names: &[&str]) -> Array {
    array
        .iter()
        .filter(|(key, _)| names.contains(&key_string(key).as_str()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

/// `array_diff_key($array, array_flip($names))`.
pub fn without(array: &Array, names: &[&str]) -> Array {
    array
        .iter()
        .filter(|(key, _)| !names.contains(&key_string(key).as_str()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}
