//! Small PHP functions the authentication needs on top of `typo3-php`.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use typo3_php::{Array, Key, Value, Warnings};

/// `(int) $value`.
pub fn to_int(value: &Value) -> i64 {
    typo3_php::operators::to_int(value, &mut Warnings(&mut Vec::new()))
}

/// `(string) $value` of a scalar or `null`; arrays become "Array".
pub fn to_string(value: &Value) -> String {
    let bytes =
        typo3_php::php::to_string(value, &mut Warnings(&mut Vec::new())).unwrap_or_default();
    String::from_utf8_lossy(&bytes).into_owned()
}

/// `(int)` of a byte string.
pub fn bytes_to_int(bytes: &[u8]) -> i64 {
    to_int(&Value::String(bytes.to_vec()))
}

/// `$array['a']['b']...`.
pub fn path<'a>(array: &'a Array, path: &[&str]) -> Option<&'a Value> {
    let (first, rest) = path.split_first()?;
    let value = array.get(&Key::from(*first))?;
    if rest.is_empty() {
        return Some(value);
    }
    match value {
        Value::Array(inner) => self::path(inner, rest),
        _ => None,
    }
}

pub fn key_string(key: &Key) -> String {
    match key {
        Key::Int(i) => i.to_string(),
        Key::String(s) => String::from_utf8_lossy(s).into_owned(),
    }
}

/// `base64_encode()`.
pub fn base64_encode(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

/// `base64_decode()` in non-strict mode: characters outside the alphabet are skipped,
/// incomplete trailing bits dropped.
pub fn base64_decode(input: &str) -> Vec<u8> {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::new();
    let mut accumulator: u32 = 0;
    let mut bits = 0;
    for byte in input.bytes() {
        let Some(value) = ALPHABET.iter().position(|&c| c == byte) else {
            continue;
        };
        accumulator = (accumulator << 6) | value as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((accumulator >> bits) as u8);
        }
    }
    out
}

/// `StringUtility::base64urlEncode()`.
pub fn base64url_encode(bytes: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// `StringUtility::base64urlDecode()` in non-strict mode.
pub fn base64url_decode(input: &str) -> Vec<u8> {
    base64_decode(&input.replace('-', "+").replace('_', "/"))
}

/// `random_bytes()`.
pub fn random_bytes(length: usize) -> Vec<u8> {
    let mut bytes = vec![0u8; length];
    getrandom::fill(&mut bytes).expect("operating system random source");
    bytes
}

/// `Random::generateRandomHexString()`.
pub fn random_hex(length: usize) -> String {
    let bytes = random_bytes(length.div_ceil(2));
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    hex[..length].to_string()
}

/// `htmlspecialchars()` with `ENT_QUOTES | ENT_SUBSTITUTE | ENT_HTML401`.
pub fn htmlspecialchars(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#039;"),
            other => out.push(other),
        }
    }
    out
}

/// `strip_tags()`.
pub fn strip_tags(text: &str) -> String {
    String::from_utf8_lossy(&typo3_php::string::strip_tags(text.as_bytes(), None)).into_owned()
}

/// `gmdate()` of the formats the backend uses.
pub fn gmdate(format: &str, timestamp: i64) -> String {
    // gmdate() names the zone "GMT" where the UTC zone of date() says "UTC"
    let mut adapted = String::with_capacity(format.len());
    let mut chars = format.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                adapted.push(c);
                if let Some(next) = chars.next() {
                    adapted.push(next);
                }
            }
            'T' => adapted.push_str("\\G\\M\\T"),
            other => adapted.push(other),
        }
    }
    let date = typo3_php::datetime::DateTime::new(timestamp, typo3_php::datetime::TimeZone::Utc);
    String::from_utf8_lossy(&date.format(adapted.as_bytes())).into_owned()
}

/// `date()` in the default time zone, which is UTC in the port.
pub fn date(format: &str, timestamp: i64) -> String {
    let date = typo3_php::datetime::DateTime::new(timestamp, typo3_php::datetime::TimeZone::Utc);
    String::from_utf8_lossy(&date.format(format.as_bytes())).into_owned()
}

/// `rawurlencode()`.
pub fn rawurlencode(text: &str) -> String {
    String::from_utf8_lossy(&typo3_php::string::rawurlencode(text.as_bytes())).into_owned()
}

/// `is_numeric()` of a string.
pub fn is_numeric(text: &str) -> bool {
    typo3_php::php::is_numeric(text.as_bytes()).is_some()
}

/// `MathUtility::canBeInterpretedAsInteger()` of a string.
pub fn can_be_interpreted_as_integer(text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    let int = bytes_to_int(text.as_bytes());
    int.to_string() == text
}
