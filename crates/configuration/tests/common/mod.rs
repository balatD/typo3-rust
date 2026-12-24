#![allow(dead_code)]

use typo3_configuration::{Array, Key, Value};
use typo3_core::package::Package;

pub fn package(key: &str, path: &str) -> Package {
    Package {
        key: key.to_string(),
        composer_name: None,
        path: path.to_string(),
    }
}

/// A value recorded with `JSON_PRESERVE_ZERO_FRACTION`.
pub fn json(json: &serde_json::Value) -> Value {
    match json {
        serde_json::Value::Null => Value::Null,
        serde_json::Value::Bool(value) => Value::Bool(*value),
        serde_json::Value::Number(value) => match value.as_i64() {
            Some(int) => Value::Int(int),
            None => Value::Float(value.as_f64().unwrap()),
        },
        serde_json::Value::String(value) => Value::from(value.as_str()),
        serde_json::Value::Array(values) => {
            Value::Array(Array::list(values.iter().map(self::json)))
        }
        serde_json::Value::Object(entries) => Value::Array(
            entries
                .iter()
                .map(|(key, value)| (Key::from(key.as_str()), self::json(value)))
                .collect(),
        ),
    }
}

/// The first difference in types, values or order, as path with both sides.
pub fn difference(actual: &Value, expected: &Value) -> Option<String> {
    let (Value::Array(a), Value::Array(b)) = (actual, expected) else {
        return (actual != expected).then(|| format!(": {actual:?}, expected {expected:?}"));
    };
    if !a.keys().eq(b.keys()) {
        let keys = |array: &Array| array.keys().map(Key::to_php_string).collect::<Vec<_>>();
        return Some(format!(": keys {:?}, expected {:?}", keys(a), keys(b)));
    }
    a.iter().zip(b.values()).find_map(|((key, a), b)| {
        difference(a, b).map(|difference| format!("/{}{difference}", key.to_php_string()))
    })
}
