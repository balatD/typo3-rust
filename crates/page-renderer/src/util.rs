//! PHP functions and TYPO3 utility methods (`GeneralUtility`, `ArrayUtility`, `PathUtility`)
//! the renderer relies on.

use md5::{Digest, Md5};
use typo3_php::string::{ENT_DEFAULT, htmlspecialchars as php_htmlspecialchars};
use typo3_php::{Array, Key, Value, Warnings};

/// PHP truthiness of a string: neither "" nor "0".
pub(crate) fn truthy(s: &str) -> bool {
    !s.is_empty() && s != "0"
}

/// `(string)$value`; arrays become "Array" like in PHP.
pub fn to_string(value: &Value) -> String {
    let bytes =
        typo3_php::php::to_string(value, &mut Warnings(&mut Vec::new())).unwrap_or_default();
    String::from_utf8_lossy(&bytes).into_owned()
}

/// `(string)$key`.
pub(crate) fn key_string(key: &Key) -> String {
    match key {
        Key::Int(i) => i.to_string(),
        Key::String(s) => String::from_utf8_lossy(s).into_owned(),
    }
}

/// `htmlspecialchars($string)` with the default flags and UTF-8.
pub fn htmlspecialchars(s: &str) -> String {
    let bytes = php_htmlspecialchars(
        s.as_bytes(),
        ENT_DEFAULT,
        b"UTF-8",
        true,
        &mut Warnings(&mut Vec::new()),
    );
    String::from_utf8_lossy(&bytes).into_owned()
}

/// `GeneralUtility::implodeAttributes()`.
pub fn implode_attributes(attributes: &Array, xhtml_safe: bool, keep_blank: bool) -> String {
    let mut list: Vec<(String, String)> = Vec::new();
    for (name, value) in attributes.iter() {
        let mut name = key_string(name);
        let mut value = to_string(value);
        if xhtml_safe {
            name = name.to_ascii_lowercase();
            if list.iter().any(|(existing, _)| *existing == name) {
                continue;
            }
            value = htmlspecialchars(&value);
        }
        list.push((name, value));
    }
    list.into_iter()
        .filter(|(_, value)| !value.is_empty() || keep_blank)
        .map(|(name, value)| format!("{name}=\"{value}\""))
        .collect::<Vec<_>>()
        .join(" ")
}

/// `isset($array[$key])`.
pub(crate) fn isset(array: &Array, key: &Key) -> bool {
    array.get(key).is_some_and(|value| !value.is_null())
}

/// `ArrayUtility::mergeRecursiveWithOverrule()` with its defaults (add keys, include empty
/// values, "__UNSET" removes keys).
pub fn merge_recursive_with_overrule(original: &mut Array, overrule: &Array) {
    for (key, value) in overrule.iter() {
        if value.as_str() == Some("__UNSET") {
            original.remove(key);
            continue;
        }
        match (original.get(key), value) {
            (Some(Value::Array(existing)), Value::Array(overrule)) => {
                let mut merged = existing.clone();
                merge_recursive_with_overrule(&mut merged, overrule);
                original.insert(key.clone(), merged);
            }
            (Some(Value::Array(_)), _) => {}
            _ => original.insert(key.clone(), value.clone()),
        }
    }
}

/// `ArrayUtility::filterRecursive($array, $callback, ARRAY_FILTER_USE_KEY)`.
pub(crate) fn filter_recursive_keys(array: &Array, keep: &dyn Fn(&Key) -> bool) -> Array {
    array
        .iter()
        .filter(|(key, _)| keep(key))
        .map(|(key, value)| match value {
            Value::Array(nested) => (
                key.clone(),
                Value::Array(filter_recursive_keys(nested, keep)),
            ),
            other => (key.clone(), other.clone()),
        })
        .collect()
}

/// `(array)$value`.
pub(crate) fn to_array(value: Option<&Value>) -> Array {
    match value {
        None | Some(Value::Null) => Array::new(),
        Some(Value::Array(array)) => array.clone(),
        Some(other) => [other.clone()].into_iter().collect(),
    }
}

/// `GeneralUtility::trimExplode()` without limit.
pub fn trim_explode(delimiter: &str, s: &str, remove_empty: bool) -> Vec<String> {
    s.split(delimiter)
        .filter(|item| !remove_empty || !php_trim(item).is_empty())
        .map(|item| php_trim(item).to_string())
        .collect()
}

/// `trim()` with PHP's default character list.
pub(crate) fn php_trim(s: &str) -> &str {
    s.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B'])
}

/// `PathUtility::hasProtocolAndScheme()`.
pub fn has_protocol_and_scheme(path: &str) -> bool {
    path.starts_with("//") || path.find("://").is_some_and(|position| position > 0)
}

/// `basename($path)`.
pub(crate) fn basename(path: &str) -> &str {
    let trimmed = path.trim_end_matches('/');
    trimmed.rsplit('/').next().unwrap_or(trimmed)
}

/// `dirname($path)`.
pub(crate) fn dirname(path: &str) -> String {
    String::from_utf8_lossy(&typo3_php::string::dirname(path.as_bytes())).into_owned()
}

/// `PathUtility::getCanonicalPath()` on a non-Windows system.
pub(crate) fn canonical_path(path: &str) -> String {
    let mut path = php_trim(&path.replace('\\', "/")).to_string();
    let mut protocol = String::new();
    if let Some(position) = path.find("://") {
        protocol = format!("{}://", &path[..position]);
        let rest = &path[position + 3..];
        path = rest.split("://").next().unwrap_or_default().to_string();
    }
    let mut absolute_prefix = "";
    if path.starts_with('/') {
        path = path.trim_start_matches('/').to_string();
        absolute_prefix = "/";
    }
    let mut parts: Vec<&str> = path.split('/').collect();
    let mut count = parts.len() as i64;
    let mut index: i64 = 0;
    // A literal port: the index arithmetic of the upstream loop decides which parts survive.
    while index < count {
        if at(&parts, index) == Some("") {
            parts.remove(index as usize);
            index -= 1;
            count -= 1;
        }
        if at(&parts, index).unwrap_or("") == "." {
            parts.remove(index as usize);
            index -= 1;
            count -= 1;
        }
        if at(&parts, index).unwrap_or("") == ".." {
            if index >= 1 {
                parts.drain(index as usize - 1..=index as usize);
                index -= 2;
                count -= 2;
            } else if !absolute_prefix.is_empty() {
                parts.remove(index as usize);
                index -= 1;
                count -= 1;
            }
        }
        index += 1;
    }
    format!("{protocol}{absolute_prefix}{}", parts.join("/"))
}

fn at<'a>(parts: &[&'a str], index: i64) -> Option<&'a str> {
    usize::try_from(index)
        .ok()
        .and_then(|index| parts.get(index).copied())
}

pub(crate) fn md5_hex(data: &[u8]) -> String {
    hex(&Md5::digest(data))
}

pub(crate) fn sha1_hex(data: &[u8]) -> String {
    hex(&sha1::Sha1::digest(data))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// `hash_hmac('sha1', $data, $key)`.
pub(crate) fn hmac_sha1_hex(key: &[u8], data: &[u8]) -> String {
    const BLOCK: usize = 64;
    let mut block = [0u8; BLOCK];
    if key.len() > BLOCK {
        block[..20].copy_from_slice(&sha1::Sha1::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner = sha1::Sha1::new();
    inner.update(block.map(|b| b ^ 0x36));
    inner.update(data);
    let mut outer = sha1::Sha1::new();
    outer.update(block.map(|b| b ^ 0x5c));
    outer.update(inner.finalize());
    hex(&outer.finalize())
}

const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub(crate) fn base64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(BASE64[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// `base64_decode($value)` in non-strict mode: characters outside the alphabet are skipped.
pub(crate) fn base64_decode_lenient(value: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buffer = 0u32;
    let mut bits = 0;
    for byte in value.bytes() {
        if byte == b'=' {
            continue;
        }
        let Some(index) = BASE64.iter().position(|c| *c == byte) else {
            continue;
        };
        buffer = (buffer << 6) | index as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers_follow_php() {
        assert_eq!(
            hmac_sha1_hex(b"key", b"The quick brown fox jumps over the lazy dog"),
            "de7c9b85b8b78aa6bc8a7a36f70a90701c9db4d9"
        );
        assert_eq!(base64_encode(b"ab"), "YWI=");
        assert_eq!(base64_decode_lenient("YW I="), b"ab");
        assert_eq!(
            canonical_path("/fileadmin/../typo3temp/./x//y"),
            "/typo3temp/x/y"
        );
        assert_eq!(canonical_path("a/../../b"), "../b");
        assert!(has_protocol_and_scheme("//cdn"));
        assert!(!has_protocol_and_scheme("://x"));
    }
}
