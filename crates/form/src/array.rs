//! `ArrayUtility` and the PHP array functions the form framework uses.

use typo3_php::{Array, Key, Value};

/// `convertBooleanStringsToBooleanRecursive()`.
pub(crate) fn convert_boolean_strings(array: &Array) -> Array {
    map(array, &|value| match value.as_str() {
        Some("true") => Value::Bool(true),
        Some("false") => Value::Bool(false),
        _ => value.clone(),
    })
}

fn map(array: &Array, scalar: &dyn Fn(&Value) -> Value) -> Array {
    let entries = array.iter().map(|(key, value)| {
        let value = match value {
            Value::Array(nested) => map(nested, scalar).into(),
            value => scalar(value),
        };
        (key.clone(), value)
    });
    entries.collect()
}

/// `removeNullValuesRecursive()`.
pub(crate) fn remove_null_values(array: &Array) -> Array {
    let mut result = array.clone();
    for (key, value) in array.iter() {
        match value {
            Value::Null => drop(result.remove(key)),
            Value::Array(nested) => result.insert(key.clone(), remove_null_values(nested)),
            _ => {}
        }
    }
    result
}

/// `sortArrayWithIntegerKeys()`.
pub(crate) fn sort_integer_keys(array: &Array) -> Array {
    if array.keys().all(|key| matches!(key, Key::Int(_))) {
        typo3_php::sort::ksort(array)
    } else {
        array.clone()
    }
}

/// `sortArrayWithIntegerKeysRecursive()`.
pub(crate) fn sort_integer_keys_recursive(array: &Array) -> Array {
    let entries = sort_integer_keys(array);
    let entries = entries.iter().map(|(key, value)| {
        let value = match value {
            Value::Array(nested) => sort_integer_keys_recursive(nested).into(),
            value => value.clone(),
        };
        (key.clone(), value)
    });
    entries.collect()
}

/// `getValueByPath()` with dots, `None` for a `MissingArrayPathException`.
pub(crate) fn value_by_path(array: &Array, path: &str) -> Option<Value> {
    let mut value = Value::Array(array.clone());
    for segment in path_segments(path) {
        let Value::Array(array) = &value else {
            return None;
        };
        value = array.get(&Key::from_bytes(&segment))?.clone();
    }
    Some(value)
}

/// `str_getcsv($path, '.', '"', '\\')`.
pub(crate) fn path_segments(path: &str) -> Vec<Vec<u8>> {
    typo3_php::standard::str_getcsv(path.as_bytes(), b'.', b'"', Some(b'\\'))
}

/// `implode('.', $path)` and `(string)$key`.
pub(crate) fn key_string(key: &Key) -> String {
    match key {
        Key::Int(int) => int.to_string(),
        Key::String(name) => String::from_utf8_lossy(name).into_owned(),
    }
}

/// `$value ?? null`.
pub(crate) fn isset<'a>(array: &'a Array, name: &str) -> Option<&'a Value> {
    array.get(&name.into()).filter(|value| !value.is_null())
}
