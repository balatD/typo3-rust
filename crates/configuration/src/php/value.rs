//! Values that are only known when the configuration is loaded, and conditions. PHP files have no
//! other objects, so both are objects here until they are written as YAML.

use crate::{Array, Key, Value};

/// A condition in YAML, or its result if it does not depend on the instance.
#[derive(Debug, Clone, PartialEq)]
pub enum Condition {
    Known(bool),
    Yaml(Value),
}

impl Condition {
    pub fn negate(self) -> Self {
        match self {
            Condition::Known(result) => Condition::Known(!result),
            Condition::Yaml(yaml) => Condition::Yaml(match single(&yaml, "not") {
                Some(inner) => inner.clone(),
                None => mapping([("not", yaml)]),
            }),
        }
    }
}

pub fn mapping<const N: usize>(entries: [(&str, Value); N]) -> Value {
    let entries = entries.into_iter();
    Value::Array(
        entries
            .map(|(key, value)| (Key::from(key), value))
            .collect(),
    )
}

/// The value of a mapping with only this key.
pub fn single<'a>(yaml: &'a Value, name: &str) -> Option<&'a Value> {
    let array = yaml.as_array().filter(|array| array.len() == 1)?;
    array.get(name)
}

/// `$get`, `$if` or `$unfinished`, with the condition it is the result of.
pub fn dynamic(yaml: Value, condition: Option<Value>) -> Value {
    let mut entries = Array::new();
    entries.insert("yaml", yaml);
    if let Some(condition) = condition {
        entries.insert("condition", condition);
    }
    Value::Object(entries)
}

pub fn get(reference: Value) -> Value {
    dynamic(mapping([("$get", reference)]), None)
}

pub fn enum_case(class: &str, name: &str, value: Value) -> Value {
    let class = ("class", class.into());
    let entries = [class, ("name", name.into()), ("value", value)];
    match mapping(entries) {
        Value::Array(entries) => Value::Object(entries),
        value => value,
    }
}

/// "yaml" or "condition" of a dynamic value, "name" or "value" of a case.
pub fn part<'a>(value: &'a Value, name: &str) -> Option<&'a Value> {
    match value {
        Value::Object(entries) => entries.get(name),
        _ => None,
    }
}

pub fn is_dynamic(value: &Value) -> bool {
    match value {
        Value::Array(array) => array.values().any(is_dynamic),
        value => part(value, "yaml").is_some(),
    }
}

pub fn to_yaml(value: &Value) -> Value {
    match value {
        Value::Array(array) => {
            let entries = array.iter();
            let entries = entries.map(|(key, value)| (key.clone(), to_yaml(value)));
            Value::Array(entries.collect())
        }
        Value::Object(_) => match part(value, "yaml") {
            Some(yaml) => to_yaml(yaml),
            None => part(value, "value").cloned().unwrap_or(Value::Null),
        },
        value => value.clone(),
    }
}

/// `===`
pub fn is_identical(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Array(a), Value::Array(b)) => {
            a.keys().eq(b.keys()) && a.values().zip(b.values()).all(|(a, b)| is_identical(a, b))
        }
        _ => a == b,
    }
}

/// The operations of a branch.
pub fn conditional(condition: Condition, mut then: Vec<Value>, other: Vec<Value>) -> Vec<Value> {
    let condition = match condition {
        Condition::Known(true) => return then,
        Condition::Known(false) => return other,
        condition if then.is_empty() && !other.is_empty() => {
            return conditional(condition.negate(), other, then);
        }
        Condition::Yaml(condition) => condition,
    };
    if then.is_empty() {
        return Vec::new();
    }
    let mut entry = Array::new();
    entry.insert("when", condition);
    match then.as_mut_slice() {
        [Value::Array(only)] if !only.contains_key("when") => {
            for (key, value) in std::mem::take(only) {
                entry.insert(key, value);
            }
        }
        _ => entry.insert("operations", Array::list(then).into()),
    }
    if !other.is_empty() {
        entry.insert("else", Array::list(other).into());
    }
    vec![entry.into()]
}

pub fn choice(condition: Condition, then: Value, other: Value) -> Value {
    let condition = match condition {
        Condition::Known(true) => return then,
        Condition::Known(false) => return other,
        Condition::Yaml(condition) => condition,
    };
    let result = match (&then, &other) {
        (Value::Bool(true), Value::Bool(false)) => Some(Condition::Yaml(condition.clone())),
        (Value::Bool(false), Value::Bool(true)) => {
            Some(Condition::Yaml(condition.clone()).negate())
        }
        _ => None,
    };
    let result = result.and_then(|condition| match condition {
        Condition::Yaml(condition) => Some(condition),
        Condition::Known(_) => None,
    });
    let choice = mapping([("when", condition), ("then", then), ("else", other)]);
    dynamic(mapping([("$if", choice)]), result)
}

pub fn key_value(key: Key) -> Value {
    match key {
        Key::Int(key) => Value::Int(key),
        Key::String(key) => Value::String(key),
    }
}

/// A value as key of an array, `None` for types PHP converts.
pub fn as_key(value: &Value) -> Option<Key> {
    match value {
        Value::Int(key) => Some(Key::Int(*key)),
        Value::String(key) => Some(Key::from(key.as_str())),
        _ => None,
    }
}

pub fn path_value(path: Vec<Key>) -> Value {
    Array::list(path.into_iter().map(key_value)).into()
}

/// The constants of PHP and TYPO3 that are the same everywhere.
pub fn constant(name: &str) -> Option<Value> {
    Some(match name.to_ascii_lowercase().as_str() {
        "true" => Value::Bool(true),
        "false" => Value::Bool(false),
        "null" => Value::Null,
        _ => match name {
            "TYPO3" => Value::Bool(true),
            "LF" => "\n".into(),
            "CR" => "\r".into(),
            "CRLF" => "\r\n".into(),
            "PHP_INT_MAX" => Value::Int(i64::MAX),
            "PHP_INT_MIN" => Value::Int(i64::MIN),
            "PHP_INT_SIZE" => Value::Int(8),
            "E_ERROR" => Value::Int(1),
            "E_WARNING" => Value::Int(2),
            "E_PARSE" => Value::Int(4),
            "E_NOTICE" => Value::Int(8),
            "E_CORE_ERROR" => Value::Int(16),
            "E_CORE_WARNING" => Value::Int(32),
            "E_COMPILE_ERROR" => Value::Int(64),
            "E_COMPILE_WARNING" => Value::Int(128),
            "E_USER_ERROR" => Value::Int(256),
            "E_USER_WARNING" => Value::Int(512),
            "E_USER_NOTICE" => Value::Int(1024),
            "E_RECOVERABLE_ERROR" => Value::Int(4096),
            "E_DEPRECATED" => Value::Int(8192),
            "E_USER_DEPRECATED" => Value::Int(16384),
            // Of PHP before 8.4, which the converter runs
            "E_ALL" => Value::Int(32767),
            _ => return None,
        },
    })
}
