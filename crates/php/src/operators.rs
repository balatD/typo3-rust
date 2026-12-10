//! PHP 8.3 arithmetic operators and the `(int)`, `(float)` and `(array)` casts.

use crate::error::Warnings;
use crate::php::{self, Number};
use crate::{Array, Error, Value};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Arithmetic {
    Add,
    Sub,
    Mul,
    Div,
    Pow,
}

impl Arithmetic {
    fn sigil(self) -> &'static str {
        match self {
            Arithmetic::Add => "+",
            Arithmetic::Sub => "-",
            Arithmetic::Mul => "*",
            Arithmetic::Div => "/",
            Arithmetic::Pow => "**",
        }
    }
}

fn operand_error(sigil: &str, a: &Value, b: &Value) -> Error {
    Error::type_error(format!(
        "Unsupported operand types: {} {sigil} {}",
        php::type_name(a),
        php::type_name(b)
    ))
}

/// `zendi_try_convert_scalar_to_number()`, `None` for operands that make the operation fail.
fn to_number(value: &Value, w: &mut Warnings) -> Option<Number> {
    match value {
        Value::Null | Value::Bool(false) => Some(Number::Int(0)),
        Value::Bool(true) => Some(Number::Int(1)),
        Value::Int(i) => Some(Number::Int(*i)),
        Value::Float(f) => Some(Number::Float(*f)),
        Value::String(s) => {
            let numeric = php::numeric(s, true)?;
            if numeric.trailing {
                w.warning("A non-numeric value encountered");
            }
            Some(numeric.number)
        }
        Value::Array(_) | Value::Object(_) => None,
    }
}

/// `zendi_try_get_long()`, `None` for operands that make the operation fail.
fn to_int_operand(value: &Value, w: &mut Warnings) -> Option<i64> {
    match value {
        Value::Null | Value::Bool(false) => Some(0),
        Value::Bool(true) => Some(1),
        Value::Int(i) => Some(*i),
        Value::Float(f) => Some(php::float_to_int_checked(*f, w)),
        Value::String(s) => {
            let numeric = php::numeric(s, true)?;
            if numeric.trailing {
                w.warning("A non-numeric value encountered");
            }
            match numeric.number {
                Number::Int(i) => Some(i),
                Number::Float(f) => {
                    let i = php::float_to_int_capped(f);
                    if i as f64 != f {
                        w.deprecated(format!(
                            "Implicit conversion from float-string \"{}\" to int loses precision",
                            String::from_utf8_lossy(s)
                        ));
                    }
                    Some(i)
                }
            }
        }
        Value::Array(_) | Value::Object(_) => None,
    }
}

/// `+`, `-`, `*`, `/` and `**`.
pub fn arithmetic(op: Arithmetic, a: &Value, b: &Value, w: &mut Warnings) -> Result<Value, Error> {
    if op == Arithmetic::Add
        && let (Value::Array(x), Value::Array(y)) = (a, b)
    {
        let mut union = x.clone();
        for (key, value) in y.iter() {
            if union.get(key).is_none() {
                union.insert(key.clone(), value.clone());
            }
        }
        return Ok(Value::Array(union));
    }
    let x = to_number(a, w).ok_or_else(|| operand_error(op.sigil(), a, b))?;
    let y = to_number(b, w).ok_or_else(|| operand_error(op.sigil(), a, b))?;
    let float = |n: Number| match n {
        Number::Int(i) => i as f64,
        Number::Float(f) => f,
    };
    Ok(match (op, x, y) {
        (Arithmetic::Add, Number::Int(i), Number::Int(j)) => i
            .checked_add(j)
            .map_or(Value::Float(i as f64 + j as f64), Value::Int),
        (Arithmetic::Sub, Number::Int(i), Number::Int(j)) => i
            .checked_sub(j)
            .map_or(Value::Float(i as f64 - j as f64), Value::Int),
        (Arithmetic::Mul, Number::Int(i), Number::Int(j)) => i
            .checked_mul(j)
            .map_or(Value::Float(i as f64 * j as f64), Value::Int),
        (Arithmetic::Add, _, _) => Value::Float(float(x) + float(y)),
        (Arithmetic::Sub, _, _) => Value::Float(float(x) - float(y)),
        (Arithmetic::Mul, _, _) => Value::Float(float(x) * float(y)),
        (Arithmetic::Div, _, _) => {
            if float(y) == 0.0 {
                return Err(Error::new(
                    Error::DIVISION_BY_ZERO_ERROR,
                    "Division by zero",
                ));
            }
            match (x, y) {
                (Number::Int(i64::MIN), Number::Int(-1)) => Value::Float(i64::MIN as f64 / -1.0),
                (Number::Int(i), Number::Int(j)) if i % j == 0 => Value::Int(i / j),
                _ => Value::Float(float(x) / float(y)),
            }
        }
        (Arithmetic::Pow, Number::Int(base), Number::Int(exponent)) => int_pow(base, exponent),
        (Arithmetic::Pow, _, _) => Value::Float(float(x).powf(float(y))),
    })
}

/// `pow_function_base()` for two integers: exact while it fits, then float.
fn int_pow(base: i64, exponent: i64) -> Value {
    if exponent < 0 {
        return Value::Float((base as f64).powf(exponent as f64));
    }
    if exponent == 0 {
        return Value::Int(1);
    }
    if base == 0 {
        return Value::Int(0);
    }
    let (mut l1, mut l2, mut i) = (1i64, base, exponent);
    while i >= 1 {
        if i % 2 != 0 {
            i -= 1;
            match l1.checked_mul(l2) {
                Some(product) => l1 = product,
                None => return Value::Float(l1 as f64 * l2 as f64 * (l2 as f64).powf(i as f64)),
            }
        } else {
            i /= 2;
            match l2.checked_mul(l2) {
                Some(square) => l2 = square,
                None => return Value::Float(l1 as f64 * (l2 as f64 * l2 as f64).powf(i as f64)),
            }
        }
    }
    Value::Int(l1)
}

/// `%`.
pub fn modulo(a: &Value, b: &Value, w: &mut Warnings) -> Result<Value, Error> {
    let x = to_int_operand(a, w).ok_or_else(|| operand_error("%", a, b))?;
    let y = to_int_operand(b, w).ok_or_else(|| operand_error("%", a, b))?;
    if y == 0 {
        return Err(Error::new(Error::DIVISION_BY_ZERO_ERROR, "Modulo by zero"));
    }
    Ok(Value::Int(if y == -1 { 0 } else { x % y }))
}

/// `(int) $value` (`zval_get_long()`).
pub fn to_int(value: &Value, w: &mut Warnings) -> i64 {
    match value {
        Value::Null | Value::Bool(false) => 0,
        Value::Bool(true) => 1,
        Value::Int(i) => *i,
        Value::Float(f) => php::float_to_int(*f),
        Value::String(s) => match php::numeric(s, true) {
            None => 0,
            Some(numeric) => match numeric.number {
                Number::Int(i) => i,
                Number::Float(f) => php::float_to_int_capped(f),
            },
        },
        Value::Array(a) => i64::from(!a.is_empty()),
        Value::Object(o) => {
            w.warning(format!(
                "Object of class {} could not be converted to int",
                o.class_name()
            ));
            1
        }
    }
}

/// `(float) $value` (`zval_get_double()`).
pub fn to_float(value: &Value, w: &mut Warnings) -> f64 {
    match value {
        Value::Null | Value::Bool(false) => 0.0,
        Value::Bool(true) => 1.0,
        Value::Int(i) => *i as f64,
        Value::Float(f) => *f,
        Value::String(s) => {
            let start = s
                .iter()
                .take_while(|c| matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c))
                .count();
            php::strtod(&s[start..]).0
        }
        Value::Array(a) => f64::from(u8::from(!a.is_empty())),
        Value::Object(o) => {
            w.warning(format!(
                "Object of class {} could not be converted to float",
                o.class_name()
            ));
            1.0
        }
    }
}

/// `(array) $value` for scalars and arrays; objects become their properties.
pub fn to_array(value: &Value) -> Array {
    match value {
        Value::Null => Array::new(),
        Value::Array(a) => a.clone(),
        Value::Object(o) => o.properties(),
        other => std::iter::once(other.clone()).collect(),
    }
}
