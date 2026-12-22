//! PHP and `GeneralUtility` functions of the backend helpers.

use typo3_php::{Array, Key, Value};

pub use typo3_authentication::php::{path, to_int, to_string};

/// A JSON value (TCA snapshot) as PHP value: objects become arrays with PHP key normalization.
pub fn json_to_php(json: &serde_json::Value) -> Value {
    match json {
        serde_json::Value::Null => Value::Null,
        serde_json::Value::Bool(b) => Value::Bool(*b),
        serde_json::Value::Number(n) => match n.as_i64() {
            Some(i) => Value::Int(i),
            None => Value::Float(n.as_f64().unwrap_or(0.0)),
        },
        serde_json::Value::String(s) => Value::from(s.as_str()),
        serde_json::Value::Array(items) => {
            let mut array = Array::new();
            for item in items {
                array.push(json_to_php(item));
            }
            Value::Array(array)
        }
        serde_json::Value::Object(object) => {
            let mut array = Array::new();
            for (key, value) in object {
                array.insert(Key::from_bytes(key.as_bytes()), json_to_php(value));
            }
            Value::Array(array)
        }
    }
}

/// `GeneralUtility::trimExplode()`.
pub fn trim_explode(delimiter: &str, s: &str, remove_empty: bool) -> Vec<String> {
    s.split(delimiter)
        .map(|part| {
            part.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B'])
                .to_string()
        })
        .filter(|part| !remove_empty || !part.is_empty())
        .collect()
}

/// `GeneralUtility::intExplode()` with `$removeEmptyValues`.
pub fn int_explode(s: &str, remove_empty: bool) -> Vec<i64> {
    s.split(',')
        .filter(|part| !remove_empty || !part.is_empty())
        .map(|part| to_int(&Value::from(part)))
        .collect()
}

/// `GeneralUtility::inList()`.
pub fn in_list(list: &str, item: &str) -> bool {
    !item.contains(',') && format!(",{list},").contains(&format!(",{item},"))
}

/// `htmlspecialchars()` with `ENT_QUOTES | ENT_SUBSTITUTE | ENT_HTML401`, double encoding.
pub fn htmlspecialchars(text: &str) -> String {
    typo3_authentication::php::htmlspecialchars(text)
}

/// `htmlspecialchars($text, ENT_QUOTES, 'UTF-8', false)`: existing entities are kept.
pub fn htmlspecialchars_keep_entities(text: &str) -> String {
    let flags = typo3_php::string::ENT_QUOTES;
    String::from_utf8_lossy(&typo3_php::string::htmlspecialchars(
        text.as_bytes(),
        flags,
        b"UTF-8",
        false,
        &mut typo3_php::Warnings(&mut Vec::new()),
    ))
    .into_owned()
}

/// `strip_tags()`.
pub fn strip_tags(text: &str) -> String {
    String::from_utf8_lossy(&typo3_php::string::strip_tags(text.as_bytes(), None)).into_owned()
}

/// `nl2br()`.
pub fn nl2br(text: &str) -> String {
    String::from_utf8_lossy(&typo3_php::string::nl2br(text.as_bytes())).into_owned()
}

/// `GeneralUtility::fixed_lgd_cs()` with its default append string `...`.
pub fn fixed_lgd_cs(text: &str, chars: i64) -> String {
    let length = typo3_php::string::mb_strlen(text.as_bytes()) as i64;
    if chars == 0 || length <= chars.abs() {
        return text.to_string();
    }
    if chars > 0 {
        let cropped = typo3_php::string::mb_substr(text.as_bytes(), 0, Some(chars as usize));
        format!("{}...", String::from_utf8_lossy(&cropped))
    } else {
        let start = (length + chars).max(0) as usize;
        let cropped = typo3_php::string::mb_substr(text.as_bytes(), start, None);
        format!("...{}", String::from_utf8_lossy(&cropped))
    }
}

/// `GeneralUtility::implodeAttributes($attributes, true)`: lower case names (the first of
/// duplicates wins), escaped values, empty values left out.
pub fn implode_attributes(attributes: &[(String, String)]) -> String {
    let mut seen: Vec<String> = Vec::new();
    let mut list = Vec::new();
    for (name, value) in attributes {
        let name = name.to_lowercase();
        if seen.contains(&name) {
            continue;
        }
        seen.push(name.clone());
        if !value.is_empty() {
            list.push(format!("{name}=\"{}\"", htmlspecialchars(value)));
        }
    }
    list.join(" ")
}

/// `sprintf()` with string arguments.
pub fn sprintf(format: &str, arguments: &[&str]) -> String {
    let values: Vec<Value> = arguments
        .iter()
        .map(|argument| Value::from(*argument))
        .collect();
    typo3_php::format::sprintf(
        format.as_bytes(),
        &values,
        typo3_php::format::FormatArguments::Variadic,
        &mut typo3_php::Warnings(&mut Vec::new()),
    )
    .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
    .unwrap_or_default()
}

/// `MathUtility::canBeInterpretedAsInteger()`.
pub fn can_be_interpreted_as_integer(value: &Value) -> bool {
    match value {
        Value::Int(_) => true,
        Value::String(s) => {
            typo3_authentication::php::can_be_interpreted_as_integer(&String::from_utf8_lossy(s))
        }
        Value::Float(f) => {
            f.fract() == 0.0 && to_int(value).to_string() == typo3_php::php::float_to_string(*f)
        }
        _ => false,
    }
}

/// `$array[$key] ?? null` with a string key.
pub fn get<'a>(array: &'a Array, key: &str) -> Option<&'a Value> {
    array
        .get(&Key::from_bytes(key.as_bytes()))
        .filter(|value| !value.is_null())
}

/// `(string)($array[$key] ?? '')`.
pub fn get_string(array: &Array, key: &str) -> String {
    get(array, key).map(to_string).unwrap_or_default()
}

/// `(int)($array[$key] ?? 0)`.
pub fn get_int(array: &Array, key: &str) -> i64 {
    get(array, key).map(to_int).unwrap_or(0)
}

/// `GeneralUtility::removeDotsFromTS()`.
pub fn remove_dots_from_ts(array: &Array) -> Array {
    let mut out = Array::new();
    for (key, value) in array.iter() {
        match value {
            Value::Array(inner) => {
                let name = match key {
                    Key::String(s) => String::from_utf8_lossy(s).trim_end_matches('.').to_string(),
                    Key::Int(i) => i.to_string(),
                };
                out.insert(
                    Key::from_bytes(name.as_bytes()),
                    Value::Array(remove_dots_from_ts(inner)),
                );
            }
            _ => {
                out.insert(key.clone(), value.clone());
            }
        }
    }
    out
}
