//! Conversions of the Zend engine (PHP 8.3) that expressions rely on.

use crate::error::Warnings;
use crate::{Error, Key, Value};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Number {
    Int(i64),
    Float(f64),
}

impl Number {
    pub fn into_value(self) -> Value {
        match self {
            Number::Int(i) => Value::Int(i),
            Number::Float(f) => Value::Float(f),
        }
    }
}

/// Result of `_is_numeric_string_ex()`.
pub struct Numeric {
    pub number: Number,
    /// 1 or -1 when an integer string exceeds the integer range.
    pub overflow: i8,
    /// Set for leading-numeric strings such as `"12abc"`, only accepted with `allow_errors`.
    pub trailing: bool,
}

fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

/// `_is_numeric_string_ex()` with a requested double value.
pub fn numeric(s: &[u8], allow_errors: bool) -> Option<Numeric> {
    if s.is_empty() {
        return None;
    }
    let s = &s[s.iter().take_while(|&&c| is_space(c)).count()..];
    let at = |i: usize| s.get(i).copied().unwrap_or(0);
    let negative = at(0) == b'-';
    let mut ptr = usize::from(matches!(at(0), b'-' | b'+'));
    let mut overflow = 0;
    let mut double = false;
    let mut digits = 0;
    let mut value: u64 = 0;
    if at(ptr).is_ascii_digit() {
        while at(ptr) == b'0' {
            ptr += 1;
        }
        while digits < 20 {
            let c = at(ptr);
            if c.is_ascii_digit() {
                value = value.wrapping_mul(10).wrapping_add(u64::from(c - b'0'));
                digits += 1;
                ptr += 1;
                continue;
            }
            if c == b'.' {
                double = true;
            } else if c == b'e' || c == b'E' {
                let mut e = ptr + 1;
                if matches!(at(e), b'-' | b'+') {
                    ptr = e;
                    e += 1;
                }
                double = at(e).is_ascii_digit();
            }
            break;
        }
        if digits >= 20 {
            overflow = if negative { -1 } else { 1 };
            double = true;
        }
    } else if at(ptr) == b'.' && at(ptr + 1).is_ascii_digit() {
        double = true;
    } else {
        return None;
    }
    let mut float = 0.0;
    if double {
        let (parsed, end) = strtod(s);
        float = parsed;
        ptr = end;
    }
    let mut trailing = false;
    if ptr != s.len() {
        let rest = &s[ptr..];
        if !rest.iter().all(|&c| is_space(c)) {
            if !allow_errors {
                return None;
            }
            trailing = true;
        }
    }
    if double {
        return Some(Numeric {
            number: Number::Float(float),
            overflow,
            trailing,
        });
    }
    if digits == 19 {
        let rest = &s[ptr - 19..];
        let rest = &rest[..rest.iter().position(|&c| c == 0).unwrap_or(rest.len())];
        let ordering = rest.cmp(b"9223372036854775808".as_slice());
        if !(ordering.is_lt() || (ordering.is_eq() && negative)) {
            return Some(Numeric {
                number: Number::Float(strtod(s).0),
                overflow: if negative { -1 } else { 1 },
                trailing,
            });
        }
    }
    let value = if negative {
        value.wrapping_neg()
    } else {
        value
    };
    Some(Numeric {
        number: Number::Int(value as i64),
        overflow,
        trailing,
    })
}

/// `is_numeric()`: whole-string numbers, leading and trailing whitespace allowed.
pub fn is_numeric(s: &[u8]) -> Option<Number> {
    numeric(s, false).map(|n| n.number)
}

/// `zend_strtod()`: parses the longest decimal float prefix, returns the value and its end.
pub fn strtod(s: &[u8]) -> (f64, usize) {
    let at = |i: usize| s.get(i).copied().unwrap_or(0);
    let mut i = usize::from(matches!(at(0), b'-' | b'+'));
    let digits_start = i;
    while at(i).is_ascii_digit() {
        i += 1;
    }
    let mut mantissa_digits = i - digits_start;
    if at(i) == b'.' {
        let fraction_start = i + 1;
        let mut j = fraction_start;
        while at(j).is_ascii_digit() {
            j += 1;
        }
        mantissa_digits += j - fraction_start;
        if mantissa_digits > 0 {
            i = j;
        }
    }
    if mantissa_digits == 0 {
        return (0.0, 0);
    }
    if matches!(at(i), b'e' | b'E') {
        let mut j = i + 1;
        if matches!(at(j), b'-' | b'+') {
            j += 1;
        }
        if at(j).is_ascii_digit() {
            while at(j).is_ascii_digit() {
                j += 1;
            }
            i = j;
        }
    }
    let text = std::str::from_utf8(&s[..i]).unwrap_or("0");
    (text.parse().unwrap_or(0.0), i)
}

/// `ZEND_DOUBLE_FITS_LONG()`.
fn fits_int(d: f64) -> bool {
    (-9_223_372_036_854_775_808.0..9_223_372_036_854_775_808.0).contains(&d)
}

/// `zend_dval_to_lval()`: truncation, modular for out-of-range values, 0 for NaN and infinity.
pub fn float_to_int(d: f64) -> i64 {
    if !d.is_finite() {
        return 0;
    }
    if !fits_int(d) {
        let two_pow_64 = 18_446_744_073_709_551_616.0;
        let mut modulo = d % two_pow_64;
        if modulo < 0.0 {
            modulo += two_pow_64;
        }
        return modulo as u64 as i64;
    }
    d as i64
}

/// `zend_dval_to_lval_cap()`: saturating instead of modular.
pub fn float_to_int_capped(d: f64) -> i64 {
    if !d.is_finite() {
        0
    } else if !fits_int(d) {
        if d > 0.0 { i64::MAX } else { i64::MIN }
    } else {
        d as i64
    }
}

/// `zend_dval_to_lval_safe()`: deprecation when the float has a fractional part or is out of range.
pub fn float_to_int_checked(d: f64, w: &mut Warnings) -> i64 {
    let i = float_to_int(d);
    if i as f64 != d {
        w.deprecated(format!(
            "Implicit conversion from float {} to int loses precision",
            float_repr(d)
        ));
    }
    i
}

/// `zend_gcvt()`: `precision` significant digits, or the shortest round-trip digits when `None`.
fn gcvt(value: f64, precision: Option<usize>) -> String {
    if value.is_nan() {
        return "NAN".into();
    }
    if value.is_infinite() {
        return if value < 0.0 { "-INF" } else { "INF" }.into();
    }
    let formatted = match precision {
        Some(p) => format!("{:.*e}", p - 1, value.abs()),
        None => format!("{:e}", value.abs()),
    };
    let (mantissa, exponent) = formatted.split_once('e').unwrap_or((&formatted, "0"));
    let mut digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    while digits.len() > 1 && digits.ends_with('0') {
        digits.pop();
    }
    let mut decpt: i64 = exponent.parse::<i64>().unwrap_or(0) + 1;
    if value == 0.0 {
        digits = "0".into();
        decpt = 1;
    }
    let ndigit = precision.unwrap_or(17) as i64;
    let mut out = String::new();
    if value.is_sign_negative() {
        out.push('-');
    }
    if (decpt >= 0 && decpt > ndigit) || decpt < -3 {
        let (first, rest) = digits.split_at(1);
        out.push_str(first);
        out.push('.');
        out.push_str(if rest.is_empty() { "0" } else { rest });
        let e = decpt - 1;
        out.push_str(&format!("E{}{}", if e < 0 { '-' } else { '+' }, e.abs()));
    } else if decpt < 0 {
        out.push_str("0.");
        out.extend(std::iter::repeat_n('0', decpt.unsigned_abs() as usize));
        out.push_str(&digits);
    } else {
        let decpt = decpt as usize;
        if digits.len() <= decpt {
            out.push_str(&digits);
            out.extend(std::iter::repeat_n('0', decpt - digits.len()));
        } else {
            let (integer, fraction) = digits.split_at(decpt);
            out.push_str(if integer.is_empty() { "0" } else { integer });
            out.push('.');
            out.push_str(fraction);
        }
    }
    out
}

/// `(string) $float` with the default `precision=14`.
pub fn float_to_string(d: f64) -> String {
    gcvt(d, Some(14))
}

/// `%.*H` with precision -1, as in engine messages: the shortest round-trip representation.
pub fn float_repr(d: f64) -> String {
    gcvt(d, None)
}

pub fn int_to_string(i: i64) -> Vec<u8> {
    i.to_string().into_bytes()
}

/// `zend_zval_type_name()`.
pub fn type_name(value: &Value) -> String {
    match value {
        Value::Null => "null".into(),
        Value::Bool(_) => "bool".into(),
        Value::Int(_) => "int".into(),
        Value::Float(_) => "float".into(),
        Value::String(_) => "string".into(),
        Value::Array(_) => "array".into(),
        Value::Object(o) => o.class_name().into(),
    }
}

/// `zend_zval_value_name()`, which names booleans by their value.
pub fn value_name(value: &Value) -> String {
    match value {
        Value::Bool(b) => if *b { "true" } else { "false" }.into(),
        _ => type_name(value),
    }
}

/// `zval_get_string()`.
pub fn to_string(value: &Value, w: &mut Warnings) -> Result<Vec<u8>, Error> {
    Ok(match value {
        Value::Null | Value::Bool(false) => Vec::new(),
        Value::Bool(true) => b"1".to_vec(),
        Value::Int(i) => int_to_string(*i),
        Value::Float(f) => float_to_string(*f).into_bytes(),
        Value::String(s) => s.clone(),
        Value::Array(_) => {
            w.warning("Array to string conversion");
            b"Array".to_vec()
        }
        Value::Object(o) => o.to_php_string().ok_or_else(|| {
            Error::new(
                Error::ERROR,
                format!(
                    "Object of class {} could not be converted to string",
                    o.class_name()
                ),
            )
        })?,
    })
}

/// A `string` parameter of an internal function in coercive typing mode.
pub fn string_parameter(
    value: &Value,
    function: &str,
    position: usize,
    name: &str,
    w: &mut Warnings,
) -> Result<Vec<u8>, Error> {
    match value {
        Value::Null => {
            w.deprecated(format!(
                "{function}(): Passing null to parameter #{position} (${name}) of type string is deprecated"
            ));
            Ok(Vec::new())
        }
        Value::Array(_) => Err(argument_type_error(
            function, position, name, "string", value,
        )),
        Value::Object(o) => o
            .to_php_string()
            .ok_or_else(|| argument_type_error(function, position, name, "string", value)),
        _ => to_string(value, w),
    }
}

pub fn argument_type_error(
    function: &str,
    position: usize,
    name: &str,
    expected: &str,
    given: &Value,
) -> Error {
    Error::type_error(format!(
        "{function}(): Argument #{position} (${name}) must be of type {expected}, {} given",
        value_name(given)
    ))
}

/// Offset conversion of `$array[$key]`, reading and writing.
pub fn array_key(key: &Value, w: &mut Warnings) -> Result<Key, Error> {
    Ok(match key {
        Value::Null => Key::String(Vec::new()),
        Value::Bool(b) => Key::Int(i64::from(*b)),
        Value::Int(i) => Key::Int(*i),
        Value::Float(f) => Key::Int(float_to_int_checked(*f, w)),
        Value::String(s) => Key::from_bytes(s),
        Value::Array(_) | Value::Object(_) => {
            return Err(Error::type_error(format!(
                "Cannot access offset of type {} on array",
                type_name(key)
            )));
        }
    })
}

/// `addcslashes($value, "\0\t\"\\")`.
pub fn add_c_slashes(value: &[u8], out: &mut Vec<u8>) {
    for &c in value {
        match c {
            0 => out.extend_from_slice(b"\\000"),
            b'\t' => out.extend_from_slice(b"\\t"),
            b'"' | b'\\' => out.extend_from_slice(&[b'\\', c]),
            _ => out.push(c),
        }
    }
}

/// `stripcslashes()`.
pub fn strip_c_slashes(value: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(value.len());
    let mut i = 0;
    while i < value.len() {
        let c = value[i];
        if c != b'\\' || i + 1 >= value.len() {
            out.push(c);
            i += 1;
            continue;
        }
        i += 1;
        let escaped = value[i];
        let simple = match escaped {
            b'n' => Some(b'\n'),
            b'r' => Some(b'\r'),
            b'a' => Some(0x07),
            b't' => Some(b'\t'),
            b'v' => Some(0x0b),
            b'b' => Some(0x08),
            b'f' => Some(0x0c),
            b'\\' => Some(b'\\'),
            _ => None,
        };
        if let Some(byte) = simple {
            out.push(byte);
            i += 1;
            continue;
        }
        if escaped == b'x' && value.get(i + 1).is_some_and(u8::is_ascii_hexdigit) {
            let mut end = i + 2;
            if value.get(end).is_some_and(u8::is_ascii_hexdigit) {
                end += 1;
            }
            let hex = std::str::from_utf8(&value[i + 1..end]).unwrap_or("0");
            out.push(u8::from_str_radix(hex, 16).unwrap_or(0));
            i = end;
            continue;
        }
        let octal = value[i..]
            .iter()
            .take(3)
            .take_while(|c| (b'0'..=b'7').contains(c))
            .count();
        if octal > 0 {
            let digits = std::str::from_utf8(&value[i..i + octal]).unwrap_or("0");
            out.push(u32::from_str_radix(digits, 8).unwrap_or(0) as u8);
            i += octal;
        } else {
            out.push(escaped);
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floats_print_like_php() {
        let cases = [
            (0.1 + 0.2, "0.3", "0.30000000000000004"),
            (1e15, "1.0E+15", "1000000000000000"),
            (1e18, "1.0E+18", "1.0E+18"),
            (123456789012345.0, "1.2345678901234E+14", "123456789012345"),
            (-0.0, "-0", "-0"),
            (0.0001, "0.0001", "0.0001"),
            (0.00001, "1.0E-5", "1.0E-5"),
            (2f64.powi(-21), "4.7683715820312E-7", "4.76837158203125E-7"),
            (1.5, "1.5", "1.5"),
            (100.0, "100", "100"),
        ];
        for (value, string, repr) in cases {
            assert_eq!(float_to_string(value), string, "{value}");
            assert_eq!(float_repr(value), repr, "{value}");
        }
    }

    #[test]
    fn numeric_strings_follow_the_engine() {
        let int = |s: &str| match numeric(s.as_bytes(), true).map(|n| n.number) {
            Some(Number::Int(i)) => Some(i),
            _ => None,
        };
        assert_eq!(int(" 12 "), Some(12));
        assert_eq!(int("-9223372036854775808"), Some(i64::MIN));
        assert_eq!(int("9223372036854775808"), None);
        assert!(numeric(b"12abc", false).is_none());
        assert!(numeric(b"12abc", true).unwrap().trailing);
        assert_eq!(
            numeric(b"5.e3", false).unwrap().number,
            Number::Float(5000.0)
        );
        assert!(numeric(b".", true).is_none());
    }
}
