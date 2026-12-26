//! Records as PageRepository passes them around: the database row in column order plus
//! computed properties like `_LOCALIZED_UID`.

use indexmap::IndexMap;
use typo3_database::{Row, Value};

/// A PHP record array.
pub type Record = IndexMap<String, Field>;

/// A value of a record.
#[derive(Debug, Clone, PartialEq)]
pub enum Field {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
    /// A nested array, e.g. `_MOUNT_PAGE`.
    Array(Record),
    /// A `Page` object created from a record, e.g. `_TRANSLATION_SOURCE`.
    Page(Box<Record>),
}

impl Field {
    /// PHP `(int)`.
    pub fn as_int(&self) -> i64 {
        match self {
            Field::Null | Field::Array(_) | Field::Page(_) => 0,
            Field::Bool(b) => i64::from(*b),
            Field::Int(i) => *i,
            Field::Float(f) => *f as i64,
            Field::Text(s) => Value::Text(s.clone()).as_int(),
        }
    }

    /// PHP `(string)` of a scalar.
    pub fn as_string(&self) -> String {
        match self {
            Field::Null | Field::Bool(false) => String::new(),
            Field::Bool(true) => "1".to_string(),
            Field::Int(i) => i.to_string(),
            Field::Float(f) => Value::Float(*f).as_string(),
            Field::Text(s) => s.clone(),
            Field::Array(_) | Field::Page(_) => "Array".to_string(),
        }
    }

    /// PHP `(bool)`.
    pub fn is_truthy(&self) -> bool {
        match self {
            Field::Null => false,
            Field::Bool(b) => *b,
            Field::Int(i) => *i != 0,
            Field::Float(f) => *f != 0.0,
            Field::Text(s) => !s.is_empty() && s != "0",
            Field::Array(a) => !a.is_empty(),
            Field::Page(_) => true,
        }
    }
}

impl From<Value> for Field {
    fn from(value: Value) -> Self {
        match value {
            Value::Null => Field::Null,
            Value::Int(i) => Field::Int(i),
            Value::Float(f) => Field::Float(f),
            Value::Text(s) => Field::Text(s),
            Value::Bool(b) => Field::Bool(b),
            Value::Blob(b) => Field::Text(String::from_utf8_lossy(&b).into_owned()),
        }
    }
}

impl From<i64> for Field {
    fn from(value: i64) -> Self {
        Field::Int(value)
    }
}

impl From<&str> for Field {
    fn from(value: &str) -> Self {
        Field::Text(value.to_string())
    }
}

/// A fetched row as record.
pub fn from_row(row: Row) -> Record {
    row.into_iter()
        .map(|(column, value)| (column, Field::from(value)))
        .collect()
}

/// `(int)($record[$key] ?? 0)`.
pub(crate) fn int(record: &Record, key: &str) -> i64 {
    record.get(key).map_or(0, Field::as_int)
}

/// `isset($record[$key])`.
pub(crate) fn isset(record: &Record, key: &str) -> bool {
    record.get(key).is_some_and(|field| *field != Field::Null)
}

/// `(bool)($record[$key] ?? false)`.
pub(crate) fn truthy(record: &Record, key: &str) -> bool {
    record.get(key).is_some_and(Field::is_truthy)
}
