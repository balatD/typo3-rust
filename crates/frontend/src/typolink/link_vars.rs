//! `LinkVarsCalculator`: `config.linkVars`, the arguments of the request every page link keeps.

use typo3_core::php::{trim, trim_explode};
use typo3_php::compare::compare;
use typo3_php::{Value as PhpValue, Warnings};
use typo3_site::{Array, Value};

use crate::php::preg::{Regex, group};
use crate::utility::can_be_interpreted_as_integer;

/// `getAllowedLinkVarsFromRequest()`.
pub(crate) fn allowed_link_vars(
    setting: &str,
    query: &Array,
    backend_user_logged_in: bool,
) -> String {
    let mut setting = setting.to_string();
    if backend_user_logged_in {
        let preview = matches!(
            query.get("ADMCMD_prev"),
            Some(Value::String(command)) if command == "LIVE" || command == "IGNORE"
        );
        let given = |name: &str| query.get(name).is_some_and(Value::truthy);
        for (name, keep) in [
            ("ADMCMD_prev", preview),
            ("ADMCMD_simUser", given("ADMCMD_simUser")),
            ("ADMCMD_simTime", given("ADMCMD_simTime")),
        ] {
            if keep {
                setting = format!("{setting},{name}")
                    .trim_start_matches(',')
                    .to_string();
            }
        }
    }
    if setting.is_empty() || setting == "0" {
        return String::new();
    }
    let with_test = Regex::new("/^(.*)\\((.+)\\)$/").expect("valid pattern");
    let mut result = String::new();
    for link_var in split_link_vars(&setting) {
        let (name, test) = match with_test.captures(link_var.as_bytes()) {
            Ok(Some(captures)) => {
                let part = |index: usize| {
                    trim(&String::from_utf8_lossy(group(
                        link_var.as_bytes(),
                        &captures,
                        index,
                    )))
                    .to_string()
                };
                (part(1), part(2))
            }
            _ => (link_var, String::new()),
        };
        let keys: Vec<&str> = name.split('|').collect();
        let mut value = query
            .get(trim(keys[0]))
            .filter(|value| !value.is_null())
            .cloned();
        for key in &keys[1..] {
            value = value.and_then(|value| offset(&value, trim(key)));
        }
        let Some(value) = value else {
            continue;
        };
        let parameter: String = keys[0].to_string()
            + &keys[1..]
                .iter()
                .map(|key| format!("[{key}]"))
                .collect::<String>();
        if let Value::Array(_) = value {
            if test.is_empty() || test == "array" {
                let mut parameters = Array::new();
                parameters.insert(parameter.as_str(), value);
                let encoded = typo3_routing::php::http_build_query(&parameters);
                if !encoded.is_empty() {
                    result.push_str(&format!("&{encoded}"));
                }
            }
            continue;
        }
        let encoded = crate::php::rawurlencode(&value.to_php_string());
        if test.is_empty() || is_allowed(&encoded, &test) {
            result.push_str(&format!("&{parameter}={encoded}"));
        }
    }
    result
}

/// `$value[$key]` if it is set: an array element or a character of a string.
fn offset(value: &Value, key: &str) -> Option<Value> {
    match value {
        Value::Array(array) => array.get(key).filter(|value| !value.is_null()).cloned(),
        Value::String(string) if can_be_interpreted_as_integer(&crate::Value::from(key)) => {
            let index = crate::php::string_to_int(key);
            let length = string.len() as i64;
            let index = if index < 0 { index + length } else { index };
            let byte = *string.as_bytes().get(usize::try_from(index).ok()?)?;
            Some(Value::String(String::from_utf8_lossy(&[byte]).into_owned()))
        }
        _ => None,
    }
}

/// `splitLinkVarsString()`: split by commas outside of balanced parentheses.
fn split_link_vars(setting: &str) -> Vec<String> {
    const COMMA: &str = "###KASPER###";
    let mut protected = String::new();
    let mut rest = setting;
    while let Some(start) = rest.find('(') {
        protected.push_str(&rest[..start]);
        let mut depth = 0;
        let end = rest[start..].char_indices().find_map(|(index, character)| {
            match character {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
            (depth == 0).then_some(start + index + 1)
        });
        match end {
            Some(end) => {
                protected.push_str(&rest[start..end].replace(',', COMMA));
                rest = &rest[end..];
            }
            None => {
                protected.push('(');
                rest = &rest[start + 1..];
            }
        }
    }
    protected.push_str(rest);
    trim_explode(",", &protected, false)
        .into_iter()
        .map(|link_var| link_var.replace(COMMA, ","))
        .collect()
}

/// `isAllowedLinkVarValue()`.
fn is_allowed(haystack: &str, value: &str) -> bool {
    let is_integer = || can_be_interpreted_as_integer(&crate::Value::from(haystack));
    if value == "int" || value == "integer" {
        return is_integer();
    }
    let is_regex = Regex::new("/^\\/.+\\/[imsxeADSUXu]*$/").expect("valid pattern");
    if is_regex.is_match(value) {
        return Regex::new(value).is_some_and(|regex| regex.is_match(haystack));
    }
    if value.contains('-') {
        let mut range = value.split('-');
        let mut bound = || PhpValue::from(range.next().unwrap_or_default());
        let (from, to) = (bound(), bound());
        let given = PhpValue::from(haystack);
        let mut warnings = Vec::new();
        let mut warnings = Warnings(&mut warnings);
        return is_integer()
            && compare(&from, &given, &mut warnings) <= 0
            && compare(&to, &given, &mut warnings) >= 0;
    }
    if value.contains('|') {
        return format!("|{value}|").contains(&format!("|{}|", haystack.replace(' ', "")));
    }
    value == haystack
}
