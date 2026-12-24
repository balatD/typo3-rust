//! Values PHP wrote as JSON.

use serde_json::Value as Json;

use crate::{Array, Key, Value};

pub fn from_json(json: &Json) -> Value {
    match json {
        Json::Null => Value::Null,
        Json::Bool(value) => Value::Bool(*value),
        Json::Number(number) => match number.as_i64() {
            Some(int) => Value::Int(int),
            None => Value::Float(number.as_f64().unwrap_or_default()),
        },
        Json::String(value) => value.as_str().into(),
        Json::Array(values) => Array::list(values.iter().map(from_json)).into(),
        Json::Object(entries) => Value::Array(
            entries
                .iter()
                .map(|(key, value)| (Key::from(key.as_str()), from_json(value)))
                .collect(),
        ),
    }
}

/// Whether a YAML file has exactly this value, including types and order.
pub fn yaml_has_value(yaml: &str, expected: &Json) -> bool {
    fn same(a: &Value, b: &Value) -> bool {
        match (a, b) {
            (Value::Array(a), Value::Array(b)) => {
                a.keys().eq(b.keys()) && a.values().zip(b.values()).all(|(a, b)| same(a, b))
            }
            _ => a == b,
        }
    }
    typo3_site::yaml::parse(yaml, false).is_ok_and(|value| same(&value, &from_json(expected)))
}
