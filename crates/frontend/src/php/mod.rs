//! PHP 8.2 runtime functions the renderer relies on, with their exact semantics.

pub mod case;
pub mod date;
mod entities;
pub mod hash;
pub mod html;
pub mod number;
pub mod preg;

use std::cmp::Ordering;

use crate::Error;

const WHITESPACE: &[u8] = b" \t\n\r\x0B\x0C";

/// `(string)$float` with the default `precision` of 14 (`zend_gcvt()`).
pub fn float_to_string(value: f64) -> String {
    if value.is_nan() {
        return "NAN".to_string();
    }
    if value.is_infinite() {
        return if value > 0.0 { "INF" } else { "-INF" }.to_string();
    }
    let precision = 14;
    let mut out = String::new();
    if value.is_sign_negative() {
        out.push('-');
    }
    let (digits, decpt) = significant_digits(value.abs(), precision);
    if decpt < -3 || decpt > precision as i32 {
        let exponent = decpt - 1;
        out.push_str(&digits[..1]);
        out.push('.');
        if digits.len() > 1 {
            out.push_str(&digits[1..]);
        } else {
            out.push('0');
        }
        out.push('E');
        out.push(if exponent < 0 { '-' } else { '+' });
        out.push_str(&exponent.abs().to_string());
    } else if decpt < 0 {
        out.push_str("0.");
        out.push_str(&"0".repeat((-decpt) as usize));
        out.push_str(&digits);
    } else {
        let decpt = decpt as usize;
        if digits.len() <= decpt {
            out.push_str(&digits);
            out.push_str(&"0".repeat(decpt - digits.len()));
        } else {
            if decpt == 0 {
                out.push('0');
            } else {
                out.push_str(&digits[..decpt]);
            }
            out.push('.');
            out.push_str(&digits[decpt..]);
        }
    }
    out
}

/// `zend_dtoa()` mode 2: at most `precision` correctly rounded digits without trailing
/// zeros, and the position of the decimal point.
fn significant_digits(value: f64, precision: usize) -> (String, i32) {
    if value == 0.0 {
        return ("0".to_string(), 1);
    }
    let formatted = format!("{:.*e}", precision - 1, value);
    let (mantissa, exponent) = formatted.split_once('e').expect("exponent format");
    let mut digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    while digits.len() > 1 && digits.ends_with('0') {
        digits.pop();
    }
    (digits, exponent.parse::<i32>().expect("exponent") + 1)
}

/// 2^63, the first float above `PHP_INT_MAX`.
pub(crate) const TWO_POW_63: f64 = 9_223_372_036_854_775_808_u64 as f64;

/// `(int)$float`: out-of-range values wrap around modulo 2^64.
pub fn float_to_int(value: f64) -> i64 {
    if !value.is_finite() {
        return 0;
    }
    if (-TWO_POW_63..TWO_POW_63).contains(&value) {
        return value as i64;
    }
    let two_pow_64 = 18_446_744_073_709_551_616.0_f64;
    let mut modulo = value % two_pow_64;
    if modulo < 0.0 {
        modulo += two_pow_64;
    }
    if modulo >= TWO_POW_63 {
        modulo -= two_pow_64;
    }
    modulo as i64
}

/// `zend_dval_to_lval_cap()`, used when numeric strings are cast to int.
fn float_to_int_cap(value: f64) -> i64 {
    if !value.is_finite() {
        return 0;
    }
    if value >= TWO_POW_63 {
        return i64::MAX;
    }
    if value < -TWO_POW_63 {
        return i64::MIN;
    }
    value as i64
}

/// A number parsed from the leading part of a string.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Number {
    Int(i64),
    Float(f64),
}

/// `_is_numeric_string_ex()`: the numeric prefix of `s` and whether the whole string
/// (allowing surrounding whitespace) is numeric.
pub fn numeric_prefix(s: &str) -> Option<(Number, bool)> {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() && WHITESPACE.contains(&b[i]) {
        i += 1;
    }
    let start = i;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    let integer_start = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    let integer_digits = i - integer_start;
    let mut is_float = false;
    let mut end = i;
    if i < b.len() && b[i] == b'.' {
        let mut j = i + 1;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        if integer_digits > 0 || j > i + 1 {
            is_float = true;
            end = j;
        }
    }
    if integer_digits == 0 && !is_float {
        return None;
    }
    if end < b.len() && (b[end] == b'e' || b[end] == b'E') {
        let mut j = end + 1;
        if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
            j += 1;
        }
        let digits_start = j;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        if j > digits_start {
            is_float = true;
            end = j;
        }
    }
    let mut rest = end;
    while rest < b.len() && WHITESPACE.contains(&b[rest]) {
        rest += 1;
    }
    let whole = rest == b.len();
    let text = &s[start..end];
    if !is_float {
        let negative = text.starts_with('-');
        let digits = text.trim_start_matches(['+', '-']);
        let magnitude = digits.bytes().try_fold(0u64, |acc, d| {
            acc.checked_mul(10)?.checked_add(u64::from(d - b'0'))
        });
        match magnitude {
            Some(m) if !negative && m <= i64::MAX as u64 => {
                return Some((Number::Int(m as i64), whole));
            }
            Some(m) if negative && m <= 1u64 << 63 => {
                return Some((Number::Int((m as i128).wrapping_neg() as i64), whole));
            }
            _ => {}
        }
    }
    Some((Number::Float(text.parse().unwrap_or(0.0)), whole))
}

/// `(int)$string`.
pub fn string_to_int(s: &str) -> i64 {
    match numeric_prefix(s) {
        Some((Number::Int(i), _)) => i,
        Some((Number::Float(f), _)) => float_to_int_cap(f),
        None => 0,
    }
}

/// `(float)$string` (`zend_strtod()` on the leading part).
pub fn string_to_float(s: &str) -> f64 {
    match numeric_prefix(s) {
        Some((Number::Int(i), _)) => i as f64,
        Some((Number::Float(f), _)) => f,
        None => 0.0,
    }
}

/// `is_numeric()` for strings, with the parsed value.
pub fn numeric_string(s: &str) -> Option<Number> {
    match numeric_prefix(s) {
        Some((number, true)) => Some(number),
        _ => None,
    }
}

/// PHP 8 comparison of two strings (`<=>`): numerically if both are numeric.
pub fn compare_strings(a: &str, b: &str) -> Ordering {
    match (numeric_string(a), numeric_string(b)) {
        (Some(Number::Int(x)), Some(Number::Int(y))) => x.cmp(&y),
        (Some(x), Some(y)) => {
            let to_f = |n: Number| match n {
                Number::Int(i) => i as f64,
                Number::Float(f) => f,
            };
            to_f(x).partial_cmp(&to_f(y)).unwrap_or(Ordering::Less)
        }
        _ => a.as_bytes().cmp(b.as_bytes()),
    }
}

/// `==` of two strings.
pub fn loose_equals(a: &str, b: &str) -> bool {
    match (numeric_string(a), numeric_string(b)) {
        (Some(_), Some(_)) => compare_strings(a, b) == Ordering::Equal,
        _ => a == b,
    }
}

/// `explode()`; an empty delimiter is a `ValueError`.
pub fn explode<'a>(delimiter: &str, s: &'a str, limit: i64) -> Result<Vec<&'a str>, Error> {
    if delimiter.is_empty() {
        return Err(Error::type_error(
            "explode(): Argument #1 ($separator) cannot be empty",
        ));
    }
    let parts: Vec<&str> = s.split(delimiter).collect();
    Ok(match limit {
        l if l > 0 && parts.len() > l as usize => {
            let mut parts: Vec<&str> = s.splitn(l as usize, delimiter).collect();
            parts.truncate(l as usize);
            parts
        }
        l if l < 0 => {
            let keep = parts.len() as i64 + l;
            parts.into_iter().take(keep.max(0) as usize).collect()
        }
        0 => vec![s],
        _ => parts,
    })
}

/// `trim()` with an explicit character list (single characters only).
pub fn trim_chars<'a>(s: &'a str, chars: &str) -> &'a str {
    s.trim_matches(|c| chars.contains(c))
}

/// `strtolower()`: ASCII only since PHP 8.
pub fn strtolower(s: &str) -> String {
    s.to_ascii_lowercase()
}

pub fn strtoupper(s: &str) -> String {
    s.to_ascii_uppercase()
}

/// `ucfirst()`.
pub fn ucfirst(s: &str) -> String {
    let mut out = s.to_string();
    if let Some(first) = out.get_mut(0..1) {
        first.make_ascii_uppercase();
    }
    out
}

/// `lcfirst()`.
pub fn lcfirst(s: &str) -> String {
    let mut out = s.to_string();
    if let Some(first) = out.get_mut(0..1) {
        first.make_ascii_lowercase();
    }
    out
}

/// `ucwords()` with the default delimiters.
pub fn ucwords(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut capitalize = true;
    for c in s.chars() {
        out.push(if capitalize {
            c.to_ascii_uppercase()
        } else {
            c
        });
        capitalize = matches!(c, ' ' | '\t' | '\r' | '\n' | '\x0C' | '\x0B');
    }
    out
}

/// `str_ireplace()` with a single search string.
pub fn str_ireplace(search: &str, replace: &str, subject: &str) -> String {
    if search.is_empty() {
        return subject.to_string();
    }
    let lower_subject = subject.to_ascii_lowercase();
    let lower_search = search.to_ascii_lowercase();
    let mut out = String::with_capacity(subject.len());
    let mut last = 0;
    for (index, _) in lower_subject.match_indices(&lower_search) {
        out.push_str(&subject[last..index]);
        out.push_str(replace);
        last = index + search.len();
    }
    out.push_str(&subject[last..]);
    out
}

/// `strcspn()`: the length of the leading part without any of the given bytes.
pub fn strcspn(s: &str, reject: &[u8]) -> usize {
    s.bytes()
        .position(|b| reject.contains(&b))
        .unwrap_or(s.len())
}

/// `substr()` on byte offsets that must stay on character boundaries for valid input.
pub fn substr(s: &str, start: usize, length: Option<usize>) -> &str {
    let start = start.min(s.len());
    let end = length.map_or(s.len(), |l| (start + l).min(s.len()));
    s.get(start..end).unwrap_or("")
}

/// `chr()`: the byte for the code point modulo 256, `None` for bytes that are not ASCII.
pub fn chr(code: i64) -> Option<String> {
    let byte = code.rem_euclid(256) as u8;
    byte.is_ascii().then(|| (byte as char).to_string())
}

/// `rawurlencode()`.
pub fn rawurlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `mb_strlen()` in UTF-8.
pub fn mb_strlen(s: &str) -> i64 {
    s.chars().count() as i64
}

/// `mb_strlen()` of a byte string that may not be valid UTF-8 (lead-byte table of PHP 8.2).
pub fn mb_strlen_bytes(b: &[u8]) -> i64 {
    let (mut i, mut count) = (0, 0);
    while i < b.len() {
        i += match b[i] {
            0xC2..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF4 => 4,
            _ => 1,
        };
        count += 1;
    }
    count
}

/// `mb_substr()` in UTF-8.
pub fn mb_substr(s: &str, start: i64, length: Option<i64>) -> String {
    let chars: Vec<char> = s.chars().collect();
    let count = chars.len() as i64;
    let mut from = if start < 0 {
        (count + start).max(0)
    } else {
        start.min(count)
    };
    let to = match length {
        None => count,
        Some(l) if l < 0 => (count + l).max(0),
        Some(l) => (from + l).min(count),
    };
    if from > to {
        from = to;
    }
    chars[from as usize..to as usize].iter().collect()
}

/// `mb_strpos()` / `mb_strrpos()` with offset 0: the character index of the needle.
pub fn mb_strpos(haystack: &str, needle: &str, reverse: bool) -> Option<i64> {
    let index = if reverse {
        haystack.rfind(needle)
    } else {
        haystack.find(needle)
    }?;
    Some(haystack[..index].chars().count() as i64)
}

/// `json_encode()` of a string with `JSON_HEX_AMP | JSON_HEX_APOS | JSON_HEX_QUOT | JSON_HEX_TAG`.
pub fn json_encode_string_hex(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\u0022"),
            '\\' => out.push_str("\\\\"),
            '/' => out.push_str("\\/"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '<' => out.push_str("\\u003C"),
            '>' => out.push_str("\\u003E"),
            '&' => out.push_str("\\u0026"),
            '\'' => out.push_str("\\u0027"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c if (c as u32) < 0x80 => out.push(c),
            c => {
                let mut units = [0u16; 2];
                for unit in c.encode_utf16(&mut units) {
                    out.push_str(&format!("\\u{unit:04x}"));
                }
            }
        }
    }
    out.push('"');
    out
}

/// `str_getcsv()` with an escape character of `\` and enclosure `"`, as far as
/// `ArrayUtility::getValueByPath()` needs it for single-character delimiters.
pub fn str_getcsv(s: &str, delimiter: char) -> Vec<String> {
    let mut fields = Vec::new();
    let mut field = String::new();
    let mut chars = s.chars().peekable();
    let mut at_field_start = true;
    loop {
        if at_field_start && chars.peek() == Some(&'"') {
            chars.next();
            loop {
                match chars.next() {
                    None => break,
                    Some('"') if chars.peek() == Some(&'"') => {
                        chars.next();
                        field.push('"');
                    }
                    Some('"') => break,
                    Some('\\') => {
                        field.push('\\');
                        if let Some(next) = chars.next() {
                            field.push(next);
                        }
                    }
                    Some(c) => field.push(c),
                }
            }
            at_field_start = false;
            continue;
        }
        match chars.next() {
            None => {
                fields.push(std::mem::take(&mut field));
                break;
            }
            Some(c) if c == delimiter => {
                fields.push(std::mem::take(&mut field));
                at_field_start = true;
            }
            Some(c) => {
                field.push(c);
                at_field_start = false;
            }
        }
    }
    fields
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floats_print_like_php() {
        for (value, expected) in [
            (0.1 + 0.2, "0.3"),
            (1e14, "1.0E+14"),
            (1e13, "10000000000000"),
            (-0.0, "-0"),
            (0.00001, "1.0E-5"),
            (0.0001, "0.0001"),
            (123456789012345678.0, "1.2345678901235E+17"),
            (1.5, "1.5"),
            (-2.25, "-2.25"),
            (1e25, "1.0E+25"),
        ] {
            assert_eq!(float_to_string(value), expected, "{value}");
        }
    }

    #[test]
    fn casts_follow_php() {
        assert_eq!(float_to_int(1e19), -8446744073709551616);
        assert_eq!(float_to_int(-1e19), 8446744073709551616);
        assert_eq!(string_to_int("1e19"), i64::MAX);
        assert_eq!(string_to_int("99999999999999999999"), i64::MAX);
        assert_eq!(string_to_int(" 12abc"), 12);
        assert_eq!(string_to_int("1.9e2"), 190);
        assert_eq!(string_to_int("0x1A"), 0);
        assert_eq!(string_to_float("\t.5e1x"), 5.0);
        assert_eq!(string_to_float("1e"), 1.0);
        assert_eq!(string_to_float("-"), 0.0);
        assert!(string_to_float("1e999").is_infinite());
    }
}
