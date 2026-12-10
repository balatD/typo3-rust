//! PHP's dynamically typed values as they flow through `stdWrap()` and `getData()`.

use indexmap::IndexMap;

use crate::php;

/// A PHP array; integer keys are stored in their decimal form, as PHP normalizes "1" to 1.
pub type Array = IndexMap<String, Value>;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
    Array(Array),
}

impl Value {
    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }

    /// `(string)$value`; arrays become "Array" as in PHP (which also warns).
    pub fn to_php_string(&self) -> String {
        match self {
            Value::Null | Value::Bool(false) => String::new(),
            Value::Bool(true) => "1".to_string(),
            Value::Int(i) => i.to_string(),
            Value::Float(f) => php::float_to_string(*f),
            Value::String(s) => s.clone(),
            Value::Array(_) => "Array".to_string(),
        }
    }

    /// PHP truthiness.
    pub fn truthy(&self) -> bool {
        match self {
            Value::Null => false,
            Value::Bool(b) => *b,
            Value::Int(i) => *i != 0,
            Value::Float(f) => *f != 0.0,
            Value::String(s) => !s.is_empty() && s != "0",
            Value::Array(a) => !a.is_empty(),
        }
    }

    /// `(int)$value`.
    pub fn to_int(&self) -> i64 {
        match self {
            Value::Null | Value::Bool(false) => 0,
            Value::Bool(true) => 1,
            Value::Int(i) => *i,
            Value::Float(f) => php::float_to_int(*f),
            Value::String(s) => php::string_to_int(s),
            Value::Array(a) => i64::from(!a.is_empty()),
        }
    }

    /// `(float)$value`.
    pub fn to_float(&self) -> f64 {
        match self {
            Value::Null | Value::Bool(false) => 0.0,
            Value::Bool(true) => 1.0,
            Value::Int(i) => *i as f64,
            Value::Float(f) => *f,
            Value::String(s) => php::string_to_float(s),
            Value::Array(a) => f64::from(u8::from(!a.is_empty())),
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::String(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&Array> {
        match self {
            Value::Array(a) => Some(a),
            _ => None,
        }
    }

    pub(crate) fn is_scalar(&self) -> bool {
        !matches!(self, Value::Null | Value::Array(_))
    }

    /// The `?string` a typed PHP parameter or event property coerces this value to.
    pub(crate) fn to_nullable_string(&self) -> Option<String> {
        (!self.is_null()).then(|| self.to_php_string())
    }
}

impl From<&str> for Value {
    fn from(value: &str) -> Self {
        Value::String(value.to_string())
    }
}

impl From<String> for Value {
    fn from(value: String) -> Self {
        Value::String(value)
    }
}

impl From<i64> for Value {
    fn from(value: i64) -> Self {
        Value::Int(value)
    }
}

impl From<bool> for Value {
    fn from(value: bool) -> Self {
        Value::Bool(value)
    }
}

impl From<f64> for Value {
    fn from(value: f64) -> Self {
        Value::Float(value)
    }
}

impl From<Option<String>> for Value {
    fn from(value: Option<String>) -> Self {
        value.map_or(Value::Null, Value::String)
    }
}

impl From<Array> for Value {
    fn from(value: Array) -> Self {
        Value::Array(value)
    }
}
