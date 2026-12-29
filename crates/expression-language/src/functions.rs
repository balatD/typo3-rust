//! PHP functions behind operators (`range()`, `in_array()`, `str_contains()`, ...) and the
//! built-in expression functions `constant()`, `min()`, `max()` and `enum()`.

use crate::compare::{compare, identical};
use crate::error::Warnings;
use crate::php::{self, Number};
use crate::{Array, Error, Value};

/// `in_array($needle, $haystack, true)`.
pub(crate) fn in_array(needle: &Value, haystack: &Value) -> Result<bool, Error> {
    match haystack {
        Value::Array(array) => Ok(array.values().any(|value| identical(needle, value))),
        _ => Err(php::argument_type_error(
            "in_array", 2, "haystack", "array", haystack,
        )),
    }
}

#[derive(Clone, Copy)]
pub(crate) enum StringTest {
    Contains,
    StartsWith,
    EndsWith,
}

/// `str_contains()`, `str_starts_with()` and `str_ends_with()`.
pub(crate) fn string_test(
    test: StringTest,
    haystack: &Value,
    needle: &Value,
    w: &mut Warnings,
) -> Result<bool, Error> {
    let function = match test {
        StringTest::Contains => "str_contains",
        StringTest::StartsWith => "str_starts_with",
        StringTest::EndsWith => "str_ends_with",
    };
    let haystack = php::string_parameter(haystack, function, 1, "haystack", w)?;
    let needle = php::string_parameter(needle, function, 2, "needle", w)?;
    Ok(match test {
        StringTest::Contains => {
            needle.is_empty()
                || haystack
                    .windows(needle.len())
                    .any(|window| window == needle)
        }
        StringTest::StartsWith => haystack.starts_with(&needle),
        StringTest::EndsWith => haystack.ends_with(&needle),
    })
}

/// A `range()` bound after `php_range_process_input()`.
enum Bound {
    Int(i64),
    Float(f64),
    /// A non-numeric string; ranges over its first byte.
    Char(u8),
    /// A single digit, which ranges as a character only if the other bound does too.
    Digit(u8, i64),
}

fn range_parameter(
    value: &Value,
    position: usize,
    name: &str,
    w: &mut Warnings,
) -> Result<Value, Error> {
    Ok(match value {
        Value::Null => {
            w.deprecated(format!(
                "range(): Passing null to parameter #{position} (${name}) of type string|int|float is deprecated"
            ));
            Value::Int(0)
        }
        Value::Bool(b) => Value::Int(i64::from(*b)),
        Value::Array(_) => {
            return Err(php::argument_type_error(
                "range",
                position,
                name,
                "string|int|float",
                value,
            ));
        }
        Value::Object(o) => match o.to_php_string() {
            Some(s) => Value::String(s),
            None => {
                return Err(php::argument_type_error(
                    "range",
                    position,
                    name,
                    "string|int|float",
                    value,
                ));
            }
        },
        _ => value.clone(),
    })
}

fn finite(d: f64, position: usize, name: &str) -> Result<f64, Error> {
    if d.is_infinite() || d.is_nan() {
        return Err(Error::new(
            Error::VALUE_ERROR,
            format!(
                "range(): Argument #{position} (${name}) must be a finite number, {} provided",
                if d.is_nan() { "NAN" } else { "INF" }
            ),
        ));
    }
    Ok(d)
}

fn range_bound(
    value: &Value,
    position: usize,
    name: &str,
    w: &mut Warnings,
) -> Result<Bound, Error> {
    Ok(match value {
        Value::Int(i) => Bound::Int(*i),
        Value::Float(f) => Bound::Float(finite(*f, position, name)?),
        Value::String(s) if s.is_empty() => {
            w.warning(format!(
                "range(): Argument #{position} (${name}) must not be empty, casted to 0"
            ));
            Bound::Int(0)
        }
        Value::String(s) => match php::is_numeric(s) {
            Some(Number::Float(f)) => Bound::Float(finite(f, position, name)?),
            Some(Number::Int(i)) if s.len() == 1 => Bound::Digit(s[0], i),
            Some(Number::Int(i)) => Bound::Int(i),
            None => {
                if s.len() != 1 {
                    w.warning(format!(
                        "range(): Argument #{position} (${name}) must be a single byte, subsequent bytes are ignored"
                    ));
                }
                Bound::Char(s[0])
            }
        },
        _ => unreachable!("range parameters are numbers or strings"),
    })
}

fn range_too_large(start: String, end: String, step: String) -> Error {
    Error::new(
        Error::VALUE_ERROR,
        format!(
            "The supplied range exceeds the maximum array size: start={start} end={end} step={step}"
        ),
    )
}

const HT_MAX_SIZE: u64 = 0x4000_0000;

/// `range($start, $end)` of PHP 8.3, the `..` operator.
pub(crate) fn range(start: &Value, end: &Value, w: &mut Warnings) -> Result<Value, Error> {
    let start = range_parameter(start, 1, "start", w)?;
    let end = range_parameter(end, 2, "end", w)?;
    let start = range_bound(&start, 1, "start", w)?;
    let end = range_bound(&end, 2, "end", w)?;

    let number = |bound: &Bound| match *bound {
        Bound::Int(i) | Bound::Digit(_, i) => Number::Int(i),
        Bound::Float(f) => Number::Float(f),
        Bound::Char(_) => Number::Int(0),
    };
    let textual = |bound: &Bound| matches!(bound, Bound::Char(_) | Bound::Digit(..));
    let (start, end) = match (&start, &end) {
        (Bound::Char(low) | Bound::Digit(low, _), Bound::Char(high) | Bound::Digit(high, _)) => {
            return Ok(Value::Array(char_range(*low, *high)));
        }
        (s, e) if textual(s) || textual(e) => {
            if !textual(s) && !matches!(e, Bound::Digit(..)) {
                w.warning("range(): Argument #1 ($start) must be a single byte string if argument #2 ($end) is a single byte string, argument #2 ($end) converted to 0");
            } else if !textual(e) && !matches!(s, Bound::Digit(..)) {
                w.warning("range(): Argument #2 ($end) must be a single byte string if argument #1 ($start) is a single byte string, argument #1 ($start) converted to 0");
            }
            (number(s), number(e))
        }
        (s, e) => (number(s), number(e)),
    };

    let mut result = Array::new();
    match (start, end) {
        (Number::Int(start), Number::Int(end)) => {
            let (high, low) = if start > end {
                (start, end)
            } else {
                (end, start)
            };
            let span = (high as u64).wrapping_sub(low as u64);
            if span >= HT_MAX_SIZE - 1 {
                return Err(range_too_large(
                    low.to_string(),
                    high.to_string(),
                    "1".into(),
                ));
            }
            for i in 0..=span as i64 {
                result.push(if start > end { start - i } else { start + i });
            }
        }
        (start, end) => {
            let to_f = |n: Number| match n {
                Number::Int(i) => i as f64,
                Number::Float(f) => f,
            };
            let (start, end) = (to_f(start), to_f(end));
            if start == end {
                result.push(start);
                return Ok(Value::Array(result));
            }
            let (high, low) = if start > end {
                (start, end)
            } else {
                (end, start)
            };
            if high - low < 1.0 {
                return Err(Error::new(
                    Error::VALUE_ERROR,
                    "range(): Argument #3 ($step) must be less than the range spanned by argument #1 ($start) and argument #2 ($end)",
                ));
            }
            let size = high - low + 1.0;
            if size >= HT_MAX_SIZE as f64 {
                return Err(range_too_large(
                    format!("{low:.1}"),
                    format!("{high:.1}"),
                    "1.0".into(),
                ));
            }
            let size = round_half_up(size) as u32;
            let mut i = 0u32;
            let mut element = start;
            while i < size
                && (if start > end {
                    element >= end
                } else {
                    element <= end
                })
            {
                result.push(element);
                i += 1;
                element = if start > end {
                    start - f64::from(i)
                } else {
                    start + f64::from(i)
                };
            }
        }
    }
    Ok(Value::Array(result))
}

fn char_range(low: u8, high: u8) -> Array {
    if low > high {
        (high..=low).rev().map(|c| Value::String(vec![c])).collect()
    } else {
        (low..=high).map(|c| Value::String(vec![c])).collect()
    }
}

/// `_php_math_round($value, 0, PHP_ROUND_HALF_UP)`.
fn round_half_up(value: f64) -> f64 {
    if !value.is_finite() || value == 0.0 {
        return value;
    }
    let precision_places = 14 - value.abs().log10().floor() as i32;
    let helper = |v: f64| {
        if v >= 0.0 {
            (v + 0.5).floor()
        } else {
            (v - 0.5).ceil()
        }
    };
    let pow10 = |power: i32| 10f64.powi(power);
    let rounded = if precision_places > 0 && precision_places - 15 < 0 {
        let pre = helper(value * pow10(precision_places));
        pre / pow10(precision_places)
    } else {
        if value.abs() >= 1e15 {
            return value;
        }
        value
    };
    helper(rounded)
}

/// `constant($name)` for the predefined constants that make sense outside a PHP runtime.
pub(crate) fn constant(args: &[Value], w: &mut Warnings) -> Result<Value, Error> {
    if args.len() != 1 {
        return Err(Error::new(
            Error::ARGUMENT_COUNT_ERROR,
            format!(
                "constant() expects exactly 1 argument, {} given",
                args.len()
            ),
        ));
    }
    let name = php::string_parameter(&args[0], "constant", 1, "name", w)?;
    lookup_constant(&name).ok_or_else(|| {
        if is_constant_of_php(&name) {
            return Error::new(
                "TYPO3\\CMS\\Rust\\NotPortedException",
                format!("the PHP constant \"{}\"", String::from_utf8_lossy(&name)),
            );
        }
        Error::new(
            Error::ERROR,
            format!("Undefined constant \"{}\"", String::from_utf8_lossy(&name)),
        )
    })
}

/// Whether PHP or a class has this constant, or may have it: then it is not undefined.
fn is_constant_of_php(name: &[u8]) -> bool {
    let has = |part: &[u8]| name.windows(part.len()).any(|window| window == part);
    let starts = [
        &b"PHP_"[..],
        b"E_",
        b"M_",
        b"DIRECTORY_SEPARATOR",
        b"PATH_SEPARATOR",
    ];
    has(b"::") || starts.iter().any(|start| name.starts_with(start))
}

fn lookup_constant(name: &[u8]) -> Option<Value> {
    if name.eq_ignore_ascii_case(b"true") {
        return Some(Value::Bool(true));
    }
    if name.eq_ignore_ascii_case(b"false") {
        return Some(Value::Bool(false));
    }
    if name.eq_ignore_ascii_case(b"null") {
        return Some(Value::Null);
    }
    Some(match name {
        b"PHP_INT_MAX" => Value::Int(i64::MAX),
        b"PHP_INT_MIN" => Value::Int(i64::MIN),
        b"PHP_INT_SIZE" => Value::Int(8),
        b"PHP_FLOAT_EPSILON" => Value::Float(f64::EPSILON),
        b"PHP_FLOAT_MAX" => Value::Float(f64::MAX),
        b"PHP_FLOAT_MIN" => Value::Float(f64::MIN_POSITIVE),
        b"PHP_FLOAT_DIG" => Value::Int(15),
        b"PHP_EOL" => Value::from("\n"),
        b"DIRECTORY_SEPARATOR" => Value::from("/"),
        b"PATH_SEPARATOR" => Value::from(":"),
        b"M_PI" => Value::Float(std::f64::consts::PI),
        b"M_E" => Value::Float(std::f64::consts::E),
        b"NAN" => Value::Float(f64::NAN),
        b"INF" => Value::Float(f64::INFINITY),
        b"E_ERROR" => Value::Int(1),
        b"E_WARNING" => Value::Int(2),
        b"E_NOTICE" => Value::Int(8),
        b"E_STRICT" => Value::Int(2048),
        b"E_DEPRECATED" => Value::Int(8192),
        b"E_USER_DEPRECATED" => Value::Int(16384),
        b"E_ALL" => Value::Int(32767),
        _ => return None,
    })
}

/// `enum($name)`: PHP enums do not exist here, so every defined constant is rejected.
pub(crate) fn enumeration(args: &[Value], w: &mut Warnings) -> Result<Value, Error> {
    let Some(name) = args.first() else {
        return Err(Error::new(
            Error::ARGUMENT_COUNT_ERROR,
            "Too few arguments to function Symfony\\Component\\ExpressionLanguage\\ExpressionLanguage::Symfony\\Component\\ExpressionLanguage\\{closure}(), 1 passed and exactly 2 expected",
        ));
    };
    constant(std::slice::from_ref(name), w)?;
    Err(Error::type_error(format!(
        "The string \"{}\" is not the name of a valid enum case.",
        String::from_utf8_lossy(&php::to_string(name, w)?)
    )))
}

/// `min()` and `max()`, including the integer and float fast paths that order NaN differently.
pub(crate) fn min_max(max: bool, args: &[Value], w: &mut Warnings) -> Result<Value, Error> {
    let function = if max { "max" } else { "min" };
    match args {
        [] => Err(Error::new(
            Error::ARGUMENT_COUNT_ERROR,
            format!("{function}() expects at least 1 argument, 0 given"),
        )),
        [Value::Array(array)] => {
            let mut values = array.values();
            let Some(mut best) = values.next() else {
                return Err(Error::new(
                    Error::VALUE_ERROR,
                    format!("{function}(): Argument #1 ($value) must contain at least one element"),
                ));
            };
            for candidate in values {
                let result = compare(best, candidate, w);
                if (max && result < 0) || (!max && result > 0) {
                    best = candidate;
                }
            }
            Ok(best.clone())
        }
        [other] => Err(php::argument_type_error(
            function, 1, "value", "array", other,
        )),
        _ => {
            enum Mode {
                Int(i64),
                Float(f64),
                Generic,
            }
            let replaces = |current: f64, candidate: f64| {
                if max {
                    current < candidate
                } else {
                    current > candidate
                }
            };
            let exact = |i: i64| php::float_to_int(i as f64) == i;
            let mut mode = match args[0] {
                Value::Int(i) => Mode::Int(i),
                Value::Float(f) => Mode::Float(f),
                _ => Mode::Generic,
            };
            let mut best = 0;
            let mut i = 1;
            while i < args.len() {
                match (&mode, &args[i]) {
                    (Mode::Int(current), Value::Int(candidate)) => {
                        if (max && current < candidate) || (!max && current > candidate) {
                            mode = Mode::Int(*candidate);
                            best = i;
                        }
                    }
                    (Mode::Int(current), Value::Float(_)) if exact(*current) => {
                        mode = Mode::Float(*current as f64);
                        continue;
                    }
                    (Mode::Float(current), Value::Float(candidate)) => {
                        if replaces(*current, *candidate) {
                            mode = Mode::Float(*candidate);
                            best = i;
                        }
                    }
                    (Mode::Float(current), Value::Int(candidate)) if exact(*candidate) => {
                        if replaces(*current, *candidate as f64) {
                            mode = Mode::Float(*candidate as f64);
                            best = i;
                        }
                    }
                    (Mode::Generic, candidate) => {
                        let result = compare(candidate, &args[best], w);
                        if (max && result > 0) || (!max && result < 0) {
                            best = i;
                        }
                    }
                    _ => {
                        mode = Mode::Generic;
                        continue;
                    }
                }
                i += 1;
            }
            Ok(args[best].clone())
        }
    }
}
