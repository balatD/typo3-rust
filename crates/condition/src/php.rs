//! PHP calling conventions for the ported classes: case-insensitive method lookup, arity,
//! parameter coercion and the messages PHP 8.2 raises. Messages leave out the "passed in" and
//! "called in" file locations, which differ between PHP and Rust.

use typo3_php::php::{self as zend, Number};
use typo3_php::{Error, Value};

/// A method call on a ported class, coercive like a call from an expression.
pub(crate) struct Call {
    class: String,
    pub(crate) method: &'static str,
    args: Vec<Value>,
}

/// The declared name of `name` among `methods`; PHP method names are case-insensitive.
pub(crate) fn find_method(methods: &[&'static str], name: &str) -> Option<&'static str> {
    methods
        .iter()
        .copied()
        .find(|method| method.eq_ignore_ascii_case(name))
}

/// The type name PHP 8.2 puts into `TypeError` messages.
pub(crate) fn given(value: &Value) -> String {
    match value {
        Value::Bool(_) => "bool".to_string(),
        _ => zend::type_name(value),
    }
}

pub(crate) fn too_few_arguments(
    function: &str,
    passed: usize,
    required: usize,
    exactly: bool,
) -> Error {
    Error::new(
        Error::ARGUMENT_COUNT_ERROR,
        format!(
            "Too few arguments to function {function}(), {passed} passed and {} {required} expected",
            if exactly { "exactly" } else { "at least" }
        ),
    )
}

pub(crate) fn type_error(
    function: &str,
    position: usize,
    name: &str,
    expected: &str,
    value: &Value,
) -> Error {
    Error::type_error(format!(
        "{function}(): Argument #{position} (${name}) must be of type {expected}, {} given",
        given(value)
    ))
}

/// `$value->method(...$arguments)` from userland code.
pub(crate) fn call(value: &Value, method: &str, arguments: Vec<Value>) -> Result<Value, Error> {
    match value {
        Value::Object(object) if object.has_method(method) => object.call_method(method, arguments),
        Value::Object(object) => Err(Error::new(
            Error::ERROR,
            format!(
                "Call to undefined method {}::{method}()",
                object.class_name()
            ),
        )),
        other => Err(Error::new(
            Error::ERROR,
            format!(
                "Call to a member function {method}() on {}",
                zend::type_name(other)
            ),
        )),
    }
}

/// `$value->name`, null (with a warning) where PHP cannot read the property.
pub(crate) fn property(value: &Value, name: &str) -> Value {
    match value {
        Value::Object(object) => object.property(name).unwrap_or(Value::Null),
        _ => Value::Null,
    }
}

/// `(string)$value`.
pub(crate) fn to_string(value: &Value) -> Result<Vec<u8>, Error> {
    zend::to_string(value, &mut typo3_php::Warnings(&mut Vec::new()))
}

/// A `string` parameter of a function declared in a `strict_types` file, called from there.
pub(crate) fn strict_string(
    value: &Value,
    function: &str,
    position: usize,
    name: &str,
) -> Result<Vec<u8>, Error> {
    match value {
        Value::String(s) => Ok(s.clone()),
        other => Err(type_error(function, position, name, "string", other)),
    }
}

impl Call {
    /// Resolves `name` among the declared `methods` of `class`.
    pub(crate) fn new(
        class: &str,
        methods: &[&'static str],
        name: &str,
        args: Vec<Value>,
    ) -> Result<Self, Error> {
        let method = find_method(methods, name).ok_or_else(|| {
            Error::new(
                Error::ERROR,
                format!("Call to undefined method {class}::{name}()"),
            )
        })?;
        Ok(Self {
            class: class.to_string(),
            method,
            args,
        })
    }

    fn function(&self) -> String {
        format!("{}::{}", self.class, self.method)
    }

    /// The arity check of a userland method; surplus arguments are ignored.
    pub(crate) fn expect(&self, required: usize, has_optional: bool) -> Result<(), Error> {
        if self.args.len() < required {
            return Err(too_few_arguments(
                &self.function(),
                self.args.len(),
                required,
                !has_optional,
            ));
        }
        Ok(())
    }

    /// The arity check of an internal method.
    pub(crate) fn expect_exactly(&self, count: usize) -> Result<(), Error> {
        if self.args.len() != count {
            return Err(Error::new(
                Error::ARGUMENT_COUNT_ERROR,
                format!(
                    "{}() expects exactly {count} argument{}, {} given",
                    self.function(),
                    if count == 1 { "" } else { "s" },
                    self.args.len()
                ),
            ));
        }
        Ok(())
    }

    pub(crate) fn arg(&self, index: usize) -> Option<&Value> {
        self.args.get(index)
    }

    /// A `string` parameter of a userland method in coercive mode.
    pub(crate) fn string(&self, index: usize, name: &str) -> Result<Vec<u8>, Error> {
        let value = &self.args[index];
        let error = || type_error(&self.function(), index + 1, name, "string", value);
        match value {
            Value::Null | Value::Array(_) => Err(error()),
            Value::Object(object) => object.to_php_string().ok_or_else(error),
            other => to_string(other),
        }
    }

    /// An `int` parameter of a userland method in coercive mode.
    pub(crate) fn int(&self, index: usize, name: &str) -> Result<i64, Error> {
        let value = &self.args[index];
        let error = || type_error(&self.function(), index + 1, name, "int", value);
        let float = |f: f64| {
            if (i64::MIN as f64..-(i64::MIN as f64)).contains(&f) {
                Ok(f as i64)
            } else {
                Err(error())
            }
        };
        match value {
            Value::Int(i) => Ok(*i),
            Value::Bool(b) => Ok(i64::from(*b)),
            Value::Float(f) => float(*f),
            Value::String(s) => match zend::numeric(s, true) {
                Some(numeric) => match numeric.number {
                    Number::Int(i) => Ok(i),
                    Number::Float(f) => float(f),
                },
                None => Err(error()),
            },
            _ => Err(error()),
        }
    }

    /// A `bool` parameter of a userland method in coercive mode.
    pub(crate) fn bool(&self, index: usize, name: &str) -> Result<bool, Error> {
        let value = &self.args[index];
        match value {
            Value::Null | Value::Array(_) | Value::Object(_) => {
                Err(type_error(&self.function(), index + 1, name, "bool", value))
            }
            other => Ok(other.to_bool()),
        }
    }

    /// A `string` parameter of an internal method in coercive mode (null is deprecated).
    pub(crate) fn internal_string(&self, index: usize, name: &str) -> Result<Vec<u8>, Error> {
        zend::string_parameter(
            &self.args[index],
            &self.function(),
            index + 1,
            name,
            &mut typo3_php::Warnings(&mut Vec::new()),
        )
    }
}
