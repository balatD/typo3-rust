//! Engine helpers: the PHP diagnostics of a rendering and PHP's type predicates.

use std::cell::RefCell;

use typo3_php::error::Warnings;
use typo3_php::{Array, Value, Warning, compare, operators};

use crate::error::Result;

thread_local! {
    static WARNINGS: RefCell<Vec<Warning>> = const { RefCell::new(Vec::new()) };
}

/// Takes the PHP warnings, notices and deprecations raised on this thread since the last call.
pub fn take_warnings() -> Vec<Warning> {
    WARNINGS.with(|w| std::mem::take(&mut *w.borrow_mut()))
}

/// Runs a PHP function port, recording its diagnostics like PHP's error handler would.
pub(crate) fn with<T>(f: impl FnOnce(&mut Warnings) -> T) -> T {
    let mut collected = Vec::new();
    let result = f(&mut Warnings(&mut collected));
    if !collected.is_empty() {
        WARNINGS.with(|w| w.borrow_mut().extend(collected));
    }
    result
}

pub(crate) fn warning(message: impl Into<String>) {
    with(|w| w.warning(message));
}

/// `(string) $value`.
pub(crate) fn to_string(value: &Value) -> Result<Vec<u8>> {
    Ok(with(|w| typo3_php::php::to_string(value, w))?)
}

pub(crate) fn to_int(value: &Value) -> i64 {
    with(|w| operators::to_int(value, w))
}

pub(crate) fn to_float(value: &Value) -> f64 {
    with(|w| operators::to_float(value, w))
}

pub(crate) fn loose_equals(a: &Value, b: &Value) -> bool {
    with(|w| compare::equals(a, b, w))
}

pub(crate) fn compare(a: &Value, b: &Value) -> i32 {
    with(|w| compare::compare(a, b, w))
}

/// `get_debug_type()`.
pub(crate) fn debug_type(value: &Value) -> String {
    match value {
        Value::Null => "null".into(),
        Value::Bool(_) => "bool".into(),
        Value::Int(_) => "int".into(),
        Value::Float(_) => "float".into(),
        Value::String(_) => "string".into(),
        Value::Array(_) => "array".into(),
        Value::Object(o) => o.class_name().into(),
    }
}

/// `gettype()`, or the class name for objects as Fluid's messages print it.
pub(crate) fn type_or_class(value: &Value) -> String {
    match value {
        Value::Null => "NULL".into(),
        Value::Bool(_) => "boolean".into(),
        Value::Int(_) => "integer".into(),
        Value::Float(_) => "double".into(),
        Value::String(_) => "string".into(),
        Value::Array(_) => "array".into(),
        Value::Object(o) => o.class_name().into(),
    }
}

pub(crate) fn is_scalar(value: &Value) -> bool {
    matches!(
        value,
        Value::Bool(_) | Value::Int(_) | Value::Float(_) | Value::String(_)
    )
}

/// `$value instanceof Stringable` (objects with `__toString()`).
pub(crate) fn is_stringable(value: &Value) -> bool {
    matches!(value, Value::Object(o) if o.to_php_string().is_some())
}

/// `is_iterable()`.
pub(crate) fn is_iterable(value: &Value) -> bool {
    match value {
        Value::Array(_) => true,
        Value::Object(o) => o.iterate().is_some(),
        _ => false,
    }
}

/// `is_countable()` and `count()`.
pub(crate) fn count(value: &Value) -> Option<i64> {
    match value {
        Value::Array(a) => Some(a.len() as i64),
        Value::Object(o) => o.count(),
        _ => None,
    }
}

/// The key/value pairs `foreach` yields; `None` for values PHP cannot iterate.
pub(crate) fn iterate(value: &Value) -> Option<Vec<(Value, Value)>> {
    match value {
        Value::Array(a) => Some(a.iter().map(|(k, v)| (k.to_value(), v.clone())).collect()),
        Value::Object(o) => o.iterate(),
        _ => None,
    }
}

/// `iterator_to_array($value, $preserveKeys)` for arrays and traversable objects.
pub(crate) fn iterator_to_array(value: &Value, preserve_keys: bool) -> Result<Array> {
    if let (Value::Array(a), true) = (value, preserve_keys) {
        return Ok(a.clone());
    }
    let mut array = Array::new();
    for (key, item) in iterate(value).unwrap_or_default() {
        if preserve_keys {
            let key = with(|w| typo3_php::php::array_key(&key, w))?;
            array.insert(key, item);
        } else {
            array.push(item);
        }
    }
    Ok(array)
}

/// `array_values()`.
pub(crate) fn array_values(array: &Array) -> Array {
    array.values().cloned().collect()
}
