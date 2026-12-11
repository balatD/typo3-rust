//! Access to PHP arrays of configuration (`$procOptions`, `$tags`, TSconfig) with PHP's
//! conversions: `(string)`, `(int)`, `isset()`, `empty()` and string parameters of internal
//! functions in coercive or strict typing mode.

use typo3_php::{Array, Key, Value, Warnings};

use crate::Error;

pub fn key(name: &[u8]) -> Key {
    Key::from_bytes(name)
}

/// `$array[$key]`.
pub fn get<'a>(array: &'a Array, name: &str) -> Option<&'a Value> {
    array.get(&key(name.as_bytes()))
}

pub fn get_bytes<'a>(array: &'a Array, name: &[u8]) -> Option<&'a Value> {
    array.get(&key(name))
}

/// `$array[$key]` if it is an array.
pub fn get_array<'a>(array: &'a Array, name: &str) -> Option<&'a Array> {
    match get(array, name) {
        Some(Value::Array(nested)) => Some(nested),
        _ => None,
    }
}

/// `isset($value)`.
pub fn isset(value: Option<&Value>) -> bool {
    value.is_some_and(|value| !value.is_null())
}

/// `empty($value)`.
pub fn empty(value: Option<&Value>) -> bool {
    value.is_none_or(|value| !value.to_bool())
}

/// `$value ?? false` in a condition.
pub fn truthy(value: Option<&Value>) -> bool {
    !empty(value)
}

/// `(string)$value`; arrays become "Array".
pub fn string(value: &Value) -> Vec<u8> {
    let mut warnings = Vec::new();
    typo3_php::php::to_string(value, &mut Warnings(&mut warnings)).unwrap_or_default()
}

/// `(string)($value ?? '')`.
pub fn string_or_empty(value: Option<&Value>) -> Vec<u8> {
    value.map(string).unwrap_or_default()
}

/// `(int)$value`.
pub fn int(value: &Value) -> i64 {
    let mut warnings = Vec::new();
    typo3_php::operators::to_int(value, &mut Warnings(&mut warnings))
}

fn type_name(value: &Value) -> String {
    typo3_php::php::type_name(value)
}

/// A value passed to a `string` parameter of an internal function: scalars are converted in
/// coercive mode (null with a deprecation), everything else is a `TypeError`; strict mode only
/// accepts strings.
pub fn string_parameter(value: &Value, function: &str, strict: bool) -> Result<Vec<u8>, Error> {
    match value {
        Value::String(s) => Ok(s.clone()),
        Value::Null if !strict => Ok(Vec::new()),
        Value::Int(_) | Value::Float(_) | Value::Bool(_) if !strict => Ok(string(value)),
        other => Err(Error::type_error(format!(
            "{function}(): Argument #1 must be of type string, {} given",
            type_name(other)
        ))),
    }
}

/// `(array)$value`.
pub fn to_array(value: &Value) -> Array {
    typo3_php::operators::to_array(value)
}

/// The values of a list as bytes (`(string)` each).
pub fn strings(array: &Array) -> Vec<Vec<u8>> {
    array.values().map(string).collect()
}

/// An array of byte strings with integer keys.
pub fn list<I: IntoIterator<Item = Vec<u8>>>(items: I) -> Array {
    items.into_iter().map(Value::String).collect()
}

/// `$value === $other` for scalars and arrays.
pub fn identical(value: &Value, other: &Value) -> bool {
    typo3_php::compare::identical(value, other)
}

/// `$value == $other`.
pub fn equals(value: &Value, other: &Value) -> bool {
    let mut warnings = Vec::new();
    typo3_php::compare::equals(value, other, &mut Warnings(&mut warnings))
}

/// `in_array($needle, $haystack)` (loose).
pub fn in_array(needle: &Value, haystack: &Array) -> bool {
    haystack.values().any(|value| equals(needle, value))
}
