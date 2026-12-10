//! Helpers of `GeneralUtility`, `MathUtility`, `StringUtility`, `ArrayUtility` and
//! `TypoScriptService` that the renderer calls.

use indexmap::IndexMap;
use typo3_core::php::trim;
use typo3_typoscript::{ArrayValue, TypoScriptArray};

use crate::php::{self, preg::Regex};
use crate::{Error, Value};

/// `MathUtility::canBeInterpretedAsInteger()`.
pub fn can_be_interpreted_as_integer(value: &Value) -> bool {
    match value {
        Value::Int(_) => true,
        Value::Bool(b) => *b,
        Value::String(s) => php::string_to_int(s).to_string() == *s,
        Value::Float(f) => {
            !f.is_nan() && php::float_to_int(*f).to_string() == php::float_to_string(*f)
        }
        _ => false,
    }
}

pub fn str_is_integer(s: &str) -> bool {
    php::string_to_int(s).to_string() == s
}

/// `GeneralUtility::inList()`.
pub fn in_list(list: &str, item: &str) -> bool {
    format!(",{list},").contains(&format!(",{item},"))
}

/// `GeneralUtility::intExplode()`.
pub fn int_explode(delimiter: &str, s: &str) -> Vec<i64> {
    s.split(delimiter).map(php::string_to_int).collect()
}

/// `GeneralUtility::revExplode()` with a limit of 2.
pub fn rev_explode_2<'a>(delimiter: &str, s: &'a str) -> Vec<&'a str> {
    match s.rfind(delimiter) {
        Some(position) => vec![&s[..position], &s[position + delimiter.len()..]],
        None => vec![s],
    }
}

/// `GeneralUtility::splitCalc()`; note that a remaining "0" ends the loop.
pub fn split_calc(s: &str, operators: &[u8]) -> Vec<(String, String)> {
    let mut parts = Vec::new();
    let mut sign = "+".to_string();
    let mut rest = s.to_string();
    while Value::from(rest.as_str()).truthy() {
        let length = php::strcspn(&rest, operators);
        parts.push((sign, trim(&rest[..length]).to_string()));
        sign = php::substr(&rest, length, Some(1)).to_string();
        rest = php::substr(&rest, length + 1, None).to_string();
    }
    parts
}

/// An intermediate result of PHP arithmetic on int|float.
#[derive(Debug, Clone, Copy)]
pub enum Num {
    Int(i64),
    Float(f64),
}

impl Num {
    pub fn as_f64(self) -> f64 {
        match self {
            Num::Int(i) => i as f64,
            Num::Float(f) => f,
        }
    }

    pub fn add(self, other: Num) -> Num {
        match (self, other) {
            (Num::Int(a), Num::Int(b)) => a
                .checked_add(b)
                .map_or(Num::Float(a as f64 + b as f64), Num::Int),
            _ => Num::Float(self.as_f64() + other.as_f64()),
        }
    }

    pub fn sub(self, other: Num) -> Num {
        match (self, other) {
            (Num::Int(a), Num::Int(b)) => a
                .checked_sub(b)
                .map_or(Num::Float(a as f64 - b as f64), Num::Int),
            _ => Num::Float(self.as_f64() - other.as_f64()),
        }
    }

    pub fn mul(self, other: Num) -> Num {
        match (self, other) {
            (Num::Int(a), Num::Int(b)) => a
                .checked_mul(b)
                .map_or(Num::Float(a as f64 * b as f64), Num::Int),
            _ => Num::Float(self.as_f64() * other.as_f64()),
        }
    }

    /// `/` with a non-zero divisor.
    pub fn div(self, other: Num) -> Num {
        match (self, other) {
            (Num::Int(a), Num::Int(b)) if b != 0 && a % b == 0 && !(a == i64::MIN && b == -1) => {
                Num::Int(a / b)
            }
            _ => Num::Float(self.as_f64() / other.as_f64()),
        }
    }

    pub fn to_value(self) -> Value {
        match self {
            Num::Int(i) => Value::Int(i),
            Num::Float(f) => Value::Float(f),
        }
    }

    /// Coercion to an `int` return type: fractions are cut, non-representable floats fail.
    pub fn to_int_return(self) -> Result<i64, Error> {
        match self {
            Num::Int(i) => Ok(i),
            Num::Float(f) if f.is_finite() && (-php::TWO_POW_63..php::TWO_POW_63).contains(&f) => {
                Ok(f as i64)
            }
            Num::Float(_) => Err(Error::type_error(
                "Return value must be of type int, float returned",
            )),
        }
    }
}

/// `MathUtility::calculateWithPriorityToAdditionAndSubtraction()`.
pub fn calculate_with_priority(s: &str) -> Result<Value, Error> {
    let s: String = s
        .chars()
        .filter(|c| !matches!(c, ' ' | '\t' | '\n' | '\x0B' | '\x0C' | '\r'))
        .collect();
    let s = format!("+{s}");
    static OPERATIONS: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    let regex = php::preg::cached(&OPERATIONS, r"/([\*\/\+-^%])([\*\/\+-^%]?[0-9\.]*)/");
    let matches = regex
        .find_all(s.as_bytes(), None)
        .map_err(|_| Error::unsupported("PCRE error"))?;
    let text = |captures: &php::preg::Captures, index: usize| {
        String::from_utf8_lossy(php::preg::group(s.as_bytes(), captures, index)).into_owned()
    };
    let mut number = Num::Int(0);
    let mut main_sign = "+".to_string();
    let mut error = "";
    let mut buffer = Num::Float(
        matches
            .first()
            .map_or(0.0, |m| php::string_to_float(&text(m, 2))),
    );
    for captures in matches.iter().skip(1) {
        let v = php::string_to_float(&text(captures, 2));
        let sign = text(captures, 1);
        if sign == "+" || sign == "-" {
            number = if main_sign == "-" {
                number.sub(buffer)
            } else {
                number.add(buffer)
            };
            main_sign = sign;
            buffer = Num::Float(v);
            continue;
        }
        match sign.as_str() {
            "/" => {
                if v != 0.0 {
                    buffer = buffer.div(Num::Float(v));
                } else {
                    error = "dividing by zero";
                }
            }
            "%" => {
                if v != 0.0 {
                    let divisor = php::float_to_int(v);
                    if divisor == 0 {
                        return Err(Error::type_error("Modulo by zero"));
                    }
                    let dividend = match buffer {
                        Num::Int(i) => i,
                        Num::Float(f) => php::float_to_int(f),
                    };
                    buffer = Num::Int(if divisor == -1 { 0 } else { dividend % divisor });
                } else {
                    error = "dividing by zero";
                }
            }
            "*" => buffer = buffer.mul(Num::Float(v)),
            "^" => buffer = Num::Float(buffer.as_f64().powf(v)),
            _ => {}
        }
    }
    number = if main_sign == "-" {
        number.sub(buffer)
    } else {
        number.add(buffer)
    };
    if !error.is_empty() {
        return Ok(Value::String(format!("ERROR: {error}")));
    }
    Ok(number.to_value())
}

/// `MathUtility::calculateWithParentheses()`.
pub fn calculate_with_parentheses(s: &str) -> Result<String, Error> {
    let mut s = s.to_string();
    let mut security = 100;
    loop {
        let open = php::strcspn(&s, b"(");
        let close = php::strcspn(&s, b")");
        if close == s.len() || close < open {
            let value = calculate_with_priority(&s[..close])?;
            return Ok(format!(
                "{}{}",
                value.to_php_string(),
                php::substr(&s, close + 1, None)
            ));
        }
        let inner = calculate_with_parentheses(php::substr(&s, open + 1, None))?;
        s = format!("{}{inner}", &s[..open]);
        security -= 1;
        if security <= 0 || open >= s.len() {
            break;
        }
    }
    Ok(s)
}

/// `GeneralUtility::expandList()`.
pub fn expand_list(list: &str) -> String {
    let mut items = Vec::new();
    for item in list.split(',') {
        let range: Vec<&str> = item.split('-').collect();
        if range.len() > 1 {
            let mut n = Value::from(range[0]);
            let end = Value::from(range[1]);
            let mut brake = 1000;
            while compare_loose(&n, &end) != std::cmp::Ordering::Greater {
                items.push(n.to_php_string());
                n = increment(&n);
                brake -= 1;
                if brake <= 0 {
                    break;
                }
            }
        } else {
            items.push(item.to_string());
        }
    }
    items.join(",")
}

/// `$a <=> $b` for the int and string values `expandList()` compares.
fn compare_loose(a: &Value, b: &Value) -> std::cmp::Ordering {
    match (a, b) {
        (Value::Int(x), Value::String(y)) => match php::numeric_string(y) {
            Some(php::Number::Int(y)) => x.cmp(&y),
            Some(php::Number::Float(y)) => (*x as f64)
                .partial_cmp(&y)
                .unwrap_or(std::cmp::Ordering::Less),
            None => x.to_string().as_str().cmp(y.as_str()),
        },
        (Value::Float(x), Value::String(y)) => match php::numeric_string(y) {
            Some(n) => x
                .partial_cmp(&match n {
                    php::Number::Int(i) => i as f64,
                    php::Number::Float(f) => f,
                })
                .unwrap_or(std::cmp::Ordering::Less),
            None => php::float_to_string(*x).as_str().cmp(y.as_str()),
        },
        _ => php::compare_strings(&a.to_php_string(), &b.to_php_string()),
    }
}

/// `$n++` for a string or number, as far as numeric strings go (Perl increments of
/// alphanumeric strings are handled for the common cases).
fn increment(value: &Value) -> Value {
    match value {
        Value::Int(i) => i
            .checked_add(1)
            .map_or(Value::Float(*i as f64 + 1.0), Value::Int),
        Value::Float(f) => Value::Float(f + 1.0),
        Value::String(s) if s.is_empty() => Value::from("1"),
        Value::String(s) => match php::numeric_string(s) {
            Some(php::Number::Int(i)) => i
                .checked_add(1)
                .map_or(Value::Float(i as f64 + 1.0), Value::Int),
            Some(php::Number::Float(f)) => Value::Float(f + 1.0),
            None => Value::String(perl_increment(s)),
        },
        other => other.clone(),
    }
}

fn perl_increment(s: &str) -> String {
    let mut bytes = s.as_bytes().to_vec();
    let mut i = bytes.len();
    loop {
        if i == 0 {
            let first = bytes[0];
            let prefix = if first.is_ascii_digit() {
                b'1'
            } else if first.is_ascii_uppercase() {
                b'A'
            } else {
                b'a'
            };
            bytes.insert(0, prefix);
            break;
        }
        i -= 1;
        match bytes[i] {
            b'z' => bytes[i] = b'a',
            b'Z' => bytes[i] = b'A',
            b'9' => bytes[i] = b'0',
            c if c.is_ascii_alphanumeric() => {
                bytes[i] = c + 1;
                break;
            }
            _ => break,
        }
    }
    String::from_utf8(bytes).unwrap_or_default()
}

/// `GeneralUtility::quoteJSvalue()`.
pub fn quote_js_value(s: &str) -> String {
    let json = php::json_encode_string_hex(s);
    let b = json.as_bytes();
    let mut out = String::with_capacity(json.len() + 8);
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'"' => out.push('\''),
            b' ' => out.push_str("\\u0020"),
            b'!' => out.push_str("\\u0021"),
            b'\\' => {
                let replacement = match b.get(i + 1) {
                    Some(b'\\') => Some("\\u005C"),
                    Some(b't') => Some("\\u0009"),
                    Some(b'n') => Some("\\u000A"),
                    Some(b'r') => Some("\\u000D"),
                    _ => None,
                };
                match replacement {
                    Some(r) => {
                        out.push_str(r);
                        i += 1;
                    }
                    None => out.push('\\'),
                }
            }
            c => out.push(c as char),
        }
        i += 1;
    }
    out
}

fn is_tag_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\x0B' | b'\x0C' | b'\r')
}

/// `GeneralUtility::split_tag_attributes()`.
pub fn split_tag_attributes(tag: &str) -> Vec<String> {
    let tag = trim(tag);
    let without_name = match tag.strip_prefix('<') {
        Some(rest) => &rest[rest.bytes().position(is_tag_space).unwrap_or(rest.len())..],
        None => tag,
    };
    let mut rest = trim(trim(without_name).trim_end_matches('>')).to_string();
    let mut values = Vec::new();
    while !rest.is_empty() {
        let first = rest.as_bytes()[0];
        if first == b'"' || first == b'\'' {
            let quote = (first as char).to_string();
            let parts: Vec<&str> = rest.splitn(3, &quote).collect();
            values.push(parts.get(1).copied().unwrap_or("").to_string());
            rest = trim(parts.get(2).copied().unwrap_or("")).to_string();
        } else if first == b'=' {
            values.push("=".to_string());
            rest = trim(&rest[1..]).to_string();
        } else {
            let split = rest.bytes().position(|b| is_tag_space(b) || b == b'=');
            let head = &rest[..split.unwrap_or(rest.len())];
            values.push(trim(head).to_string());
            rest = match split {
                Some(at) => trim(&format!("{}{}", &rest[at..at + 1], &rest[at + 1..])).to_string(),
                None => String::new(),
            };
        }
    }
    values
}

/// `GeneralUtility::get_tag_attributes()`.
pub fn get_tag_attributes(tag: &str, decode_entities: bool) -> IndexMap<String, String> {
    let mut attributes = IndexMap::new();
    let mut name = String::new();
    let mut value_mode = false;
    for component in split_tag_attributes(tag) {
        if component == "=" {
            value_mode = true;
            continue;
        }
        if value_mode {
            if !name.is_empty() && name != "0" {
                let value = if decode_entities {
                    php::html::htmlspecialchars_decode_html5(&component)
                } else {
                    component
                };
                attributes.insert(std::mem::take(&mut name), value);
            }
        } else {
            let key: String = component
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | ':' | '-'))
                .collect::<String>()
                .to_ascii_lowercase();
            if Value::from(key.as_str()).truthy() {
                attributes.insert(key.clone(), String::new());
                name = key;
            }
        }
        value_mode = false;
    }
    attributes
}

/// `GeneralUtility::implodeAttributes($attributes, true)`.
pub fn implode_attributes(attributes: &IndexMap<String, String>) -> String {
    let mut safe: IndexMap<String, String> = IndexMap::new();
    for (name, value) in attributes {
        let name = name.to_ascii_lowercase();
        if !safe.contains_key(&name) {
            safe.insert(name, php::html::htmlspecialchars(value, true, true));
        }
    }
    safe.iter()
        .filter(|(_, value)| !value.is_empty())
        .map(|(name, value)| format!("{name}=\"{value}\""))
        .collect::<Vec<_>>()
        .join(" ")
}

/// `StringUtility::multibyteStringPad()`; `pad_type` is "left", "both" or anything else for right.
pub fn multibyte_string_pad(s: &str, length: i64, pad: &str, pad_type: &str) -> String {
    let len = php::mb_strlen(s);
    let pad_len = php::mb_strlen(pad);
    if len >= length || pad_len == 0 {
        return s.to_string();
    }
    let repeat = |n: i64| pad.repeat(n.max(0) as usize);
    match pad_type {
        "left" => format!(
            "{}{}{s}",
            repeat((length - len) / pad_len),
            php::mb_substr(pad, 0, Some((length - len) % pad_len))
        ),
        "both" => {
            let left_count = (length - len) / 2;
            let len = len + left_count;
            let padded = (left_count / pad_len) * pad_len;
            let left = format!(
                "{}{}",
                repeat(left_count / pad_len),
                php::mb_substr(pad, 0, Some(left_count - padded))
            );
            format!(
                "{left}{s}{}{}",
                repeat((length - len) / pad_len),
                php::mb_substr(pad, 0, Some((length - len) % pad_len))
            )
        }
        _ => format!(
            "{s}{}{}",
            repeat((length - len) / pad_len),
            php::mb_substr(pad, 0, Some((length - len) % pad_len))
        ),
    }
}

/// `StringUtility::explodeEscaped()` with a backslash escape.
pub fn explode_escaped(delimiter: &str, subject: &str) -> Vec<String> {
    let placeholder = "\\0\\0\\0_esc";
    subject
        .replace(&format!("\\{delimiter}"), placeholder)
        .split(delimiter)
        .map(|part| part.replace(placeholder, delimiter))
        .collect()
}

/// `ArrayUtility::filterAndSortByNumericKeys()`.
pub fn filter_and_sort_by_numeric_keys(array: &TypoScriptArray, accept_any_keys: bool) -> Vec<i64> {
    let mut keys: Vec<i64> = array
        .keys()
        .filter(|key| accept_any_keys || str_is_integer(key))
        .map(|key| php::string_to_int(key))
        .collect();
    keys.sort_unstable();
    keys.dedup();
    keys
}

/// `array_replace_recursive()` on TypoScript arrays.
pub fn array_replace_recursive(
    base: &TypoScriptArray,
    replacement: &TypoScriptArray,
) -> TypoScriptArray {
    let mut result = base.clone();
    for (key, value) in replacement {
        let merged = match (result.get(key), value) {
            (Some(ArrayValue::Array(base)), ArrayValue::Array(replacement)) => {
                ArrayValue::Array(array_replace_recursive(base, replacement))
            }
            _ => value.clone(),
        };
        result.insert(key.clone(), merged);
    }
    result
}

/// `TypoScriptService::explodeConfigurationForOptionSplit()` for flat configurations;
/// values that are not strings are dropped as upstream does.
pub fn explode_option_split(
    configuration: &[(&str, Option<&str>)],
    split_count: usize,
) -> Vec<IndexMap<String, String>> {
    let mut result = vec![IndexMap::new(); split_count];
    for &(key, value) in configuration {
        let Some(value) = value else {
            continue;
        };
        if key == "noTrimWrap" || (!value.contains("|*|") && !value.contains("||")) {
            for entry in &mut result {
                entry.insert(key.to_string(), value.to_string());
            }
            continue;
        }
        let main: Vec<&str> = value.split("|*|").collect();
        let truthy = |s: &str| Value::from(s).truthy();
        let first: Vec<&str> = if truthy(main[0]) {
            main[0].split("||").collect()
        } else {
            Vec::new()
        };
        let middle: Vec<&str> = match main.get(1) {
            Some(m) if truthy(m) => m.split("||").collect(),
            _ => Vec::new(),
        };
        let last: Vec<&str> = match main.get(2) {
            Some(l) if truthy(l) => l.split("||").collect(),
            _ => Vec::new(),
        };
        let mut current = last.first().copied().unwrap_or("");
        for (index, entry) in result.iter_mut().enumerate() {
            if let Some(item) = first.get(index) {
                current = item;
            } else if !middle.is_empty() {
                current = middle[(index - first.len()) % middle.len()];
            }
            if !last.is_empty() && last.len() >= split_count - index {
                current = last[last.len() - (split_count - index)];
            }
            entry.insert(key.to_string(), trim(current).to_string());
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calculates() {
        assert_eq!(calculate_with_parentheses("1+2*3").unwrap(), "7");
        assert_eq!(calculate_with_parentheses("(1+2)*3").unwrap(), "9");
        assert_eq!(
            calculate_with_parentheses("5/0").unwrap(),
            "ERROR: dividing by zero"
        );
        assert_eq!(calculate_with_parentheses("7%3").unwrap(), "1");
        assert_eq!(calculate_with_parentheses("2^10").unwrap(), "1024");
    }

    #[test]
    fn splits_calc_like_upstream() {
        assert_eq!(
            split_calc("5*0", b"+-*/"),
            vec![("+".to_string(), "5".to_string())]
        );
    }

    #[test]
    fn quotes_js() {
        assert_eq!(
            quote_js_value("a 'b' \"c\" <d> & \\ é\n!"),
            "'a\\u0020\\u0027b\\u0027\\u0020\\u0022c\\u0022\\u0020\\u003Cd\\u003E\\u0020\\u0026\\u0020\\u005C\\u0020\\u00e9\\u000A\\u0021'"
        );
    }

    #[test]
    fn parses_attributes() {
        let attributes =
            get_tag_attributes("<p class=\"a &amp; b\" id='x' data-foo=bar disabled>", true);
        assert_eq!(attributes.get("class").unwrap(), "a & b");
        assert_eq!(attributes.get("id").unwrap(), "x");
        assert_eq!(attributes.get("data-foo").unwrap(), "bar");
        assert_eq!(attributes.get("disabled").unwrap(), "");
    }

    #[test]
    fn option_split() {
        let result = explode_option_split(&[("wrap", Some("a||b|*|c|*|d"))], 5);
        let wraps: Vec<&str> = result.iter().map(|r| r["wrap"].as_str()).collect();
        assert_eq!(wraps, vec!["a", "b", "c", "c", "d"]);
    }
}
