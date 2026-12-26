//! Fixture helpers shared by the oracle tests.

#![allow(dead_code)]

use std::path::PathBuf;

use serde_json::{Value as Json, json};
use typo3_core::{Environment, Package, PackageManager};
use typo3_site::value::{Array, Key, Value, float_export};
use typo3_site::{Context, Error};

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
    value.as_str().unwrap().to_string()
}

/// A context for the recorded instance; `/repository` is this checkout.
pub fn context(environment: &Json, env: &Json, sites: Option<PathBuf>) -> Context {
    let root = repository_root();
    let packages = environment["packages"].as_array().unwrap();
    let mut mounts: Vec<(String, PathBuf)> = packages
        .iter()
        .map(|package| {
            (
                string(&package["path"]),
                PathBuf::from(string(&package["realPath"]).replacen("/repository", &root, 1)),
            )
        })
        .collect();
    mounts.push((
        "/repository/".to_string(),
        PathBuf::from(format!("{root}/")),
    ));
    let sites_path = string(&environment["sitesPath"]);
    if let Some(sites) = sites {
        mounts.push((format!("{sites_path}/"), sites));
    }
    Context {
        environment: Environment {
            project_path: string(&environment["projectPath"]),
            public_path: string(&environment["publicPath"]),
            mounts,
            mtimes: Default::default(),
        },
        packages: PackageManager {
            active: packages
                .iter()
                .map(|package| Package {
                    key: string(&package["key"]),
                    composer_name: package["composerName"].as_str().map(str::to_string),
                    path: string(&package["path"]),
                })
                .collect(),
        },
        sites_path,
        env: env
            .as_object()
            .map(|env| {
                env.iter()
                    .map(|(name, value)| (name.clone(), string(value)))
                    .collect()
            })
            .unwrap_or_default(),
    }
}

/// A PHP value in the oracle's notation: arrays as `[key, value]` pairs, floats and
/// objects wrapped.
pub fn encode(value: &Value) -> Json {
    match value {
        Value::Null => Json::Null,
        Value::Bool(bool) => json!(bool),
        Value::Int(int) => json!(int),
        Value::Float(float) => json!({ "float": float_export(*float) }),
        Value::String(string) => json!(string),
        Value::Array(array) => pairs(array),
        Value::Object(array) => json!({ "object": pairs(array) }),
    }
}

pub fn pairs(array: &Array) -> Json {
    Json::Array(
        array
            .iter()
            .map(|(key, value)| json!([key_json(key), encode(value)]))
            .collect(),
    )
}

pub fn key_json(key: &Key) -> Json {
    match key {
        Key::Int(int) => json!(int),
        Key::String(string) => json!(string),
    }
}

/// The reverse of `encode()`.
pub fn decode(value: &Json) -> Value {
    match value {
        Json::Null => Value::Null,
        Json::Bool(bool) => Value::Bool(*bool),
        Json::Number(number) => Value::Int(number.as_i64().unwrap()),
        Json::String(string) => Value::String(string.clone()),
        Json::Array(entries) => Value::Array(decode_pairs(entries)),
        Json::Object(object) => {
            if let Some(float) = object.get("float") {
                Value::Float(match float.as_str().unwrap() {
                    "INF" => f64::INFINITY,
                    "-INF" => f64::NEG_INFINITY,
                    "NAN" => f64::NAN,
                    float => float.parse().unwrap(),
                })
            } else {
                Value::Object(decode_pairs(object["object"].as_array().unwrap()))
            }
        }
    }
}

fn decode_pairs(entries: &[Json]) -> Array {
    entries
        .iter()
        .map(|pair| {
            let key = match &pair[0] {
                Json::Number(number) => Key::Int(number.as_i64().unwrap()),
                key => Key::String(string(key)),
            };
            (key, decode(&pair[1]))
        })
        .collect()
}

/// An exception as the oracle records it; messages of YAML syntax errors and `TypeError`s
/// are compared up to where they quote the parser or the PHP engine.
pub fn error_json(error: &Error) -> Json {
    json!({ "class": error.class, "code": error.code, "message": comparable_message(error.class, error.code, &error.message) })
}

pub fn expected_error(error: &Json) -> Json {
    let class = string(&error["class"]);
    let code = error["code"].as_i64().unwrap();
    json!({ "class": class, "code": code, "message": comparable_message(&class, code, &string(&error["message"])) })
}

pub fn comparable_message(class: &str, code: i64, message: &str) -> String {
    if class == "TypeError" {
        return String::new();
    }
    match code {
        1740817000 => message
            .split_once("has syntax errors: ")
            .map_or(message, |(prefix, _)| prefix)
            .to_string(),
        1711024370 => message
            .split_once("\": ")
            .map_or(message, |(prefix, _)| prefix)
            .to_string(),
        _ => message.to_string(),
    }
}

/// The first place where `actual` differs from `expected`, with a readable path.
pub fn first_difference(expected: &Json, actual: &Json, path: &str) -> Option<String> {
    match (expected, actual) {
        (Json::Array(e), Json::Array(a)) => {
            for (index, (e, a)) in e.iter().zip(a).enumerate() {
                let key = match e.get(0) {
                    Some(Json::String(key)) if e.as_array().is_some_and(|pair| pair.len() == 2) => {
                        key.clone()
                    }
                    _ => index.to_string(),
                };
                if let Some(difference) = first_difference(e, a, &format!("{path}/{key}")) {
                    return Some(difference);
                }
            }
            (e.len() != a.len()).then(|| {
                format!(
                    "{path}: {} expected entries, {} actual: expected {expected}, actual {actual}",
                    e.len(),
                    a.len()
                )
            })
        }
        (Json::Object(e), Json::Object(a)) => e
            .iter()
            .find_map(|(key, e)| {
                first_difference(
                    e,
                    a.get(key).unwrap_or(&Json::Null),
                    &format!("{path}/{key}"),
                )
            })
            .or_else(|| {
                a.keys()
                    .find(|key| !e.contains_key(*key))
                    .map(|key| format!("{path}/{key}: unexpected {}", a[key]))
            }),
        _ if expected != actual => Some(format!("{path}: expected {expected}, actual {actual}")),
        _ => None,
    }
}

/// Fails with all collected differences.
pub fn assert_no_failures(failures: &[String], total: usize, what: &str) {
    assert!(
        failures.is_empty(),
        "{} of {total} {what} differ from upstream:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
