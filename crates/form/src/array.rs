//! `ArrayUtility` and the PHP array functions the form framework uses.

use typo3_extbase::{Error, Result};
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
    value_at_path(array, path).cloned()
}

pub(crate) fn value_at_path<'a>(array: &'a Array, path: &str) -> Option<&'a Value> {
    let mut segments = path_segments(path).into_iter();
    let first = array.get(&Key::from_bytes(&segments.next()?))?;
    segments.try_fold(first, |value, segment| match value {
        Value::Array(array) => array.get(&Key::from_bytes(&segment)),
        _ => None,
    })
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

/// The value when it is an array.
pub(crate) fn as_array(value: &Value) -> Option<&Array> {
    match value {
        Value::Array(array) => Some(array),
        _ => None,
    }
}

/// Changes the arrays of a list, other entries stay.
pub(crate) fn map_arrays(
    list: &Array,
    mut change: impl FnMut(&Array) -> Result<Array>,
) -> Result<Array> {
    let entries = list.iter().map(|(key, entry)| {
        let entry = match entry {
            Value::Array(entry) => change(entry)?.into(),
            entry => entry.clone(),
        };
        Ok((key.clone(), entry))
    });
    entries.collect()
}

/// `ArrayUtility::flattenPlain()`: empty arrays vanish.
pub(crate) fn flatten_plain(array: &Array) -> Array {
    fn flatten(array: &Array, prefix: &str) -> Array {
        let parts: Vec<Array> = array
            .iter()
            .map(|(key, value)| {
                let path = format!("{prefix}{}", key_string(key).replace('.', "\\."));
                match value {
                    Value::Array(nested) => flatten(nested, &format!("{path}.")),
                    value => Array::from_iter([(path, value.clone())]),
                }
            })
            .collect();
        typo3_php::array::array_merge(&parts.iter().collect::<Vec<_>>())
    }
    flatten(array, "")
}

/// `ArrayProcessor::forEach()` with one processing: the paths that match, their values and the groups.
pub(crate) fn matching(array: &Array, expression: &str) -> Vec<(String, Value, Vec<String>)> {
    let expression = format!("#{expression}#");
    let mut found = Vec::new();
    for (key, value) in flatten_plain(array).iter() {
        let path = key_string(key);
        let captures = typo3_php::pcre::preg_match(expression.as_bytes(), path.as_bytes());
        if let Ok(Some(captures)) = captures {
            let group = |index| String::from_utf8_lossy(captures.get(index).unwrap_or_default());
            let groups = (0..captures.len()).map(|index| group(index).into_owned());
            let groups = groups.collect();
            found.push((path, value.clone(), groups));
        }
    }
    found
}

fn segments(path: &str, codes: [i64; 2]) -> Result<Vec<Key>> {
    let error = |code, message| Err(Error::new("RuntimeException", code, message));
    if path.is_empty() {
        return error(codes[0], "Path must not be empty");
    }
    let segments = path_segments(path);
    if segments.iter().any(Vec::is_empty) {
        return error(codes[1], "Invalid path segment specified");
    }
    Ok(segments.iter().map(|name| Key::from_bytes(name)).collect())
}

/// `setValueByPath()` with dots.
pub(crate) fn set_value_by_path(array: &mut Array, path: &str, value: Value) -> Result<()> {
    fn set(array: &mut Array, segments: &[Key], value: Value) {
        let Some((segment, rest)) = segments.split_first() else {
            return;
        };
        if rest.is_empty() {
            array.insert(segment.clone(), value);
            return;
        }
        let mut nested = match array.get(segment) {
            Some(Value::Array(nested)) => nested.clone(),
            _ => Array::new(),
        };
        set(&mut nested, rest, value);
        array.insert(segment.clone(), nested);
    }
    set(array, &segments(path, [1341406194, 1341406846])?, value);
    Ok(())
}

/// `stripTagsFromValuesRecursive()`.
pub(crate) fn strip_tags(array: &Array) -> Array {
    map(array, &|value| match value {
        Value::String(text) => Value::String(typo3_php::string::strip_tags(text, None)),
        value => value.clone(),
    })
}

/// `reIndexNumericArrayKeysRecursive()`: arrays without a string key become lists.
pub(crate) fn reindex(array: &Array) -> Array {
    let is_numeric = array.keys().all(|key| matches!(key, Key::Int(_)));
    let mut result = Array::new();
    for (key, value) in array.iter() {
        let value = match value {
            Value::Array(nested) => reindex(nested).into(),
            value => value.clone(),
        };
        match is_numeric {
            true => result.push(value),
            false => result.insert(key.clone(), value),
        }
    }
    result
}
