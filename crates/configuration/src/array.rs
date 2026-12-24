//! PHP array access by path and the array functions the configuration uses.

use crate::{Array, Error, Key, Value};

/// `$array[$k1][$k2]... ?? null`.
pub fn get<'a>(array: &'a Array, path: &[Key]) -> Option<&'a Value> {
    let (first, rest) = path.split_first()?;
    let mut value = array.get(first.clone())?;
    for key in rest {
        value = value.get(key.clone())?;
    }
    (!value.is_null()).then_some(value)
}

/// `get()` with a path of string keys.
pub fn at<'a>(array: &'a Array, path: &[&str]) -> Option<&'a Value> {
    let path: Vec<Key> = path.iter().map(|key| Key::from(*key)).collect();
    get(array, &path)
}

/// `(string)($array[$k1][$k2]... ?? '')`.
pub fn string_at(array: &Array, path: &[&str]) -> String {
    at(array, path).map_or(String::new(), Value::to_php_string)
}

/// `$value` as an array for writing: null and false become an empty array, any other scalar is an
/// error.
pub fn writable(value: &mut Value) -> Result<&mut Array, Error> {
    if matches!(value, Value::Null | Value::Bool(false)) {
        *value = Value::Array(Array::new());
    }
    match value {
        Value::Array(array) => Ok(array),
        value => Err(Error::new(format!(
            "cannot write into a value of type {}",
            value.gettype()
        ))),
    }
}

/// `&$array[$k1][$k2]...`: missing keys are created with null.
pub fn entry<'a>(array: &'a mut Array, path: &[Key]) -> Result<&'a mut Value, Error> {
    let (first, rest) = path
        .split_first()
        .ok_or_else(|| Error::new("the path is empty"))?;
    if !array.contains_key(first.clone()) {
        array.insert(first.clone(), Value::Null);
    }
    let value = array.get_mut(first.clone()).expect("inserted above");
    if rest.is_empty() {
        return Ok(value);
    }
    entry(writable(value)?, rest)
}

/// `$array[$k1][$k2]... = $value` with a path of string keys.
pub fn set_at(array: &mut Array, path: &[&str], value: impl Into<Value>) -> Result<(), Error> {
    let path: Vec<Key> = path.iter().map(|key| Key::from(*key)).collect();
    *entry(array, &path)? = value.into();
    Ok(())
}

/// `unset($array[$k1][$k2]...)`.
pub fn unset(array: &mut Array, path: &[Key]) {
    match path {
        [] => {}
        [key] => {
            array.remove(key.clone());
        }
        [key, rest @ ..] => {
            if let Some(Value::Array(nested)) = array.get_mut(key.clone()) {
                unset(nested, rest);
            }
        }
    }
}

/// `array_merge($a, $b)`.
pub fn merge(a: &Array, b: &Array) -> Array {
    let mut result = Array::new();
    for (key, value) in a.iter().chain(b.iter()) {
        match key {
            Key::Int(_) => result.push(value.clone()),
            Key::String(_) => result.insert(key.clone(), value.clone()),
        }
    }
    result
}

/// `array_replace_recursive($array, $replacement)`.
pub fn replace_recursive(array: &mut Array, replacement: &Array) {
    for (key, value) in replacement.iter() {
        match (array.get_mut(key.clone()), value) {
            (Some(Value::Array(nested)), Value::Array(value)) => replace_recursive(nested, value),
            _ => array.insert(key.clone(), value.clone()),
        }
    }
}
