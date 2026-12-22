//! PHP values as seen by expressions.

use std::fmt;
use std::rc::Rc;

use indexmap::IndexMap;

use crate::Error;

/// A PHP value.
#[derive(Clone)]
pub enum Value {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    /// PHP strings are byte strings and need not be valid UTF-8.
    String(Vec<u8>),
    Array(Array),
    Object(Rc<dyn Object>),
}

impl Value {
    pub fn object(object: impl Object + 'static) -> Self {
        Value::Object(Rc::new(object))
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }

    /// The string, if this is a string that is valid UTF-8.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::String(bytes) => std::str::from_utf8(bytes).ok(),
            _ => None,
        }
    }

    /// PHP truthiness, as used by `if ($value)`.
    pub fn to_bool(&self) -> bool {
        match self {
            Value::Null => false,
            Value::Bool(b) => *b,
            Value::Int(i) => *i != 0,
            Value::Float(f) => *f != 0.0,
            Value::String(s) => !(s.is_empty() || s == b"0"),
            Value::Array(a) => !a.is_empty(),
            Value::Object(_) => true,
        }
    }
}

impl fmt::Debug for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Null => f.write_str("null"),
            Value::Bool(b) => write!(f, "{b}"),
            Value::Int(i) => write!(f, "{i}"),
            Value::Float(x) => write!(f, "{x:?}"),
            Value::String(s) => write!(f, "{:?}", String::from_utf8_lossy(s)),
            Value::Array(a) => f.debug_map().entries(a.iter()).finish(),
            Value::Object(o) => write!(f, "object({})", o.class_name()),
        }
    }
}

impl From<bool> for Value {
    fn from(value: bool) -> Self {
        Value::Bool(value)
    }
}

impl From<i64> for Value {
    fn from(value: i64) -> Self {
        Value::Int(value)
    }
}

impl From<i32> for Value {
    fn from(value: i32) -> Self {
        Value::Int(value.into())
    }
}

impl From<f64> for Value {
    fn from(value: f64) -> Self {
        Value::Float(value)
    }
}

impl From<&str> for Value {
    fn from(value: &str) -> Self {
        Value::String(value.as_bytes().to_vec())
    }
}

impl From<String> for Value {
    fn from(value: String) -> Self {
        Value::String(value.into_bytes())
    }
}

impl From<Vec<u8>> for Value {
    fn from(value: Vec<u8>) -> Self {
        Value::String(value)
    }
}

impl From<Array> for Value {
    fn from(value: Array) -> Self {
        Value::Array(value)
    }
}

impl<T: Into<Value>> From<Option<T>> for Value {
    fn from(value: Option<T>) -> Self {
        value.map_or(Value::Null, Into::into)
    }
}

/// A PHP array key.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Int(i64),
    String(Vec<u8>),
}

impl Key {
    /// PHP's key normalisation: canonical decimal integer strings become integer keys.
    pub fn from_bytes(bytes: &[u8]) -> Self {
        let canonical = std::str::from_utf8(bytes)
            .ok()
            .and_then(|s| s.parse::<i64>().ok().filter(|i| i.to_string() == s));
        match canonical {
            Some(i) => Key::Int(i),
            None => Key::String(bytes.to_vec()),
        }
    }

    pub fn to_value(&self) -> Value {
        match self {
            Key::Int(i) => Value::Int(*i),
            Key::String(s) => Value::String(s.clone()),
        }
    }
}

impl From<i64> for Key {
    fn from(value: i64) -> Self {
        Key::Int(value)
    }
}

impl From<&str> for Key {
    fn from(value: &str) -> Self {
        Key::from_bytes(value.as_bytes())
    }
}

impl From<String> for Key {
    fn from(value: String) -> Self {
        Key::from_bytes(value.as_bytes())
    }
}

impl From<&[u8]> for Key {
    fn from(value: &[u8]) -> Self {
        Key::from_bytes(value)
    }
}

#[derive(Clone, Default)]
struct Entries {
    map: IndexMap<Key, Value>,
    next_index: Option<i64>,
}

/// A PHP array: an ordered map with integer and string keys. Cloning is cheap.
#[derive(Clone, Default)]
pub struct Array(Rc<Entries>);

impl Array {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.0.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.map.is_empty()
    }

    pub fn get(&self, key: &Key) -> Option<&Value> {
        self.0.map.get(key)
    }

    /// Sets a value; an existing key keeps its position, like `$array[$key] = $value`.
    pub fn insert(&mut self, key: impl Into<Key>, value: impl Into<Value>) {
        let key = key.into();
        let entries = Rc::make_mut(&mut self.0);
        if let Key::Int(i) = key {
            let next = i.saturating_add(1);
            if entries.next_index.is_none_or(|current| next > current) {
                entries.next_index = Some(next);
            }
        }
        entries.map.insert(key, value.into());
    }

    /// Appends with the next integer key, like `$array[] = $value`.
    pub fn push(&mut self, value: impl Into<Value>) {
        let key = self.0.next_index.unwrap_or(0);
        self.insert(key, value);
    }

    pub fn iter(&self) -> impl Iterator<Item = (&Key, &Value)> {
        self.0.map.iter()
    }

    /// `unset($array[$key])`: the remaining entries keep their order and the next index.
    pub fn remove(&mut self, key: &Key) -> Option<Value> {
        if self.0.map.contains_key(key) {
            Rc::make_mut(&mut self.0).map.shift_remove(key)
        } else {
            None
        }
    }

    pub fn values(&self) -> impl Iterator<Item = &Value> {
        self.0.map.values()
    }

    pub fn ptr_eq(&self, other: &Array) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }

    /// The value of a key for modification in place (`$array[$key] = ...` on an element).
    pub fn get_mut(&mut self, key: &Key) -> Option<&mut Value> {
        if !self.0.map.contains_key(key) {
            return None;
        }
        Rc::make_mut(&mut self.0).map.get_mut(key)
    }

    /// `array_key_exists($key, $array)`.
    pub fn contains_key(&self, key: &Key) -> bool {
        self.0.map.contains_key(key)
    }

    /// `array_keys($array)`.
    pub fn keys(&self) -> impl Iterator<Item = &Key> {
        self.0.map.keys()
    }

    /// The first entry (`reset()` with `key()`).
    pub fn first(&self) -> Option<(&Key, &Value)> {
        self.0.map.first()
    }

    /// The last entry (`end()` with `key()`).
    pub fn last(&self) -> Option<(&Key, &Value)> {
        self.0.map.last()
    }
}

impl fmt::Debug for Array {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map().entries(self.iter()).finish()
    }
}

impl<V: Into<Value>> FromIterator<V> for Array {
    fn from_iter<I: IntoIterator<Item = V>>(iter: I) -> Self {
        let mut array = Array::new();
        for value in iter {
            array.push(value);
        }
        array
    }
}

impl<K: Into<Key>, V: Into<Value>> FromIterator<(K, V)> for Array {
    fn from_iter<I: IntoIterator<Item = (K, V)>>(iter: I) -> Self {
        let mut array = Array::new();
        for (key, value) in iter {
            array.insert(key, value);
        }
        array
    }
}

/// A PHP object exposed to expressions: `obj.property`, `obj.method()`, comparisons.
pub trait Object {
    /// The class name, as `get_class()` returns it.
    fn class_name(&self) -> &str;

    /// A public property, `None` when it is not defined (PHP warns and yields null).
    fn property(&self, name: &str) -> Option<Value> {
        let _ = name;
        None
    }

    /// Reads a property from outside the class; a protected or private one throws an `Error`.
    fn read_property(&self, name: &str) -> Result<Option<Value>, Error> {
        Ok(self.property(name))
    }

    /// All properties in declaration order, compared by `==` and `<` between objects of one class.
    fn properties(&self) -> Array {
        Array::new()
    }

    /// The properties visible from outside the class, as `get_object_vars()` and
    /// `json_encode()` see them.
    fn public_properties(&self) -> Array {
        self.properties()
    }

    /// Whether `is_callable([$object, $name])` holds. PHP method names are case-insensitive.
    fn has_method(&self, name: &str) -> bool {
        let _ = name;
        false
    }

    /// Calls a method that `has_method()` accepted, with positional arguments.
    fn call_method(&self, name: &str, arguments: Vec<Value>) -> Result<Value, Error> {
        let _ = arguments;
        Err(Error::new(
            Error::ERROR,
            format!("Call to undefined method {}::{name}()", self.class_name()),
        ))
    }

    /// The result of `__toString()`, `None` for objects that are not stringable.
    fn to_php_string(&self) -> Option<Vec<u8>> {
        None
    }

    /// `$object instanceof $class` for parent classes and interfaces; the class itself always
    /// matches. PHP class names are case-insensitive.
    fn instance_of(&self, class: &str) -> bool {
        class.eq_ignore_ascii_case(self.class_name())
    }

    /// Whether the object implements `ArrayAccess`.
    fn is_array_access(&self) -> bool {
        false
    }

    /// `ArrayAccess::offsetExists()`.
    fn offset_exists(&self, offset: &Value) -> bool {
        let _ = offset;
        false
    }

    /// `ArrayAccess::offsetGet()`.
    fn offset_get(&self, offset: &Value) -> Result<Value, Error> {
        let _ = offset;
        Ok(Value::Null)
    }

    /// The key/value pairs `foreach` yields for a `Traversable`, `None` for other objects.
    fn iterate(&self) -> Option<Vec<(Value, Value)>> {
        None
    }

    /// `Countable::count()`, `None` for objects that are not countable.
    fn count(&self) -> Option<i64> {
        None
    }

    /// `clone $object`, `None` for objects that never change, which can be shared.
    fn php_clone(&self) -> Option<Value> {
        None
    }

    /// The object as `Any`, for ports that need their concrete type back.
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        None
    }

    /// The properties `serialize()` writes, with PHP's name mangling (`"\0*\0name"` for
    /// protected, `"\0Class\0name"` for private properties); `None` serializes as `N;`.
    fn serialized_properties(&self) -> Option<Array> {
        None
    }
}
