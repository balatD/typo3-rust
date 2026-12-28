//! PHP semantics the DataHandler code relies on: array access, casts, `empty()`, list helpers of
//! `GeneralUtility` and `MathUtility`, and conversions between PHP values and database values.

use typo3_database::{Row, Value as DbValue};
use typo3_php::{Array, Key, Value, Warnings};

/// `$array[$key]` with a string key, normalized like PHP does (`"5"` is the integer key 5).
pub fn get<'a>(array: &'a Array, key: &str) -> Option<&'a Value> {
    array.get(&Key::from(key))
}

/// `$value[$key]` if the value is an array.
pub fn item<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    match value {
        Value::Array(array) => get(array, key),
        _ => None,
    }
}

/// `$array[$a][$b]...` along a path of string keys.
pub fn path<'a>(array: &'a Array, keys: &[&str]) -> Option<&'a Value> {
    let (first, rest) = keys.split_first()?;
    let mut value = get(array, first)?;
    for key in rest {
        value = item(value, key)?;
    }
    Some(value)
}

/// The array stored at a key, if it is one.
pub fn array_at<'a>(array: &'a Array, key: &str) -> Option<&'a Array> {
    match get(array, key) {
        Some(Value::Array(inner)) => Some(inner),
        _ => None,
    }
}

/// The array at a path of keys, if there is one.
pub fn array_path<'a>(array: &'a Array, keys: &[&str]) -> Option<&'a Array> {
    match path(array, keys) {
        Some(Value::Array(inner)) => Some(inner),
        _ => None,
    }
}

/// `(int)$value`.
pub fn int(value: &Value) -> i64 {
    typo3_php::operators::to_int(value, &mut Warnings(&mut Vec::new()))
}

/// `(int)($array[$key] ?? 0)`.
pub fn int_at(array: &Array, key: &str) -> i64 {
    get(array, key).map_or(0, int)
}

/// `(float)$value`.
pub fn float(value: &Value) -> f64 {
    typo3_php::operators::to_float(value, &mut Warnings(&mut Vec::new()))
}

/// `(string)$value`; arrays become "Array" and invalid UTF-8 is replaced.
pub fn string(value: &Value) -> String {
    String::from_utf8_lossy(&bytes(value)).into_owned()
}

/// `(string)$value` as bytes.
pub fn bytes(value: &Value) -> Vec<u8> {
    typo3_php::php::to_string(value, &mut Warnings(&mut Vec::new())).unwrap_or_default()
}

/// `(string)($array[$key] ?? '')`.
pub fn string_at(array: &Array, key: &str) -> String {
    get(array, key).map(string).unwrap_or_default()
}

/// `(bool)$value`.
pub fn bool(value: &Value) -> bool {
    value.to_bool()
}

/// `(bool)($array[$key] ?? false)`.
pub fn bool_at(array: &Array, key: &str) -> bool {
    get(array, key).is_some_and(Value::to_bool)
}

/// `empty($value)` of a possibly missing value.
pub fn empty(value: Option<&Value>) -> bool {
    value.is_none_or(|value| !value.to_bool())
}

/// `isset($value)`: present and not null.
pub fn isset(value: Option<&Value>) -> bool {
    value.is_some_and(|value| !value.is_null())
}

/// `$a == $b`.
pub fn loose_equals(a: &Value, b: &Value) -> bool {
    typo3_php::compare::equals(a, b, &mut Warnings(&mut Vec::new()))
}

/// `$a === $b`.
pub fn identical(a: &Value, b: &Value) -> bool {
    typo3_php::compare::identical(a, b)
}

/// `$a <=> $b`.
pub fn compare(a: &Value, b: &Value) -> i32 {
    typo3_php::compare::compare(a, b, &mut Warnings(&mut Vec::new()))
}

/// `MathUtility::canBeInterpretedAsInteger()`.
pub fn can_be_interpreted_as_integer(value: &Value) -> bool {
    match value {
        Value::Int(_) => true,
        Value::String(bytes) => std::str::from_utf8(bytes)
            .is_ok_and(|s| s.parse::<i64>().is_ok_and(|i| i.to_string() == s)),
        Value::Float(_) | Value::Bool(_) => {
            let text = string(value);
            text.parse::<i64>().is_ok_and(|i| i.to_string() == text)
        }
        _ => false,
    }
}

/// `MathUtility::canBeInterpretedAsInteger()` of a string.
pub fn is_integer_string(value: &str) -> bool {
    value.parse::<i64>().is_ok_and(|i| i.to_string() == value)
}

/// `MathUtility::forceIntegerInRange()`.
pub fn force_integer_in_range(value: &Value, min: i64, max: i64, default: i64) -> i64 {
    let value = match int(value) {
        0 => default,
        value => value,
    };
    value.max(min).min(max)
}

/// PHP `trim()` with the default characters.
pub fn trim(value: &str) -> &str {
    value.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B'])
}

/// `GeneralUtility::trimExplode()`.
pub fn trim_explode(delimiter: &str, value: &str, remove_empty: bool) -> Vec<String> {
    value
        .split(delimiter)
        .map(|part| trim(part).to_string())
        .filter(|part| !remove_empty || !part.is_empty())
        .collect()
}

/// `GeneralUtility::intExplode()`.
pub fn int_explode(delimiter: &str, value: &str, remove_empty: bool) -> Vec<i64> {
    value
        .split(delimiter)
        .filter(|part| !remove_empty || !part.is_empty())
        .map(|part| int(&Value::from(part)))
        .collect()
}

/// `GeneralUtility::inList()`.
pub fn in_list(list: &str, item: &str) -> bool {
    !item.contains(',') && format!(",{list},").contains(&format!(",{item},"))
}

/// `GeneralUtility::revExplode()`.
pub fn rev_explode(delimiter: &str, value: &str, limit: usize) -> Vec<String> {
    if limit <= 1 {
        return vec![value.to_string()];
    }
    let mut parts: Vec<String> = value
        .rsplitn(limit, delimiter)
        .map(str::to_string)
        .collect();
    parts.reverse();
    parts
}

/// `array_unique()` of strings, keeping the first occurrence.
pub fn unique(values: Vec<String>) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
    for value in values {
        if !seen.contains(&value) {
            seen.push(value);
        }
    }
    seen
}

/// A string key of an array, as a PHP string.
pub fn key_string(key: &Key) -> String {
    match key {
        Key::Int(i) => i.to_string(),
        Key::String(s) => String::from_utf8_lossy(s).into_owned(),
    }
}

/// The value of a database column as PHP's PDO SQLite driver returns it.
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

/// A database row as PHP array.
pub fn row_to_array(row: &Row) -> Array {
    row.iter()
        .map(|(column, value)| (column.as_str(), from_db(value)))
        .collect()
}

/// A PHP value as parameter of a statement, before the column type conversion of the
/// connection: booleans and floats become their PHP strings.
pub fn to_db(value: &Value) -> DbValue {
    match value {
        Value::Null => DbValue::Null,
        Value::Bool(true) => DbValue::Text("1".into()),
        Value::Bool(false) => DbValue::Text(String::new()),
        Value::Int(i) => DbValue::Int(*i),
        Value::Float(f) => DbValue::Text(typo3_php::php::float_to_string(*f)),
        Value::String(bytes) => match String::from_utf8(bytes.clone()) {
            Ok(text) => DbValue::Text(text),
            Err(error) => DbValue::Blob(error.into_bytes()),
        },
        other => DbValue::Text(string(other)),
    }
}

/// A value that is bound with the type of its column. As text a `false` would be empty, which PostgreSQL
/// does not take for a number.
pub fn column_value(value: &Value) -> DbValue {
    match value {
        Value::Bool(value) => DbValue::Bool(*value),
        value => to_db(value),
    }
}

/// A PHP field array as database row, for statements with the types of the columns.
pub fn array_to_row(array: &Array) -> Row {
    array
        .iter()
        .map(|(key, value)| (key_string(key), column_value(value)))
        .collect()
}

/// `json_encode()` with default flags; `None` where PHP returns false.
pub fn json_encode(value: &Value) -> Option<String> {
    typo3_php::format::json_encode(value, 0).map(|json| String::from_utf8_lossy(&json).into_owned())
}

/// `json_decode($json, true)`: objects become arrays; `None` for invalid JSON and `null`.
pub fn json_decode(json: &str) -> Option<Value> {
    let parsed: serde_json::Value = serde_json::from_str(json).ok()?;
    let value = from_json(&parsed);
    (!value.is_null()).then_some(value)
}

/// A JSON value as PHP value, like `json_decode($json, true)` builds it.
pub fn from_json(value: &serde_json::Value) -> Value {
    match value {
        serde_json::Value::Null => Value::Null,
        serde_json::Value::Bool(b) => Value::Bool(*b),
        serde_json::Value::Number(n) => match n.as_i64() {
            Some(i) => Value::Int(i),
            None => Value::Float(n.as_f64().unwrap_or(0.0)),
        },
        serde_json::Value::String(s) => Value::from(s.as_str()),
        serde_json::Value::Array(items) => Value::Array(items.iter().map(from_json).collect()),
        serde_json::Value::Object(map) => Value::Array(
            map.iter()
                .map(|(key, value)| (Key::from(key.as_str()), from_json(value)))
                .collect(),
        ),
    }
}

/// A JSON value of the TCA snapshot as PHP value.
pub fn tca_value(value: &serde_json::Value) -> Value {
    from_json(value)
}

/// `md5()` as lower-case hex.
pub fn md5(data: &[u8]) -> String {
    use md5::{Digest, Md5};
    Md5::digest(data)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// `array_replace_recursive()`.
pub fn array_replace_recursive(array: &Array, replacements: &Array) -> Array {
    typo3_php::standard::array_replace_recursive(array, replacements)
}

/// `ArrayUtility::mergeRecursiveWithOverrule($original, $overrule)` with default flags: values of
/// the overrule replace those of the original, arrays are merged recursively, an array is kept
/// against a scalar and `'__UNSET'` removes the key.
pub fn merge_recursive_with_overrule(original: &Array, overrule: &Array) -> Array {
    let mut result = original.clone();
    for (key, value) in overrule.iter() {
        if value.as_str() == Some("__UNSET") {
            result.remove(key);
            continue;
        }
        match (result.get(key), value) {
            (Some(Value::Array(existing)), Value::Array(inner)) => {
                let merged = merge_recursive_with_overrule(existing, inner);
                result.insert(key.clone(), Value::Array(merged));
            }
            (Some(Value::Array(_)), _) => {}
            _ => {
                result.insert(key.clone(), value.clone());
            }
        }
    }
    result
}

/// `array_merge()` of two arrays.
pub fn array_merge(a: &Array, b: &Array) -> Array {
    typo3_php::array::array_merge(&[a, b])
}

/// `array_diff_key($array, array_flip($keys))`.
pub fn without_keys(array: &Array, keys: &[&str]) -> Array {
    array
        .iter()
        .filter(|(key, _)| !keys.contains(&key_string(key).as_str()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

/// `sprintf()` with string arguments for `%s` and `%d` placeholders.
/// `@sprintf()`: `None` where PHP throws (too few arguments).
pub fn sprintf(format: &str, arguments: &[Value]) -> Option<String> {
    typo3_php::format::sprintf(
        format.as_bytes(),
        arguments,
        typo3_php::format::FormatArguments::Variadic,
        &mut Warnings(&mut Vec::new()),
    )
    .ok()
    .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}
