//! Number and value formatting of PHP 8.3: `sprintf()`, `round()`, `number_format()`,
//! `var_export()` and `json_encode()`.

use crate::error::Warnings;
use crate::operators::{to_float, to_int};
use crate::php;
use crate::{Error, Key, Value};

/// `zend_gcvt()`: `precision` significant digits (shortest round-trip digits for `None`).
pub fn gcvt(value: f64, precision: Option<usize>, exp_char: char) -> String {
    if value.is_nan() {
        return "NAN".into();
    }
    if value.is_infinite() {
        return if value < 0.0 { "-INF" } else { "INF" }.into();
    }
    let formatted = match precision {
        Some(p) => format!("{:.*e}", p.max(1) - 1, value.abs()),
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
        out.push(exp_char);
        out.push(if e < 0 { '-' } else { '+' });
        out.push_str(&e.abs().to_string());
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

fn intpow10(power: i32) -> f64 {
    if !(0..=22).contains(&power) {
        return 10f64.powi(power);
    }
    [
        1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15, 1e16,
        1e17, 1e18, 1e19, 1e20, 1e21, 1e22,
    ][power as usize]
}

/// Rounding modes of `round()`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RoundingMode {
    HalfUp,
    HalfDown,
    HalfEven,
    HalfOdd,
}

fn round_helper(value: f64, mode: RoundingMode) -> f64 {
    if value >= 0.0 {
        let tmp = (value + 0.5).floor();
        let adjust = match mode {
            RoundingMode::HalfUp => false,
            RoundingMode::HalfDown => value == -0.5 + tmp,
            RoundingMode::HalfEven => value == 0.5 + 2.0 * (tmp / 2.0).floor(),
            RoundingMode::HalfOdd => value == 0.5 + 2.0 * (tmp / 2.0).floor() - 1.0,
        };
        if adjust { tmp - 1.0 } else { tmp }
    } else {
        let tmp = (value - 0.5).ceil();
        let adjust = match mode {
            RoundingMode::HalfUp => false,
            RoundingMode::HalfDown => value == 0.5 + tmp,
            RoundingMode::HalfEven => value == -0.5 + 2.0 * (tmp / 2.0).ceil(),
            RoundingMode::HalfOdd => value == -0.5 + 2.0 * (tmp / 2.0).ceil() + 1.0,
        };
        if adjust { tmp + 1.0 } else { tmp }
    }
}

fn round_basic(value: f64, places: i32) -> f64 {
    let f1 = intpow10(places.abs());
    if places >= 0 { value * f1 } else { value / f1 }
}

/// `_php_math_round()` of PHP 8.3, including its pre-rounding to 15 significant digits.
pub fn round(value: f64, places: i64, mode: RoundingMode) -> f64 {
    if !value.is_finite() || value == 0.0 {
        return value;
    }
    let places = places.clamp(i64::from(i32::MIN + 1), i64::from(i32::MAX)) as i32;
    let precision_places = 14 - value.abs().log10().floor() as i32;
    let f1 = intpow10(places.abs());
    let mut tmp;
    if precision_places > places && precision_places - 15 < places {
        let use_precision = precision_places.max(-(4 * 15));
        tmp = round_helper(round_basic(value, use_precision), mode);
        let use_precision = (places - use_precision).max(-(4 * 15));
        tmp /= intpow10(use_precision.abs());
    } else {
        tmp = if places >= 0 { value * f1 } else { value / f1 };
        if tmp.abs() >= 1e15 {
            return value;
        }
    }
    tmp = round_helper(tmp, mode);
    if places.abs() < 23 {
        if places > 0 { tmp / f1 } else { tmp * f1 }
    } else {
        let text = format!("{tmp:15.6}e{}", -places);
        let parsed = php::strtod(text.trim_start().as_bytes()).0;
        if parsed.is_finite() { parsed } else { value }
    }
}

fn fixed(value: f64, decimals: usize) -> String {
    let decimals = decimals.min(318);
    format!("{value:.decimals$}")
}

/// `number_format($num, $decimals, $decimal_separator, $thousands_separator)`.
pub fn number_format(value: f64, decimals: i64, point: &[u8], separator: &[u8]) -> Vec<u8> {
    let mut negative = value < 0.0;
    let d = round(value.abs(), decimals, RoundingMode::HalfUp);
    let decimals = decimals.max(0) as usize;
    let formatted = fixed(d, decimals);
    if !formatted.as_bytes()[0].is_ascii_digit() {
        return formatted.into_bytes();
    }
    if negative && d == 0.0 {
        negative = false;
    }
    let (integer, fraction) = match formatted.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (formatted.as_str(), None),
    };
    let mut out = Vec::new();
    if negative {
        out.push(b'-');
    }
    let digits = integer.as_bytes();
    for (i, &c) in digits.iter().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.extend_from_slice(separator);
        }
        out.push(c);
    }
    if decimals > 0 {
        out.extend_from_slice(point);
        let fraction = fraction.unwrap_or("");
        out.extend_from_slice(fraction.as_bytes());
        out.extend(std::iter::repeat_n(
            b'0',
            decimals.saturating_sub(fraction.len()),
        ));
    }
    out
}

/// `var_export()` of a float.
pub fn export_float(d: f64) -> String {
    let mut text = gcvt(d, None, 'E');
    if d.is_finite() && !text.contains(['.', 'e', 'E']) {
        text.push_str(".0");
    }
    text
}

/// `var_export($value, true)` for scalars and null.
pub fn var_export_scalar(value: &Value) -> Vec<u8> {
    match value {
        Value::Null => b"NULL".to_vec(),
        Value::Bool(b) => if *b { "true" } else { "false" }.into(),
        Value::Int(i) => i.to_string().into_bytes(),
        Value::Float(f) => export_float(*f).into_bytes(),
        Value::String(s) => {
            let mut out = vec![b'\''];
            for &c in s {
                match c {
                    b'\'' | b'\\' => out.extend_from_slice(&[b'\\', c]),
                    0 => out.extend_from_slice(b"' . \"\\0\" . '"),
                    _ => out.push(c),
                }
            }
            out.push(b'\'');
            out
        }
        Value::Array(_) => b"array (\n)".to_vec(),
        Value::Object(o) => format!("\\{}::__set_state(array(\n))", o.class_name()).into_bytes(),
    }
}

/// Where the arguments of a format call come from, for the error messages.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FormatArguments {
    /// `sprintf($format, ...$values)`: missing arguments raise an `ArgumentCountError`.
    Variadic,
    /// `vsprintf($format, $values)`: missing arguments raise a `ValueError`.
    Array,
}

/// Width, padding character, alignment and sign flag of one conversion.
#[derive(Clone, Copy)]
struct Pad {
    width: usize,
    padding: u8,
    left: bool,
    always_sign: bool,
}

fn append_string(out: &mut Vec<u8>, add: &[u8], pad: Pad, precision: Option<usize>, neg: bool) {
    let Pad {
        width: min_width,
        padding,
        left,
        always_sign,
    } = pad;
    let copy_len = precision.map_or(add.len(), |p| p.min(add.len()));
    let npad = min_width.saturating_sub(copy_len);
    let mut add = &add[..copy_len];
    if !left {
        if (neg || always_sign) && padding == b'0' {
            out.push(if neg { b'-' } else { b'+' });
            add = &add[1..];
        }
        out.extend(std::iter::repeat_n(padding, npad));
    }
    out.extend_from_slice(add);
    if left {
        out.extend(std::iter::repeat_n(padding, npad));
    }
}

fn exponent_format(value: f64, precision: usize, upper: bool) -> String {
    let formatted = format!("{:.*e}", precision, value);
    let (mantissa, exponent) = formatted.split_once('e').unwrap_or((&formatted, "0"));
    let e: i64 = exponent.parse().unwrap_or(0);
    format!(
        "{mantissa}{}{}{}",
        if upper { 'E' } else { 'e' },
        if e < 0 { '-' } else { '+' },
        e.abs()
    )
}

/// `sprintf()`/`vsprintf()` (`php_formatted_print()`).
pub fn sprintf(
    format: &[u8],
    args: &[Value],
    kind: FormatArguments,
    w: &mut Warnings,
) -> Result<Vec<u8>, Error> {
    let mut out = Vec::with_capacity(format.len());
    let mut i = 0;
    let mut current_arg = 0usize;
    let mut max_missing: Option<usize> = None;
    let at = |i: usize| format.get(i).copied().unwrap_or(0);
    while i < format.len() {
        let c = format[i];
        if c != b'%' {
            out.push(c);
            i += 1;
            continue;
        }
        if at(i + 1) == b'%' {
            out.push(b'%');
            i += 2;
            continue;
        }
        i += 1;
        let mut argnum = None;
        let digits = format[i..]
            .iter()
            .take_while(|c| c.is_ascii_digit())
            .count();
        if digits > 0 && at(i + digits) == b'$' {
            let n: i64 = std::str::from_utf8(&format[i..i + digits])
                .unwrap_or("0")
                .parse()
                .unwrap_or(i64::MAX);
            if n <= 0 || n >= i64::from(i32::MAX) {
                return Err(Error::new(
                    Error::VALUE_ERROR,
                    "Argument number specifier must be greater than zero and less than 2147483647",
                ));
            }
            argnum = Some((n - 1) as usize);
            i += digits + 1;
        }
        let mut padding = b' ';
        let mut left = false;
        let mut always_sign = false;
        loop {
            match at(i) {
                b' ' | b'0' => padding = at(i),
                b'-' => left = true,
                b'+' => always_sign = true,
                b'\'' => {
                    if i + 1 < format.len() {
                        i += 1;
                        padding = format[i];
                    } else {
                        return Err(Error::new(Error::VALUE_ERROR, "Missing padding character"));
                    }
                }
                _ => break,
            }
            i += 1;
        }
        let mut width = 0usize;
        let take_arg =
            |current_arg: &mut usize, max_missing: &mut Option<usize>| -> Option<Value> {
                let index = *current_arg;
                *current_arg += 1;
                match args.get(index) {
                    Some(v) => Some(v.clone()),
                    None => {
                        *max_missing = Some(max_missing.map_or(index, |m| m.max(index)));
                        None
                    }
                }
            };
        if at(i) == b'*' {
            i += 1;
            let Some(value) = take_arg(&mut current_arg, &mut max_missing) else {
                continue;
            };
            let Value::Int(n) = value else {
                return Err(Error::new(Error::VALUE_ERROR, "Width must be an integer"));
            };
            if n < 0 || n > i64::from(i32::MAX) {
                return Err(Error::new(
                    Error::VALUE_ERROR,
                    "Width must be greater than zero and less than 2147483647",
                ));
            }
            width = n as usize;
        } else {
            let digits = format[i..]
                .iter()
                .take_while(|c| c.is_ascii_digit())
                .count();
            if digits > 0 {
                let n: i64 = std::str::from_utf8(&format[i..i + digits])
                    .unwrap_or("0")
                    .parse()
                    .unwrap_or(i64::MAX);
                if n >= i64::from(i32::MAX) {
                    return Err(Error::new(
                        Error::VALUE_ERROR,
                        "Width must be greater than zero and less than 2147483647",
                    ));
                }
                width = n as usize;
                i += digits;
            }
        }
        let mut precision: Option<usize> = None;
        if at(i) == b'.' {
            i += 1;
            if at(i) == b'*' {
                i += 1;
                let Some(value) = take_arg(&mut current_arg, &mut max_missing) else {
                    continue;
                };
                let Value::Int(n) = value else {
                    return Err(Error::new(
                        Error::VALUE_ERROR,
                        "Precision must be an integer",
                    ));
                };
                if n < -1 || n > i64::from(i32::MAX) {
                    return Err(Error::new(
                        Error::VALUE_ERROR,
                        "Precision must be between -1 and 2147483647",
                    ));
                }
                precision = (n >= 0).then_some(n as usize);
            } else {
                let digits = format[i..]
                    .iter()
                    .take_while(|c| c.is_ascii_digit())
                    .count();
                let n: i64 = if digits == 0 {
                    0
                } else {
                    std::str::from_utf8(&format[i..i + digits])
                        .unwrap_or("0")
                        .parse()
                        .unwrap_or(i64::MAX)
                };
                if n >= i64::from(i32::MAX) {
                    return Err(Error::new(
                        Error::VALUE_ERROR,
                        "Precision must be greater than zero and less than 2147483647",
                    ));
                }
                precision = Some(n as usize);
                i += digits;
            }
        }
        if at(i) == b'l' {
            i += 1;
        }
        if i >= format.len() {
            return Err(Error::new(
                Error::VALUE_ERROR,
                "Missing format specifier at end of string",
            ));
        }
        let conversion = format[i];
        i += 1;
        if conversion == b'%' {
            out.push(b'%');
            continue;
        }
        if !b"sdueEfFgGhHcoxXb".contains(&conversion) {
            return Err(Error::new(
                Error::VALUE_ERROR,
                format!("Unknown format specifier \"{}\"", conversion as char),
            ));
        }
        let index = match argnum {
            Some(n) => n,
            None => {
                current_arg += 1;
                current_arg - 1
            }
        };
        let Some(arg) = args.get(index) else {
            max_missing = Some(max_missing.map_or(index, |m| m.max(index)));
            continue;
        };
        match conversion {
            b's' => {
                let s = php::to_string(arg, w)?;
                append_string(
                    &mut out,
                    &s,
                    Pad {
                        width,
                        padding,
                        left,
                        always_sign: false,
                    },
                    precision,
                    false,
                );
            }
            b'd' => {
                let n = to_int(arg, w);
                let mut text = n.unsigned_abs().to_string().into_bytes();
                if n < 0 {
                    text.insert(0, b'-');
                } else if always_sign {
                    text.insert(0, b'+');
                }
                let pad = if left && padding == b'0' {
                    b' '
                } else {
                    padding
                };
                append_string(
                    &mut out,
                    &text,
                    Pad {
                        width,
                        padding: pad,
                        left,
                        always_sign,
                    },
                    None,
                    n < 0,
                );
            }
            b'u' | b'o' | b'x' | b'X' | b'b' => {
                let n = to_int(arg, w) as u64;
                let text = match conversion {
                    b'u' => n.to_string(),
                    b'o' => format!("{n:o}"),
                    b'x' => format!("{n:x}"),
                    b'X' => format!("{n:X}"),
                    _ => format!("{n:b}"),
                };
                let pad = if left && padding == b'0' && conversion == b'u' {
                    b' '
                } else {
                    padding
                };
                append_string(
                    &mut out,
                    text.as_bytes(),
                    Pad {
                        width,
                        padding: pad,
                        left,
                        always_sign: false,
                    },
                    None,
                    false,
                );
            }
            b'c' => out.push(to_int(arg, w) as u8),
            _ => {
                let number = to_float(arg, w);
                let mut precision = precision.unwrap_or(6);
                if precision > 53 {
                    w.notice(format!(
                        "Requested precision of {precision} digits was truncated to PHP maximum of 53 digits"
                    ));
                    precision = 53;
                }
                if number.is_nan() {
                    append_string(
                        &mut out,
                        b"NaN",
                        Pad {
                            width,
                            padding,
                            left,
                            always_sign,
                        },
                        None,
                        false,
                    );
                    continue;
                }
                if number.is_infinite() {
                    let text: &[u8] = if number < 0.0 {
                        b"-Inf"
                    } else if always_sign {
                        b"+Inf"
                    } else {
                        b"Inf"
                    };
                    append_string(
                        &mut out,
                        text,
                        Pad {
                            width,
                            padding,
                            left,
                            always_sign,
                        },
                        None,
                        number < 0.0,
                    );
                    continue;
                }
                let negative;
                let mut text = match conversion {
                    b'e' | b'E' | b'f' | b'F' => {
                        negative = number < 0.0;
                        let body = if matches!(conversion, b'f' | b'F') {
                            fixed(number.abs(), precision)
                        } else {
                            exponent_format(number.abs(), precision, conversion == b'E')
                        };
                        let mut text = body.into_bytes();
                        if negative {
                            text.insert(0, b'-');
                        } else if always_sign {
                            text.insert(0, b'+');
                        }
                        text
                    }
                    _ => {
                        let precision = precision.max(1);
                        let exp = if matches!(conversion, b'G' | b'H') {
                            'E'
                        } else {
                            'e'
                        };
                        let text = gcvt(number, Some(precision), exp);
                        negative = text.starts_with('-');
                        let mut text = text.into_bytes();
                        if !negative && always_sign {
                            text.insert(0, b'+');
                        }
                        text
                    }
                };
                if text.is_empty() {
                    text.push(b'0');
                }
                append_string(
                    &mut out,
                    &text,
                    Pad {
                        width,
                        padding,
                        left,
                        always_sign,
                    },
                    None,
                    negative,
                );
            }
        }
    }
    if max_missing.is_some() {
        return Err(missing(kind, args.len(), max_missing));
    }
    Ok(out)
}

fn missing(kind: FormatArguments, given: usize, max_missing: Option<usize>) -> Error {
    let required = max_missing.map_or(given, |m| m + 1);
    match kind {
        FormatArguments::Variadic => Error::new(
            Error::ARGUMENT_COUNT_ERROR,
            format!(
                "{} arguments are required, {} given",
                required + 1,
                given + 1
            ),
        ),
        FormatArguments::Array => Error::new(
            Error::VALUE_ERROR,
            format!("The arguments array must contain {required} items, {given} given"),
        ),
    }
}

/// `JSON_HEX_TAG`.
pub const JSON_HEX_TAG: u32 = 1;
/// `JSON_HEX_AMP`.
pub const JSON_HEX_AMP: u32 = 2;
/// `JSON_HEX_APOS`.
pub const JSON_HEX_APOS: u32 = 4;
/// `JSON_HEX_QUOT`.
pub const JSON_HEX_QUOT: u32 = 8;
/// `JSON_FORCE_OBJECT`.
pub const JSON_FORCE_OBJECT: u32 = 16;
/// `JSON_UNESCAPED_SLASHES`.
pub const JSON_UNESCAPED_SLASHES: u32 = 64;
/// `JSON_PRETTY_PRINT`.
pub const JSON_PRETTY_PRINT: u32 = 128;
/// `JSON_UNESCAPED_UNICODE`.
pub const JSON_UNESCAPED_UNICODE: u32 = 256;

/// `json_encode($value, $flags)`; `None` where PHP returns `false`.
pub fn json_encode(value: &Value, flags: u32) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    encode_json(value, flags, 0, &mut out).then_some(out)
}

fn encode_json(value: &Value, flags: u32, depth: usize, out: &mut Vec<u8>) -> bool {
    if depth > 512 {
        return false;
    }
    match value {
        Value::Null => out.extend_from_slice(b"null"),
        Value::Bool(b) => out.extend_from_slice(if *b { b"true" } else { b"false" }),
        Value::Int(i) => out.extend_from_slice(i.to_string().as_bytes()),
        Value::Float(f) => {
            if !f.is_finite() {
                return false;
            }
            let text = gcvt(*f, None, 'e');
            out.extend_from_slice(text.as_bytes());
        }
        Value::String(s) => return encode_json_string(s, flags, out),
        Value::Array(array) => {
            let is_list = flags & JSON_FORCE_OBJECT == 0
                && array
                    .iter()
                    .enumerate()
                    .all(|(i, (key, _))| *key == Key::Int(i as i64));
            if array.is_empty() {
                out.extend_from_slice(if is_list { b"[]" } else { b"{}" });
                return true;
            }
            out.push(if is_list { b'[' } else { b'{' });
            for (i, (key, item)) in array.iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                json_line_break(flags, depth + 1, out);
                if !is_list {
                    let key = match key {
                        Key::Int(n) => n.to_string().into_bytes(),
                        Key::String(s) => s.clone(),
                    };
                    if !encode_json_string(&key, flags, out) {
                        return false;
                    }
                    json_colon(flags, out);
                }
                if !encode_json(item, flags, depth + 1, out) {
                    return false;
                }
            }
            json_line_break(flags, depth, out);
            out.push(if is_list { b']' } else { b'}' });
        }
        Value::Object(object) if object.instance_of("BackedEnum") => {
            let value = object.property("value").unwrap_or(Value::Null);
            return encode_json(&value, flags, depth, out);
        }
        Value::Object(object) => {
            let properties = object.public_properties();
            out.push(b'{');
            for (i, (key, item)) in properties.iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                json_line_break(flags, depth + 1, out);
                let key = match key {
                    Key::Int(n) => n.to_string().into_bytes(),
                    Key::String(s) => s.clone(),
                };
                if !encode_json_string(&key, flags, out) {
                    return false;
                }
                json_colon(flags, out);
                if !encode_json(item, flags, depth + 1, out) {
                    return false;
                }
            }
            if !properties.is_empty() {
                json_line_break(flags, depth, out);
            }
            out.push(b'}');
        }
    }
    true
}

/// The line break and indentation of `JSON_PRETTY_PRINT`.
fn json_line_break(flags: u32, depth: usize, out: &mut Vec<u8>) {
    if flags & JSON_PRETTY_PRINT != 0 {
        out.push(b'\n');
        out.resize(out.len() + depth * 4, b' ');
    }
}

fn json_colon(flags: u32, out: &mut Vec<u8>) {
    out.extend_from_slice(if flags & JSON_PRETTY_PRINT != 0 {
        b": "
    } else {
        b":"
    });
}

fn encode_json_string(s: &[u8], flags: u32, out: &mut Vec<u8>) -> bool {
    let Ok(text) = std::str::from_utf8(s) else {
        return false;
    };
    out.push(b'"');
    for c in text.chars() {
        match c {
            '"' if flags & JSON_HEX_QUOT != 0 => out.extend_from_slice(b"\\u0022"),
            '"' => out.extend_from_slice(b"\\\""),
            '\\' => out.extend_from_slice(b"\\\\"),
            '/' if flags & JSON_UNESCAPED_SLASHES == 0 => out.extend_from_slice(b"\\/"),
            '\u{8}' => out.extend_from_slice(b"\\b"),
            '\u{c}' => out.extend_from_slice(b"\\f"),
            '\n' => out.extend_from_slice(b"\\n"),
            '\r' => out.extend_from_slice(b"\\r"),
            '\t' => out.extend_from_slice(b"\\t"),
            '<' if flags & JSON_HEX_TAG != 0 => out.extend_from_slice(b"\\u003C"),
            '>' if flags & JSON_HEX_TAG != 0 => out.extend_from_slice(b"\\u003E"),
            '&' if flags & JSON_HEX_AMP != 0 => out.extend_from_slice(b"\\u0026"),
            '\'' if flags & JSON_HEX_APOS != 0 => out.extend_from_slice(b"\\u0027"),
            c if (c as u32) < 0x20 => {
                out.extend_from_slice(format!("\\u{:04x}", c as u32).as_bytes())
            }
            // PHP escapes the line terminators of JavaScript even with JSON_UNESCAPED_UNICODE.
            c if (c as u32) < 0x80
                || flags & JSON_UNESCAPED_UNICODE != 0 && !matches!(c, '\u{2028}' | '\u{2029}') =>
            {
                let mut buffer = [0; 4];
                out.extend_from_slice(c.encode_utf8(&mut buffer).as_bytes());
            }
            c => {
                let mut units = [0u16; 2];
                for unit in c.encode_utf16(&mut units) {
                    out.extend_from_slice(format!("\\u{unit:04x}").as_bytes());
                }
            }
        }
    }
    out.push(b'"');
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Array;

    fn sp(format: &str, args: &[Value]) -> String {
        String::from_utf8(
            sprintf(
                format.as_bytes(),
                args,
                FormatArguments::Variadic,
                &mut Warnings(&mut Vec::new()),
            )
            .unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn formats_like_php() {
        assert_eq!(
            sp("%.2f %.0f %.0f", &[0.125.into(), 0.5.into(), 1.5.into()]),
            "0.12 0 2"
        );
        assert_eq!(
            sp(
                "%e|%08.2f|%-5d|%'*8s|%g",
                &[
                    12345.678.into(),
                    (-2.5).into(),
                    42.into(),
                    "ab".into(),
                    1000000.0.into()
                ]
            ),
            "1.234568e+4|-0002.50|42   |******ab|1.0e+6"
        );
        assert_eq!(round(0.285, 2, RoundingMode::HalfUp), 0.29);
        assert_eq!(round(5.055, 2, RoundingMode::HalfUp), 5.06);
        assert_eq!(round(0.49999999999999994, 0, RoundingMode::HalfUp), 1.0);
        assert_eq!(number_format(1234.5678, 2, b",", b"."), b"1.234,57");
        assert_eq!(number_format(1234.5, -2, b".", b","), b"1,200");
        assert_eq!(export_float(1e100), "1.0E+100");
        assert_eq!(json_encode(&Value::from(1.0), 0).unwrap(), b"1");
    }

    #[test]
    fn pretty_prints_json() {
        let list: Array = [Value::Int(1), Value::Array(Array::new())]
            .into_iter()
            .collect();
        let value: Array = [("a", Value::Array(list)), ("b", Value::Null)]
            .into_iter()
            .collect();
        assert_eq!(
            json_encode(&Value::Array(value), JSON_PRETTY_PRINT).unwrap(),
            b"{\n    \"a\": [\n        1,\n        []\n    ],\n    \"b\": null\n}"
        );
    }
}
