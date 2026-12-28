//! PHP functions and TYPO3 utility methods the ViewHelpers use, on top of `typo3-php`.

use serde_json::Value as Json;
use typo3_php::string::{ENT_QUOTES, ENT_SUBSTITUTE};
use typo3_php::{Array, Key, Value, Warnings};

use crate::{Exception, Result};

/// `htmlspecialchars($s)` with the defaults (`ENT_QUOTES | ENT_SUBSTITUTE`, UTF-8).
pub fn hsc(s: &str) -> String {
    String::from_utf8_lossy(&hsc_bytes(s.as_bytes())).into_owned()
}

pub fn hsc_bytes(s: &[u8]) -> Vec<u8> {
    htmlspecialchars(s, ENT_QUOTES | ENT_SUBSTITUTE, true)
}

pub fn htmlspecialchars(s: &[u8], flags: u32, double_encode: bool) -> Vec<u8> {
    typo3_php::string::htmlspecialchars(
        s,
        flags,
        b"UTF-8",
        double_encode,
        &mut Warnings(&mut Vec::new()),
    )
}

/// `empty()` of a string.
pub fn php_empty(s: &str) -> bool {
    s.is_empty() || s == "0"
}

/// `empty($options[...])` of a string option.
pub fn empty_option(s: &str) -> bool {
    php_empty(s)
}

/// `GeneralUtility::implodeAttributes()`.
pub fn implode_attributes(attributes: &[(&str, String)], xhtml_safe: bool) -> String {
    let mut list: Vec<(String, String)> = Vec::new();
    for (name, value) in attributes {
        if xhtml_safe {
            let name = name.to_ascii_lowercase();
            if list.iter().any(|(existing, _)| *existing == name) {
                continue;
            }
            list.push((name, hsc(value)));
        } else {
            list.push((name.to_string(), value.clone()));
        }
    }
    list.into_iter()
        .filter(|(_, value)| !value.is_empty())
        .map(|(name, value)| format!("{name}=\"{value}\""))
        .collect::<Vec<_>>()
        .join(" ")
}

/// A JSON scalar as PHP string (`(string)$value`).
pub fn json_to_string(json: &Json) -> String {
    match json {
        Json::Null => String::new(),
        Json::Bool(true) => "1".into(),
        Json::Bool(false) => String::new(),
        Json::Number(n) => match n.as_i64() {
            Some(i) => i.to_string(),
            None => typo3_php::php::float_to_string(n.as_f64().unwrap_or_default()),
        },
        Json::String(s) => s.clone(),
        Json::Array(_) | Json::Object(_) => "Array".into(),
    }
}

/// A JSON value (of TCA or a fixture) as PHP value: objects become arrays with normalized keys.
pub fn json_to_value(json: &Json) -> Value {
    match json {
        Json::Null => Value::Null,
        Json::Bool(b) => Value::Bool(*b),
        Json::Number(n) => match n.as_i64() {
            Some(i) => Value::Int(i),
            None => Value::Float(n.as_f64().unwrap_or_default()),
        },
        Json::String(s) => Value::from(s.as_str()),
        Json::Array(list) => Value::Array(list.iter().map(json_to_value).collect()),
        Json::Object(object) => Value::Array(
            object
                .iter()
                .map(|(key, value)| (key.as_str(), json_to_value(value)))
                .collect(),
        ),
    }
}

/// PHP truthiness of a JSON value.
pub fn json_truthy(json: &Json) -> bool {
    json_to_value(json).to_bool()
}

/// `(string)$value`; arrays convert to "Array", objects need `__toString()`.
pub fn value_to_string(value: &Value) -> Result<String> {
    Ok(String::from_utf8_lossy(&value_to_bytes(value)?).into_owned())
}

pub fn value_to_bytes(value: &Value) -> Result<Vec<u8>> {
    typo3_php::php::to_string(value, &mut Warnings(&mut Vec::new())).map_err(Exception::from)
}

/// `(int)$value`.
pub fn to_int(value: &Value) -> i64 {
    typo3_php::operators::to_int(value, &mut Warnings(&mut Vec::new()))
}

/// `(float)$value`.
pub fn to_float(value: &Value) -> f64 {
    typo3_php::operators::to_float(value, &mut Warnings(&mut Vec::new()))
}

/// `$a <=> $b`.
pub fn compare(a: &Value, b: &Value) -> i32 {
    typo3_php::compare::compare(a, b, &mut Warnings(&mut Vec::new()))
}

/// `$a == $b`.
pub fn loose_equals(a: &Value, b: &Value) -> bool {
    typo3_php::compare::equals(a, b, &mut Warnings(&mut Vec::new()))
}

/// An `int` parameter of a function without `strict_types`: scalars are coerced, other
/// values throw a `TypeError`.
pub fn int_parameter(value: &Value, function: &str) -> Result<i64> {
    let coerced = match value {
        Value::Int(i) => Some(*i),
        Value::Bool(b) => Some(*b as i64),
        Value::Float(f) if f.fract() == 0.0 && f.is_finite() => Some(*f as i64),
        Value::String(s) => match typo3_php::php::is_numeric(s) {
            Some(typo3_php::php::Number::Int(i)) => Some(i),
            Some(typo3_php::php::Number::Float(f)) if f.fract() == 0.0 => Some(f as i64),
            _ => None,
        },
        _ => None,
    };
    coerced.ok_or_else(|| {
        Exception::new(
            "TypeError",
            format!(
                "{function}(): Argument #1 ($value) must be of type int, {} given",
                typo3_php::php::type_name(value)
            ),
            0,
        )
    })
}

/// `GeneralUtility::trimExplode()` without limit.
pub fn trim_explode(delimiter: &str, s: &str, remove_empty: bool) -> Vec<String> {
    s.split(delimiter)
        .filter(|item| !remove_empty || !php_trim(item).is_empty())
        .map(|item| php_trim(item).to_string())
        .collect()
}

/// `trim()` with PHP's default characters.
pub fn php_trim(s: &str) -> &str {
    s.trim_matches(|c| matches!(c, ' ' | '\t' | '\n' | '\r' | '\0' | '\x0B'))
}

/// `GeneralUtility::camelCaseToLowerCaseUnderscored()`: an underscore before each capital
/// letter that follows a word character (`/(?<=\w)([A-Z])/`).
pub fn camel_case_to_lower_case_underscored(s: &str) -> String {
    let mut out = String::new();
    let mut previous: Option<char> = None;
    for c in s.chars() {
        if c.is_ascii_uppercase() && previous.is_some_and(|p| p.is_ascii_alphanumeric() || p == '_')
        {
            out.push('_');
        }
        out.push(c);
        previous = Some(c);
    }
    String::from_utf8_lossy(&typo3_php::string::mb_strtolower(out.as_bytes())).into_owned()
}

/// `GeneralUtility::underscoredToUpperCamelCase()`: `strtolower()`, then `ucwords()` of the
/// words between underscores, which only capitalizes after whitespace.
pub fn underscored_to_upper_camel_case(s: &str) -> String {
    let words = s.to_ascii_lowercase().replace('_', " ");
    let mut out = String::with_capacity(words.len());
    let mut capitalize = true;
    for c in words.chars() {
        if capitalize {
            out.push(c.to_ascii_uppercase());
        } else {
            out.push(c);
        }
        capitalize = matches!(c, ' ' | '\t' | '\r' | '\n' | '\x0C' | '\x0B');
    }
    out.replace(' ', "")
}

/// `GeneralUtility::underscoredToLowerCamelCase()`.
pub fn underscored_to_lower_camel_case(s: &str) -> String {
    let upper = underscored_to_upper_camel_case(s);
    String::from_utf8_lossy(&typo3_php::string::lcfirst(upper.as_bytes())).into_owned()
}

/// `$array[$key]` with a string key.
pub fn get<'a>(array: &'a Array, key: &str) -> Option<&'a Value> {
    array.get(&Key::from(key))
}

/// `array_is_list()`.
pub fn array_is_list(array: &Array) -> bool {
    typo3_php::standard::array_is_list(array)
}

/// `parse_url($uri, PHP_URL_SCHEME)`: `None` where PHP finds no scheme (also for
/// "host:port").
pub fn url_scheme(uri: &str) -> Option<String> {
    let bytes = uri.as_bytes();
    let e = uri.find(':')?;
    let scheme = &uri[..e];
    if e == 0
        || !scheme
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'.' | b'-'))
    {
        return None;
    }
    if e + 1 < bytes.len() && bytes[e + 1] != b'/' {
        let mut p = e + 1;
        while p < bytes.len() && bytes[p].is_ascii_digit() {
            p += 1;
        }
        if (p == bytes.len() || bytes[p] == b'/') && p - e < 7 {
            return None;
        }
    }
    Some(scheme.to_string())
}

/// `ArrayUtility::arrayDiffKeyRecursive()`.
pub fn array_diff_key_recursive(array: &Array, remove: &Array) -> Array {
    let mut result = Array::new();
    for (key, value) in array.iter() {
        match remove.get(key) {
            None => result.insert(key.clone(), value.clone()),
            Some(Value::Array(nested_remove)) => {
                if let Value::Array(nested) = value {
                    let diffed = array_diff_key_recursive(nested, nested_remove);
                    if !diffed.is_empty() {
                        result.insert(key.clone(), Value::Array(diffed));
                    }
                }
            }
            Some(_) => {}
        }
    }
    result
}

/// A case of a backed enum, as `f:constant` returns it.
#[derive(Debug, Clone)]
pub struct EnumCase {
    pub class: &'static str,
    pub name: &'static str,
    pub value: Value,
}

impl typo3_php::Object for EnumCase {
    fn class_name(&self) -> &str {
        self.class
    }

    fn property(&self, name: &str) -> Option<Value> {
        match name {
            "name" => Some(Value::from(self.name)),
            "value" => Some(self.value.clone()),
            _ => None,
        }
    }

    fn properties(&self) -> Array {
        [
            ("name", Value::from(self.name)),
            ("value", self.value.clone()),
        ]
        .into_iter()
        .collect()
    }

    fn instance_of(&self, class: &str) -> bool {
        ["UnitEnum", "BackedEnum", self.class]
            .iter()
            .any(|c| c.eq_ignore_ascii_case(class.trim_start_matches('\\')))
    }
}

/// `GeneralUtility::formatSize()` with the decimal point of the C locale.
pub fn format_size(size: i64, labels: &str) -> String {
    let (base, labels): (f64, Vec<String>) = match labels {
        "" | "iec" => (
            1024.0,
            [" ", " Ki", " Mi", " Gi", " Ti", " Pi", " Ei", " Zi", " Yi"]
                .iter()
                .map(|label| label.to_string())
                .collect(),
        ),
        "si" => (
            1000.0,
            [" ", " k", " M", " G", " T", " P", " E", " Z", " Y"]
                .iter()
                .map(|label| label.to_string())
                .collect(),
        ),
        labels => (
            1024.0,
            labels
                .replace('"', "")
                .split('|')
                .map(str::to_string)
                .collect(),
        ),
    };
    let size = size.max(0) as f64;
    let mut multiplier = ((if size > 0.0 { size.ln() } else { 0.0 }) / base.ln()).floor();
    let units = size / base.powf(multiplier);
    if units > base * 0.9 {
        multiplier += 1.0;
    }
    let multiplier = multiplier.min((labels.len() - 1) as f64);
    let units = size / base.powf(multiplier);
    let decimals = if multiplier > 0.0 && units < 20.0 {
        2
    } else {
        0
    };
    format!(
        "{}{}",
        String::from_utf8_lossy(&typo3_php::format::number_format(
            units, decimals, b".", b""
        )),
        labels[multiplier as usize]
    )
}
