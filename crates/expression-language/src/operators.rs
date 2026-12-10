//! PHP 8.3 arithmetic, bitwise and string operators.

use crate::error::Warnings;
use crate::php::{self, Number};
use crate::{Error, Value};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Arithmetic {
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
fn to_int(value: &Value, w: &mut Warnings) -> Option<i64> {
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

fn int_pair(sigil: &str, a: &Value, b: &Value, w: &mut Warnings) -> Result<(i64, i64), Error> {
    let x = to_int(a, w).ok_or_else(|| operand_error(sigil, a, b))?;
    let y = to_int(b, w).ok_or_else(|| operand_error(sigil, a, b))?;
    Ok((x, y))
}

/// `+`, `-`, `*`, `/` and `**` (also the `pow()` function).
pub(crate) fn arithmetic(
    op: Arithmetic,
    a: &Value,
    b: &Value,
    w: &mut Warnings,
) -> Result<Value, Error> {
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
                None => {
                    return Value::Float(l1 as f64 * (l2 as f64 * l2 as f64).powf(i as f64));
                }
            }
        }
    }
    Value::Int(l1)
}

/// `%`.
pub(crate) fn modulo(a: &Value, b: &Value, w: &mut Warnings) -> Result<Value, Error> {
    let (x, y) = int_pair("%", a, b, w)?;
    if y == 0 {
        return Err(Error::new(Error::DIVISION_BY_ZERO_ERROR, "Modulo by zero"));
    }
    Ok(Value::Int(if y == -1 { 0 } else { x % y }))
}

#[derive(Clone, Copy)]
pub(crate) enum Bitwise {
    Or,
    And,
    Xor,
    ShiftLeft,
    ShiftRight,
}

/// `|`, `&`, `^`, `<<` and `>>`; the first three work bytewise on two strings.
pub(crate) fn bitwise(op: Bitwise, a: &Value, b: &Value, w: &mut Warnings) -> Result<Value, Error> {
    if let (Value::String(x), Value::String(y), Bitwise::Or | Bitwise::And | Bitwise::Xor) =
        (a, b, op)
    {
        let (longer, shorter) = if x.len() >= y.len() { (x, y) } else { (y, x) };
        let combine = |p: u8, q: u8| match op {
            Bitwise::Or => p | q,
            Bitwise::And => p & q,
            _ => p ^ q,
        };
        let mut result: Vec<u8> = shorter
            .iter()
            .zip(longer.iter())
            .map(|(&p, &q)| combine(q, p))
            .collect();
        if let Bitwise::Or = op {
            result.extend_from_slice(&longer[shorter.len()..]);
        }
        return Ok(Value::String(result));
    }
    let sigil = match op {
        Bitwise::Or => "|",
        Bitwise::And => "&",
        Bitwise::Xor => "^",
        Bitwise::ShiftLeft => "<<",
        Bitwise::ShiftRight => ">>",
    };
    let (x, y) = int_pair(sigil, a, b, w)?;
    Ok(Value::Int(match op {
        Bitwise::Or => x | y,
        Bitwise::And => x & y,
        Bitwise::Xor => x ^ y,
        Bitwise::ShiftLeft | Bitwise::ShiftRight if y < 0 => {
            return Err(Error::new(
                Error::ARITHMETIC_ERROR,
                "Bit shift by negative number",
            ));
        }
        Bitwise::ShiftLeft if y >= 64 => 0,
        Bitwise::ShiftLeft => ((x as u64) << y) as i64,
        Bitwise::ShiftRight if y >= 64 => {
            if x < 0 {
                -1
            } else {
                0
            }
        }
        Bitwise::ShiftRight => x >> y,
    }))
}

/// Unary `~`.
pub(crate) fn bitwise_not(value: &Value, w: &mut Warnings) -> Result<Value, Error> {
    match value {
        Value::Int(i) => Ok(Value::Int(!i)),
        Value::Float(f) => Ok(Value::Int(!php::float_to_int_checked(*f, w))),
        Value::String(s) => Ok(Value::String(s.iter().map(|c| !c).collect())),
        _ => Err(Error::type_error(format!(
            "Cannot perform bitwise not on {}",
            php::value_name(value)
        ))),
    }
}

/// `.`, the `~` operator of expressions.
pub(crate) fn concat(a: &Value, b: &Value, w: &mut Warnings) -> Result<Value, Error> {
    let mut result = php::to_string(a, w)?;
    result.extend(php::to_string(b, w)?);
    Ok(Value::String(result))
}
