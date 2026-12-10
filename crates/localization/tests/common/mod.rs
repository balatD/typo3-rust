//! Fixture helpers shared by the oracle tests.

#![allow(dead_code)]

use std::path::PathBuf;

use serde_json::Value as Json;
use typo3_php::{Array, Value};

pub fn repository_root() -> String {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

pub fn fixture(name: &str) -> Json {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

pub fn string(value: &Json) -> String {
    value
        .as_str()
        .unwrap_or_else(|| panic!("not a string: {value}"))
        .to_string()
}

pub fn strings(value: &Json) -> Vec<String> {
    value
        .as_array()
        .map(|values| values.iter().map(string).collect())
        .unwrap_or_default()
}

/// A PHP value recorded as JSON: arrays as `[key, value]` pairs.
pub fn php_value(value: &Json) -> Value {
    match value {
        Json::Null => Value::Null,
        Json::Bool(b) => Value::Bool(*b),
        Json::Number(n) => n
            .as_i64()
            .map(Value::Int)
            .unwrap_or_else(|| Value::Float(n.as_f64().unwrap())),
        Json::String(s) => Value::String(s.as_bytes().to_vec()),
        Json::Array(pairs) => Value::Array(php_array(pairs)),
        Json::Object(_) => panic!("objects are recorded as pairs"),
    }
}

pub fn php_array(pairs: &[Json]) -> Array {
    let mut array = Array::new();
    for pair in pairs {
        let key = match &pair[0] {
            Json::Number(n) => typo3_php::Key::Int(n.as_i64().unwrap()),
            other => typo3_php::Key::from(string(other).as_str()),
        };
        array.insert(key, php_value(&pair[1]));
    }
    array
}
