//! Property and parameter types: what PHP checks on assignment and what `TypeAdapter` reports.

use std::fmt;

use typo3_php::Value;
use typo3_php::php::Number;

use crate::persistence::{LAZY_LOADING_PROXY, OBJECT_STORAGE};

/// The types `TypeAdapter::getBuiltinType()` names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Builtin {
    Array,
    Bool,
    Float,
    Int,
    Iterable,
    Mixed,
    Object,
    String,
}

impl Builtin {
    pub fn as_str(self) -> &'static str {
        match self {
            Builtin::Array => "array",
            Builtin::Bool => "bool",
            Builtin::Float => "float",
            Builtin::Int => "int",
            Builtin::Iterable => "iterable",
            Builtin::Mixed => "mixed",
            Builtin::Object => "object",
            Builtin::String => "string",
        }
    }
}

/// The key and value types of a collection (`ObjectStorage<Post>`, `array<int, string>`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Collection {
    pub keys: Vec<Type>,
    pub values: Vec<Type>,
}

/// A single type (`TypeAdapter`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Type {
    pub builtin: Builtin,
    pub class_name: Option<String>,
    pub nullable: bool,
    pub collection: Option<Box<Collection>>,
}

impl Type {
    fn builtin(builtin: Builtin) -> Self {
        Self {
            builtin,
            class_name: None,
            nullable: false,
            collection: None,
        }
    }

    pub fn bool() -> Self {
        Self::builtin(Builtin::Bool)
    }

    pub fn float() -> Self {
        Self::builtin(Builtin::Float)
    }

    pub fn int() -> Self {
        Self::builtin(Builtin::Int)
    }

    pub fn string() -> Self {
        Self::builtin(Builtin::String)
    }

    /// `mixed`, also for properties without any type.
    pub fn mixed() -> Self {
        Self::builtin(Builtin::Mixed).nullable()
    }

    /// `array` without element types.
    pub fn array() -> Self {
        Self::builtin(Builtin::Array).of(vec![Self::int(), Self::string()], Self::mixed())
    }

    /// `T[]`, also `array<T>`.
    pub fn array_of(value: Type) -> Self {
        Self::builtin(Builtin::Array).of(vec![Self::int(), Self::string()], value)
    }

    /// `array<int, T>`, also `list<T>`.
    pub fn list_of(value: Type) -> Self {
        Self::builtin(Builtin::Array).of(vec![Self::int()], value)
    }

    pub fn iterable() -> Self {
        Self::builtin(Builtin::Iterable).of(vec![Self::int(), Self::string()], Self::mixed())
    }

    /// A class, interface or enum.
    pub fn object(class: &str) -> Self {
        Self {
            class_name: Some(class.trim_start_matches('\\').to_owned()),
            ..Self::builtin(Builtin::Object)
        }
    }

    pub fn date_time() -> Self {
        Self::object("DateTime")
    }

    /// `ObjectStorage<Class>`.
    pub fn object_storage(class: &str) -> Self {
        Self::object(OBJECT_STORAGE).of(vec![Self::int(), Self::string()], Self::object(class))
    }

    /// `Class|LazyLoadingProxy|null`, the type of a property with a lazy relation to one object.
    pub fn lazy(class: &str) -> Types {
        Types::union([Self::object(class), Self::object(LAZY_LOADING_PROXY)]).nullable()
    }

    pub fn nullable(mut self) -> Self {
        self.nullable = true;
        self
    }

    fn of(mut self, keys: Vec<Type>, value: Type) -> Self {
        self.collection = Some(Box::new(Collection {
            keys,
            values: vec![value],
        }));
        self
    }

    pub fn is_collection(&self) -> bool {
        self.collection.is_some()
    }

    /// The class name or the builtin type, as the type strings of Extbase use it.
    pub fn name(&self) -> &str {
        self.class_name
            .as_deref()
            .unwrap_or_else(|| self.builtin.as_str())
    }

    fn accepts(&self, value: &Value) -> bool {
        match (self.builtin, value) {
            (Builtin::Mixed, _)
            | (Builtin::Array | Builtin::Iterable, Value::Array(_))
            | (Builtin::Bool, Value::Bool(_))
            | (Builtin::Float, Value::Float(_))
            | (Builtin::Int, Value::Int(_))
            | (Builtin::String, Value::String(_)) => true,
            (Builtin::Iterable, Value::Object(object)) => object.instance_of("Traversable"),
            (Builtin::Object, Value::Object(object)) => self
                .class_name
                .as_deref()
                .is_none_or(|class| object.instance_of(class)),
            _ => false,
        }
    }
}

/// A PHP type declaration: a type or a union of types.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Types(Vec<Type>);

impl From<Type> for Types {
    fn from(value: Type) -> Self {
        Types(vec![value])
    }
}

impl Types {
    pub fn union(types: impl IntoIterator<Item = Type>) -> Self {
        Types(types.into_iter().collect())
    }

    pub fn nullable(self) -> Self {
        Types(self.0.into_iter().map(Type::nullable).collect())
    }

    pub(crate) fn is_nullable(&self) -> bool {
        self.0.iter().any(|t| t.nullable)
    }

    pub(crate) fn has_collection(&self) -> bool {
        self.0.iter().any(Type::is_collection)
    }

    /// The type name of a parameter in `ClassSchema`: union types have none.
    pub(crate) fn single_name(&self) -> Option<String> {
        match self.0.as_slice() {
            [single] => Some(single.name().to_owned()),
            _ => None,
        }
    }

    /// `Property::getTypes()`: the members of a union in the order of `symfony/type-info`,
    /// nothing for `mixed`.
    pub(crate) fn reported(&self) -> Vec<Type> {
        if self.0.iter().any(|t| t.builtin == Builtin::Mixed) {
            return Vec::new();
        }
        let mut types = self.0.clone();
        types.sort_by(|a, b| a.name().cmp(b.name()));
        types
    }

    /// The value as PHP assigns it in a file with strict types, `None` for a `TypeError`: only
    /// integers are converted, where a float is expected.
    pub(crate) fn assign(&self, value: Value) -> Option<Value> {
        let null = value.is_null() && self.is_nullable();
        if null || self.0.iter().any(|t| t.accepts(&value)) {
            return Some(value);
        }
        match value {
            Value::Int(int) if self.0.iter().any(|t| t.builtin == Builtin::Float) => {
                Some(Value::Float(int as f64))
            }
            _ => None,
        }
    }

    /// The scalar conversion of PHP in files without strict types
    /// (`zend_verify_weak_scalar_type_hint()`); values it does not convert are returned as they
    /// are.
    pub(crate) fn coerce(&self, value: Value) -> Value {
        if value.is_null() || self.assign(value.clone()).is_some() {
            return value;
        }
        let has = |builtin| self.0.iter().any(|t| t.builtin == builtin);
        let number = match &value {
            Value::Bool(bool) => Some(Number::Int(i64::from(*bool))),
            Value::Int(int) => Some(Number::Int(*int)),
            Value::Float(float) => Some(Number::Float(*float)),
            Value::String(string) => typo3_php::php::is_numeric(string),
            _ => None,
        };
        match number {
            Some(Number::Int(int)) if has(Builtin::Int) => return Value::Int(int),
            Some(Number::Int(int)) if has(Builtin::Float) => return Value::Float(int as f64),
            Some(Number::Float(float))
                if has(Builtin::Int) && !has(Builtin::Float) && float.abs() < i64::MAX as f64 =>
            {
                return Value::Int(float as i64);
            }
            Some(Number::Float(float)) if has(Builtin::Float) => return Value::Float(float),
            _ => {}
        }
        if has(Builtin::String) {
            let string = match &value {
                Value::Array(_) => None,
                Value::Object(object) => object.to_php_string(),
                scalar => {
                    typo3_php::php::to_string(scalar, &mut typo3_php::Warnings(&mut Vec::new()))
                        .ok()
                }
            };
            return string.map_or(value, Value::String);
        }
        if has(Builtin::Bool) && !matches!(value, Value::Array(_) | Value::Object(_)) {
            return Value::Bool(value.to_bool());
        }
        value
    }

    /// Whether PHP converts between scalars where the calling file has no strict types.
    pub(crate) fn has_scalar(&self) -> bool {
        self.0.iter().any(|t| {
            matches!(
                t.builtin,
                Builtin::Bool | Builtin::Float | Builtin::Int | Builtin::String
            )
        })
    }
}

/// `zend_type_to_string()`, as error messages show the type.
impl fmt::Display for Types {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut names: Vec<&str> = self
            .0
            .iter()
            .filter_map(|t| t.class_name.as_deref())
            .collect();
        for builtin in [
            Builtin::Iterable,
            Builtin::Object,
            Builtin::Array,
            Builtin::String,
            Builtin::Int,
            Builtin::Float,
            Builtin::Bool,
        ] {
            if self
                .0
                .iter()
                .any(|t| t.builtin == builtin && t.class_name.is_none())
            {
                names.push(builtin.as_str());
            }
        }
        match names.as_slice() {
            [] => f.write_str("mixed"),
            [single] if self.is_nullable() => write!(f, "?{single}"),
            names => {
                f.write_str(&names.join("|"))?;
                if self.is_nullable() {
                    f.write_str("|null")?;
                }
                Ok(())
            }
        }
    }
}

/// `zend_zval_value_name()`: the type of a value in error messages.
pub(crate) fn value_name(value: &Value) -> String {
    match value {
        Value::Null => "null".into(),
        Value::Bool(true) => "true".into(),
        Value::Bool(false) => "false".into(),
        Value::Int(_) => "int".into(),
        Value::Float(_) => "float".into(),
        Value::String(_) => "string".into(),
        Value::Array(_) => "array".into(),
        Value::Object(object) => object.class_name().to_owned(),
    }
}
