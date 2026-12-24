//! PHP values as YAML files, settings and site configurations produce them, with the
//! `ArrayUtility` helpers and the string and JSON conversions upstream relies on.

use indexmap::IndexMap;
use typo3_core::php::is_int_key;

/// A PHP array key: numeric strings become integers.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Key {
    Int(i64),
    String(String),
}

impl Key {
    /// `(string)$key`.
    pub fn to_php_string(&self) -> String {
        match self {
            Key::Int(int) => int.to_string(),
            Key::String(string) => string.clone(),
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Key::String(string) => Some(string),
            Key::Int(_) => None,
        }
    }
}

impl From<&str> for Key {
    fn from(key: &str) -> Self {
        if is_int_key(key) {
            Key::Int(key.parse().expect("integer key"))
        } else {
            Key::String(key.to_string())
        }
    }
}

impl From<String> for Key {
    fn from(key: String) -> Self {
        Key::from(key.as_str())
    }
}

impl From<i64> for Key {
    fn from(key: i64) -> Self {
        Key::Int(key)
    }
}

/// An ordered PHP array.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Array {
    entries: IndexMap<Key, Value>,
    next_index: i64,
}

impl Array {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn get(&self, key: impl Into<Key>) -> Option<&Value> {
        self.entries.get(&key.into())
    }

    pub fn get_mut(&mut self, key: impl Into<Key>) -> Option<&mut Value> {
        self.entries.get_mut(&key.into())
    }

    pub fn contains_key(&self, key: impl Into<Key>) -> bool {
        self.entries.contains_key(&key.into())
    }

    /// `isset($array[$key])`.
    pub fn isset(&self, key: impl Into<Key>) -> bool {
        self.get(key).is_some_and(|value| !value.is_null())
    }

    /// `$array[$key] = $value`; an existing key keeps its position.
    pub fn insert(&mut self, key: impl Into<Key>, value: Value) {
        let key = key.into();
        if let Key::Int(int) = key
            && int >= self.next_index
        {
            self.next_index = int.saturating_add(1);
        }
        self.entries.insert(key, value);
    }

    /// `$array[] = $value`.
    pub fn push(&mut self, value: Value) {
        let index = self.next_index;
        self.insert(Key::Int(index), value);
    }

    /// `unset($array[$key])`.
    pub fn remove(&mut self, key: impl Into<Key>) -> Option<Value> {
        self.entries.shift_remove(&key.into())
    }

    pub fn iter(&self) -> impl DoubleEndedIterator<Item = (&Key, &Value)> {
        self.entries.iter()
    }

    pub fn keys(&self) -> impl DoubleEndedIterator<Item = &Key> {
        self.entries.keys()
    }

    pub fn values(&self) -> impl DoubleEndedIterator<Item = &Value> {
        self.entries.values()
    }

    /// `array_is_list()`.
    pub fn is_list(&self) -> bool {
        self.entries
            .keys()
            .enumerate()
            .all(|(index, key)| *key == Key::Int(index as i64))
    }

    /// A list from values (`array_values()`).
    pub fn list(values: impl IntoIterator<Item = Value>) -> Self {
        let mut array = Self::new();
        for value in values {
            array.push(value);
        }
        array
    }

    /// `array_values()`.
    pub fn to_list(&self) -> Self {
        Self::list(self.values().cloned())
    }
}

impl FromIterator<(Key, Value)> for Array {
    fn from_iter<T: IntoIterator<Item = (Key, Value)>>(iter: T) -> Self {
        let mut array = Self::new();
        for (key, value) in iter {
            array.insert(key, value);
        }
        array
    }
}

impl IntoIterator for Array {
    type Item = (Key, Value);
    type IntoIter = indexmap::map::IntoIter<Key, Value>;

    fn into_iter(self) -> Self::IntoIter {
        self.entries.into_iter()
    }
}

/// A PHP value.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
    Array(Array),
    /// A `stdClass`, as `Yaml::PARSE_OBJECT_FOR_MAP` and `json_decode()` create them.
    Object(Array),
}

impl Value {
    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::String(string) => Some(string),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&Array> {
        match self {
            Value::Array(array) => Some(array),
            _ => None,
        }
    }

    pub fn as_array_mut(&mut self) -> Option<&mut Array> {
        match self {
            Value::Array(array) => Some(array),
            _ => None,
        }
    }

    /// `$value[$key]` on an array, `None` for anything else.
    pub fn get(&self, key: impl Into<Key>) -> Option<&Value> {
        self.as_array()?.get(key)
    }

    /// `(array)$object` for objects, the value itself otherwise.
    pub fn object_to_array(self) -> Value {
        match self {
            Value::Object(array) => Value::Array(array),
            value => value,
        }
    }

    /// `gettype()`.
    pub fn gettype(&self) -> &'static str {
        match self {
            Value::Null => "NULL",
            Value::Bool(_) => "boolean",
            Value::Int(_) => "integer",
            Value::Float(_) => "double",
            Value::String(_) => "string",
            Value::Array(_) => "array",
            Value::Object(_) => "object",
        }
    }

    /// PHP truthiness (`empty()` negated).
    pub fn truthy(&self) -> bool {
        match self {
            Value::Null => false,
            Value::Bool(bool) => *bool,
            Value::Int(int) => *int != 0,
            Value::Float(float) => *float != 0.0,
            Value::String(string) => !string.is_empty() && string != "0",
            Value::Array(array) => !array.is_empty(),
            Value::Object(_) => true,
        }
    }

    pub fn is_scalar(&self) -> bool {
        matches!(
            self,
            Value::Bool(_) | Value::Int(_) | Value::Float(_) | Value::String(_)
        )
    }

    /// `(string)$value`; arrays give "Array" as PHP does with a warning.
    pub fn to_php_string(&self) -> String {
        match self {
            Value::Null => String::new(),
            Value::Bool(true) => "1".to_string(),
            Value::Bool(false) => String::new(),
            Value::Int(int) => int.to_string(),
            Value::Float(float) => float_to_string(*float),
            Value::String(string) => string.clone(),
            Value::Array(_) => "Array".to_string(),
            Value::Object(_) => "Object".to_string(),
        }
    }

    /// `(int)$value`.
    pub fn to_int(&self) -> i64 {
        match self {
            Value::Null => 0,
            Value::Bool(bool) => i64::from(*bool),
            Value::Int(int) => *int,
            Value::Float(float) => float_to_int(*float),
            Value::String(string) => string_to_int(string),
            Value::Array(array) => i64::from(!array.is_empty()),
            Value::Object(_) => 1,
        }
    }

    /// `(float)$value` for scalars.
    pub fn to_float(&self) -> f64 {
        match self {
            Value::Int(int) => *int as f64,
            Value::Float(float) => *float,
            Value::String(string) => string_to_float(string),
            value => value.to_int() as f64,
        }
    }
}

impl From<&str> for Value {
    fn from(value: &str) -> Self {
        Value::String(value.to_string())
    }
}

impl From<String> for Value {
    fn from(value: String) -> Self {
        Value::String(value)
    }
}

impl From<Array> for Value {
    fn from(value: Array) -> Self {
        Value::Array(value)
    }
}

/// `(int)$float`: truncation, 0 for values outside the integer range.
pub fn float_to_int(float: f64) -> i64 {
    if !float.is_finite() || !(-9.223_372_036_854_776e18..9.223_372_036_854_776e18).contains(&float)
    {
        return 0;
    }
    float as i64
}

/// The leading numeric part of a string as `strtod()` reads it, with its length.
fn leading_number(s: &str) -> (&str, bool) {
    let bytes = s.as_bytes();
    let mut start = 0;
    while start < bytes.len()
        && matches!(
            bytes[start],
            b' ' | b'\t' | b'\n' | b'\r' | b'\x0B' | b'\x0C'
        )
    {
        start += 1;
    }
    let mut end = start;
    if end < bytes.len() && matches!(bytes[end], b'+' | b'-') {
        end += 1;
    }
    let digits_start = end;
    while end < bytes.len() && bytes[end].is_ascii_digit() {
        end += 1;
    }
    let mut is_float = false;
    let mut digits = end - digits_start;
    if end < bytes.len() && bytes[end] == b'.' {
        let fraction_start = end + 1;
        let mut fraction_end = fraction_start;
        while fraction_end < bytes.len() && bytes[fraction_end].is_ascii_digit() {
            fraction_end += 1;
        }
        if digits > 0 || fraction_end > fraction_start {
            digits += fraction_end - fraction_start;
            end = fraction_end;
            is_float = true;
        }
    }
    if digits == 0 {
        return ("", false);
    }
    if end < bytes.len() && matches!(bytes[end], b'e' | b'E') {
        let mut exponent = end + 1;
        if exponent < bytes.len() && matches!(bytes[exponent], b'+' | b'-') {
            exponent += 1;
        }
        let exponent_digits = exponent;
        while exponent < bytes.len() && bytes[exponent].is_ascii_digit() {
            exponent += 1;
        }
        if exponent > exponent_digits {
            end = exponent;
            is_float = true;
        }
    }
    (&s[start..end], is_float)
}

/// `(int)$string`.
pub fn string_to_int(s: &str) -> i64 {
    let (number, is_float) = leading_number(s);
    if number.is_empty() {
        return 0;
    }
    if is_float {
        return float_to_int(number.parse().unwrap_or(0.0));
    }
    number.parse::<i64>().unwrap_or_else(|_| {
        if number.starts_with('-') {
            i64::MIN
        } else {
            i64::MAX
        }
    })
}

/// `(float)$string`.
pub fn string_to_float(s: &str) -> f64 {
    let (number, _) = leading_number(s);
    number.parse().unwrap_or(0.0)
}

/// Significant digits and decimal point position as `zend_dtoa()` returns them:
/// `precision` digits (mode 2) or the shortest round-trip representation (mode 0).
fn dtoa(value: f64, precision: Option<usize>) -> (String, i32) {
    let formatted = match precision {
        Some(precision) => format!("{:.*e}", precision - 1, value.abs()),
        None => format!("{:e}", value.abs()),
    };
    let (mantissa, exponent) = formatted.split_once('e').expect("exponent");
    let mut digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    while digits.len() > 1 && digits.ends_with('0') {
        digits.pop();
    }
    if digits == "0" {
        return (digits, 1);
    }
    (digits, exponent.parse::<i32>().expect("exponent") + 1)
}

/// `zend_gcvt()`.
fn gcvt(value: f64, precision: Option<usize>, exponent_char: char) -> String {
    if value.is_nan() {
        return "NAN".to_string();
    }
    if value.is_infinite() {
        return if value < 0.0 { "-INF" } else { "INF" }.to_string();
    }
    let ndigit = precision.unwrap_or(17) as i32;
    let (digits, decpt) = dtoa(value, precision);
    let mut out = String::new();
    if value.is_sign_negative() {
        out.push('-');
    }
    if if decpt < 0 {
        decpt < -3
    } else {
        decpt > ndigit
    } {
        let exponent = decpt - 1;
        out.push_str(&digits[..1]);
        out.push('.');
        out.push_str(if digits.len() == 1 { "0" } else { &digits[1..] });
        out.push(exponent_char);
        out.push(if exponent < 0 { '-' } else { '+' });
        out.push_str(&exponent.abs().to_string());
    } else if decpt < 0 {
        out.push_str("0.");
        out.push_str(&"0".repeat(decpt.unsigned_abs() as usize));
        out.push_str(&digits);
    } else {
        let decpt = decpt as usize;
        if digits.len() <= decpt {
            out.push_str(&digits);
            out.push_str(&"0".repeat(decpt - digits.len()));
        } else {
            out.push_str(if decpt == 0 { "0" } else { &digits[..decpt] });
            out.push('.');
            out.push_str(&digits[decpt..]);
        }
    }
    out
}

/// `(string)$float` with the default `precision` of 14.
pub fn float_to_string(value: f64) -> String {
    gcvt(value, Some(14), 'E')
}

/// `var_export($float, true)` with the default `serialize_precision` of -1.
pub fn float_export(value: f64) -> String {
    let mut out = gcvt(value, None, 'E');
    if value.is_finite() && !out.contains(['.', 'e', 'E']) {
        out.push_str(".0");
    }
    out
}

/// `json_encode()` with default flags; `None` where PHP returns false.
pub fn json_encode(value: &Value) -> Option<String> {
    let mut out = String::new();
    json_encode_into(value, &mut out).then_some(out)
}

fn json_encode_into(value: &Value, out: &mut String) -> bool {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(bool) => out.push_str(if *bool { "true" } else { "false" }),
        Value::Int(int) => out.push_str(&int.to_string()),
        Value::Float(float) => {
            if !float.is_finite() {
                return false;
            }
            out.push_str(&gcvt(*float, None, 'e'));
        }
        Value::String(string) => json_encode_string(string, out),
        Value::Array(array) if array.is_list() => {
            out.push('[');
            for (index, value) in array.values().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                if !json_encode_into(value, out) {
                    return false;
                }
            }
            out.push(']');
        }
        Value::Array(array) | Value::Object(array) => {
            out.push('{');
            for (index, (key, value)) in array.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                json_encode_string(&key.to_php_string(), out);
                out.push(':');
                if !json_encode_into(value, out) {
                    return false;
                }
            }
            out.push('}');
        }
    }
    true
}

fn json_encode_string(string: &str, out: &mut String) {
    out.push('"');
    for c in string.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '/' => out.push_str("\\/"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || (c as u32) > 0x7f => {
                let mut units = [0u16; 2];
                for unit in c.encode_utf16(&mut units) {
                    out.push_str(&format!("\\u{unit:04x}"));
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// `json_decode($json, false, $depth)`; `None` on errors (`JSON_THROW_ON_ERROR`). A container
/// nested N levels deep needs a depth above N.
pub fn json_decode(json: &str, depth: usize) -> Option<Value> {
    fn convert(value: serde_json::Value, depth: usize, max: usize) -> Option<Value> {
        Some(match value {
            serde_json::Value::Null => Value::Null,
            serde_json::Value::Bool(bool) => Value::Bool(bool),
            serde_json::Value::Number(number) => match number.as_i64() {
                Some(int) => Value::Int(int),
                None => Value::Float(number.as_f64()?),
            },
            serde_json::Value::String(string) => Value::String(string),
            serde_json::Value::Array(items) => {
                if depth + 1 >= max {
                    return None;
                }
                let items: Option<Vec<Value>> = items
                    .into_iter()
                    .map(|item| convert(item, depth + 1, max))
                    .collect();
                Value::Array(Array::list(items?))
            }
            serde_json::Value::Object(entries) => {
                if depth + 1 >= max {
                    return None;
                }
                let mut array = Array::new();
                for (key, value) in entries {
                    array.insert(Key::String(key), convert(value, depth + 1, max)?);
                }
                Value::Object(array)
            }
        })
    }
    convert(serde_json::from_str(json).ok()?, 0, depth)
}

/// `ArrayUtility::replaceAndAppendScalarValuesRecursive()`.
pub fn replace_and_append_scalar_values_recursive(array1: &Array, array2: &Array) -> Array {
    if array1.is_list() {
        return array_merge(array1, array2);
    }
    let mut result = array1.clone();
    let mut rest = array2.clone();
    for (key, value) in array1.iter() {
        if array2.isset(key.clone()) {
            let other = &array2.entries[key];
            let replaced = match (value, other) {
                (Value::Array(value), Value::Array(other)) => {
                    Value::Array(replace_and_append_scalar_values_recursive(value, other))
                }
                _ => other.clone(),
            };
            result.insert(key.clone(), replaced);
            rest.remove(key.clone());
        }
    }
    for (key, value) in rest {
        result.insert(key, value);
    }
    result
}

/// `array_merge()`: integer keys are renumbered, string keys overwrite.
pub fn array_merge(array1: &Array, array2: &Array) -> Array {
    let mut result = Array::new();
    for (key, value) in array1.iter().chain(array2.iter()) {
        match key {
            Key::Int(_) => result.push(value.clone()),
            Key::String(_) => result.insert(key.clone(), value.clone()),
        }
    }
    result
}

/// `addcslashes($key, '.')`.
fn escape_dots(key: &str) -> String {
    key.replace('.', "\\.")
}

/// `ArrayUtility::flattenPlain()`.
pub fn flatten_plain(array: &Array) -> Array {
    fn flatten(array: &Array, prefix: &str) -> Array {
        let mut parts = Vec::new();
        for (key, value) in array.iter() {
            let key = escape_dots(&key.to_php_string());
            match value {
                Value::Array(nested) => parts.push(flatten(nested, &format!("{prefix}{key}."))),
                value => parts.push(Array::from_iter([(
                    Key::from(format!("{prefix}{key}")),
                    value.clone(),
                )])),
            }
        }
        parts
            .iter()
            .fold(Array::new(), |merged, part| array_merge(&merged, part))
    }
    flatten(array, "")
}

/// `str_getcsv($path, $delimiter, '"', '\\')` as the path functions of `ArrayUtility` use it.
pub fn path_segments(path: &str, delimiter: char) -> Vec<String> {
    let chars: Vec<char> = path.chars().collect();
    let mut segments = Vec::new();
    let mut index = 0;
    loop {
        let mut segment = String::new();
        let mut look = index;
        while look < chars.len() && chars[look] != delimiter && chars[look].is_whitespace() {
            look += 1;
        }
        if look < chars.len() && chars[look] == '"' {
            index = look + 1;
            while index < chars.len() {
                match chars[index] {
                    '"' if chars.get(index + 1) == Some(&'"') => {
                        segment.push('"');
                        index += 2;
                    }
                    '"' => {
                        index += 1;
                        break;
                    }
                    '\\' if index + 1 < chars.len() => {
                        segment.push('\\');
                        segment.push(chars[index + 1]);
                        index += 2;
                    }
                    c => {
                        segment.push(c);
                        index += 1;
                    }
                }
            }
        }
        while index < chars.len() && chars[index] != delimiter {
            segment.push(chars[index]);
            index += 1;
        }
        segments.push(segment);
        if index >= chars.len() {
            return segments;
        }
        index += 1;
    }
}

/// `ArrayUtility::setValueByPath()`; the path must not be empty or contain empty segments.
pub fn set_value_by_path(array: &mut Array, path: &str, value: Value, delimiter: char) {
    fn set(pointer: &mut Value, segments: &[String], value: Value) {
        let Some((segment, rest)) = segments.split_first() else {
            *pointer = value;
            return;
        };
        if !matches!(pointer, Value::Array(_)) {
            *pointer = Value::Array(Array::new());
        }
        let array = pointer.as_array_mut().expect("array");
        if !array.contains_key(segment.as_str()) {
            array.insert(segment.as_str(), Value::Array(Array::new()));
        }
        set(
            array.get_mut(segment.as_str()).expect("segment"),
            rest,
            value,
        );
    }
    let mut root = Value::Array(std::mem::take(array));
    set(&mut root, &path_segments(path, delimiter), value);
    if let Value::Array(root) = root {
        *array = root;
    }
}

/// `ArrayUtility::getValueByPath()`; `None` where upstream throws `MissingArrayPathException`.
pub fn get_value_by_path<'a>(array: &'a Array, path: &str, delimiter: char) -> Option<&'a Value> {
    let mut segments = path_segments(path, delimiter).into_iter();
    let first = segments.next()?;
    let mut value = array.get(first.as_str())?;
    for segment in segments {
        value = value.as_array()?.get(segment.as_str())?;
    }
    Some(value)
}

/// `ArrayUtility::removeByPath()` for a valid path.
pub fn remove_by_path(array: &mut Array, path: &str, delimiter: char) {
    let segments = path_segments(path, delimiter);
    let mut pointer = array;
    for (index, segment) in segments.iter().enumerate() {
        if index + 1 == segments.len() {
            pointer.remove(segment.as_str());
            return;
        }
        match pointer.get_mut(segment.as_str()) {
            Some(Value::Array(nested)) => pointer = nested,
            _ => return,
        }
    }
}

/// `===`: arrays are identical with the same pairs in the same order.
pub fn identical(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len()
                && a.iter()
                    .zip(b.iter())
                    .all(|((a_key, a), (b_key, b))| a_key == b_key && identical(a, b))
        }
        _ => a == b,
    }
}

/// `ArrayUtility::mergeRecursiveWithOverrule()`: `__UNSET` removes, an array is only replaced
/// by the entries of another one.
pub fn merge_recursive_with_overrule(original: &mut Array, overrule: &Array) {
    for (key, value) in overrule.iter() {
        if value.as_str() == Some("__UNSET") {
            original.remove(key.clone());
            continue;
        }
        match (original.get_mut(key.clone()), value) {
            (Some(Value::Array(original)), Value::Array(value)) => {
                merge_recursive_with_overrule(original, value);
            }
            (Some(Value::Array(_)), _) => {}
            _ => original.insert(key.clone(), value.clone()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floats_convert_like_php() {
        assert_eq!(float_to_string(0.1 + 0.2), "0.3");
        assert_eq!(float_to_string(1e15), "1.0E+15");
        assert_eq!(float_to_string(1e14), "1.0E+14");
        assert_eq!(float_to_string(123456789012345.0), "1.2345678901234E+14");
        assert_eq!(float_to_string(0.0001), "0.0001");
        assert_eq!(float_to_string(0.00001), "1.0E-5");
        assert_eq!(float_to_string(-0.0), "-0");
        assert_eq!(float_to_string(3.5), "3.5");
        assert_eq!(float_export(1.0), "1.0");
        assert_eq!(float_export(0.1 + 0.2), "0.30000000000000004");
        assert_eq!(float_export(1e15), "1000000000000000.0");
        assert_eq!(float_export(1e17), "1.0E+17");
        assert_eq!(float_export(-0.0), "-0.0");
        assert_eq!(json_encode(&Value::Float(1.0)).unwrap(), "1");
        assert_eq!(json_encode(&Value::Float(1e100)).unwrap(), "1.0e+100");
    }

    #[test]
    fn strings_convert_like_php() {
        assert_eq!(string_to_int(" 12abc"), 12);
        assert_eq!(string_to_int("1e3"), 1000);
        assert_eq!(string_to_float("1.5e1x"), 15.0);
        assert_eq!(string_to_float(".5"), 0.5);
        assert_eq!(string_to_int("abc"), 0);
    }

    #[test]
    fn json_encode_escapes_like_php() {
        let value = Value::String("a/b \"ü\" –\u{1F600}".into());
        let expected = [
            "\"a\\/b \\\"",
            "\\u00fc",
            "\\\" ",
            "\\u2013",
            "\\ud83d\\ude00",
            "\"",
        ]
        .concat();
        assert_eq!(json_encode(&value).unwrap(), expected);
    }

    #[test]
    fn path_segments_follow_str_getcsv() {
        assert_eq!(path_segments("foo.bar", '.'), ["foo", "bar"]);
        assert_eq!(
            path_segments(r#"foo."bar.baz".x"#, '.'),
            ["foo", "bar.baz", "x"]
        );
        assert_eq!(path_segments(r"a\.b", '.'), [r"a\", "b"]);
    }
}
