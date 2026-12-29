//! Functions of PHP whose result depends on nothing but their arguments. Arguments of other types
//! than usual are not understood.

use std::collections::HashSet;

use typo3_php::datetime::{DateTime, TimeZone};

use crate::array::{merge, replace_recursive};
use crate::{Array, Value};

use super::value::{as_key, is_identical, key_value};

/// The largest result.
const SIZE: usize = 1024 * 1024;

pub const NAMES: [&str; 37] = [
    "trim",
    "ltrim",
    "rtrim",
    "implode",
    "explode",
    "sprintf",
    "str_replace",
    "str_repeat",
    "strtolower",
    "strtoupper",
    "ucfirst",
    "lcfirst",
    "substr",
    "array_merge",
    "array_replace",
    "array_replace_recursive",
    "array_keys",
    "array_values",
    "array_fill_keys",
    "array_combine",
    "array_flip",
    "count",
    "str_contains",
    "str_starts_with",
    "str_ends_with",
    "in_array",
    "array_key_exists",
    "version_compare",
    "array_diff",
    "array_unique",
    "strlen",
    "strpos",
    "is_string",
    "is_int",
    "is_scalar",
    "gmmktime",
    "gmdate",
];

/// Static methods of `GeneralUtility`, `None` for others and arguments that are not understood.
pub fn utility(name: &str, arguments: &[Value]) -> Option<Value> {
    match (name, arguments) {
        ("trimExplode", [Value::String(separator), Value::String(string), rest @ ..])
            if !separator.is_empty() =>
        {
            let removes_empty = match rest {
                [] => false,
                [Value::Bool(removes_empty)] => *removes_empty,
                _ => return None,
            };
            let is_trimmed = |c: char| " \n\r\t\u{b}\0".contains(c);
            let parts = string.split(separator.as_str());
            let parts = parts.map(|part| part.trim_matches(is_trimmed));
            let parts = parts.filter(|part| !removes_empty || !part.is_empty());
            Some(Array::list(parts.map(Value::from)).into())
        }
        (
            "underscoredToUpperCamelCase" | "underscoredToLowerCamelCase",
            [Value::String(string)],
        ) => {
            let words = string.split('_').enumerate().map(|(index, word)| {
                let word = word.to_ascii_lowercase();
                match index == 0 && name.contains("Lower") {
                    true => word,
                    false => first_letter(&word, str::make_ascii_uppercase),
                }
            });
            Some(Value::String(words.collect()))
        }
        _ => None,
    }
}

fn first_letter(text: &str, change: impl Fn(&mut str)) -> String {
    let mut text = text.to_string();
    if let Some(first) = text.get_mut(..1) {
        change(first);
    }
    text
}

/// The numbers for `mktime()` of a date, for which `strtotime()` needs neither the present nor names,
/// and whether it is in UTC.
pub fn absolute_date(text: &str) -> Option<([i64; 6], bool)> {
    let (text, is_utc) = match text.strip_suffix(" UTC").or(text.strip_suffix('Z')) {
        Some(text) => (text, true),
        None => (text, false),
    };
    let (date, time) = match text.split_once([' ', 'T']) {
        Some((date, time)) => (date, time),
        None => (text, "00:00"),
    };
    let numbers = |text: &str, separator: char, widths: &[usize]| -> Option<Vec<i64>> {
        let parts: Vec<&str> = text.split(separator).collect();
        let is_known = parts.len() <= widths.len()
            && parts.iter().zip(widths).all(|(part, width)| {
                part.len() == *width && part.bytes().all(|byte| byte.is_ascii_digit())
            });
        is_known.then(|| parts.iter().filter_map(|part| part.parse().ok()).collect())
    };
    let [year, month, day] = numbers(date, '-', &[4, 2, 2])?.try_into().ok()?;
    let mut time = numbers(time, ':', &[2, 2, 2])?;
    if time.len() < 2 {
        return None;
    }
    time.resize(3, 0);
    let is_valid = (101..=9999).contains(&year)
        && (1..=12).contains(&month)
        && (1..=28).contains(&day)
        && time[0] < 24
        && time[1] < 60
        && time[2] < 60;
    is_valid.then_some(([time[0], time[1], time[2], month, day, year], is_utc))
}

/// The arguments of `mktime()`; without all six it takes parts of the present.
pub fn date_numbers(arguments: &[Value]) -> Option<[i64; 6]> {
    let numbers = arguments.iter().map(|argument| match argument {
        Value::Int(number) if number.abs() < 1_000_000 => Some(*number),
        _ => None,
    });
    numbers.collect::<Option<Vec<_>>>()?.try_into().ok()
}

/// `None` when the arguments are not understood.
pub fn call(name: &str, arguments: &[Value]) -> Option<Value> {
    let text = |result: String| (result.len() <= SIZE).then_some(Value::String(result));
    match (name, arguments) {
        ("trim" | "ltrim" | "rtrim", [Value::String(string), characters @ ..]) => {
            let characters = match characters {
                [] => " \n\r\t\u{b}\0",
                [Value::String(characters)] if !characters.contains("..") => characters,
                _ => return None,
            };
            let is_trimmed = |c: char| characters.contains(c);
            // Trimming bytes of other characters would be possible in PHP
            if !characters.is_ascii() {
                return None;
            }
            let string = match name {
                "ltrim" => string.trim_start_matches(is_trimmed),
                "rtrim" => string.trim_end_matches(is_trimmed),
                _ => string.trim_matches(is_trimmed),
            };
            text(string.to_string())
        }
        ("implode", [Value::String(separator), Value::Array(parts)]) => {
            let is_plain = |part: &Value| matches!(part, Value::String(_) | Value::Int(_));
            if !parts.values().all(is_plain) || separator.len() * parts.len() > SIZE {
                return None;
            }
            let parts: Vec<String> = parts.values().map(Value::to_php_string).collect();
            text(parts.join(separator))
        }
        ("explode", [Value::String(separator), Value::String(string)]) if !separator.is_empty() => {
            let parts = string.split(separator.as_str()).map(Value::from);
            Some(Array::list(parts).into())
        }
        ("sprintf", [Value::String(format), values @ ..]) => text(sprintf(format, values)?),
        ("str_replace", [search, replacement, Value::String(subject)]) => {
            let pairs: Vec<(&str, &str)> = match (search, replacement) {
                (Value::String(search), Value::String(replacement)) => {
                    vec![(search, replacement)]
                }
                (Value::Array(search), Value::String(replacement)) => {
                    let search = search.values().map(Value::as_str);
                    search
                        .map(|search| Some((search?, replacement.as_str())))
                        .collect::<Option<_>>()?
                }
                (Value::Array(search), Value::Array(replacement))
                    if search.len() == replacement.len() =>
                {
                    let pairs = search.values().zip(replacement.values());
                    pairs
                        .map(|(search, replacement)| {
                            Some((search.as_str()?, replacement.as_str()?))
                        })
                        .collect::<Option<_>>()?
                }
                _ => return None,
            };
            let mut subject = subject.clone();
            for (search, replacement) in pairs {
                if search.is_empty() {
                    continue;
                }
                let count = subject.matches(search).count();
                if subject.len() + count * replacement.len() > SIZE {
                    return None;
                }
                subject = subject.replace(search, replacement);
            }
            text(subject)
        }
        ("str_repeat", [Value::String(string), Value::Int(count)]) => {
            let count = usize::try_from(*count).ok()?;
            if string.len().checked_mul(count)? > SIZE {
                return None;
            }
            text(string.repeat(count))
        }
        ("strtolower", [Value::String(string)]) => text(string.to_ascii_lowercase()),
        ("strtoupper", [Value::String(string)]) => text(string.to_ascii_uppercase()),
        ("ucfirst", [Value::String(string)]) => {
            text(first_letter(string, str::make_ascii_uppercase))
        }
        ("lcfirst", [Value::String(string)]) => {
            text(first_letter(string, str::make_ascii_lowercase))
        }
        ("substr", [Value::String(string), Value::Int(offset), length @ ..]) => {
            let size = string.len() as i64;
            let start = if *offset < 0 { size + offset } else { *offset };
            let start = start.clamp(0, size);
            let end = match length {
                [] | [Value::Null] => size,
                [Value::Int(length)] if *length < 0 => size + length,
                [Value::Int(length)] => start.saturating_add(*length),
                _ => return None,
            };
            let end = end.clamp(start, size);
            text(string.get(start as usize..end as usize)?.to_string())
        }
        ("array_merge", arrays) => {
            let mut result = Array::new();
            for array in arrays {
                result = merge(&result, array.as_array()?);
            }
            Some(result.into())
        }
        ("array_replace" | "array_replace_recursive", [first, others @ ..]) => {
            let mut result = first.as_array()?.clone();
            for array in others {
                let array = array.as_array()?;
                if name == "array_replace_recursive" {
                    replace_recursive(&mut result, array);
                    continue;
                }
                for (key, value) in array.iter() {
                    result.insert(key.clone(), value.clone());
                }
            }
            Some(result.into())
        }
        ("array_keys", [Value::Array(array)]) => {
            Some(Array::list(array.keys().cloned().map(key_value)).into())
        }
        ("array_values", [Value::Array(array)]) => Some(array.to_list().into()),
        ("array_fill_keys", [Value::Array(keys), value]) => {
            let entries = keys.values().map(|key| Some((as_key(key)?, value.clone())));
            Some(Value::Array(entries.collect::<Option<_>>()?))
        }
        ("array_combine", [Value::Array(keys), Value::Array(values)])
            if keys.len() == values.len() =>
        {
            let entries = keys.values().zip(values.values());
            let entries = entries.map(|(key, value)| Some((as_key(key)?, value.clone())));
            Some(Value::Array(entries.collect::<Option<_>>()?))
        }
        ("array_flip", [Value::Array(array)]) => {
            let entries = array.iter();
            let entries =
                entries.map(|(key, value)| Some((as_key(value)?, key_value(key.clone()))));
            Some(Value::Array(entries.collect::<Option<_>>()?))
        }
        ("array_diff", [Value::Array(array), others @ ..]) => {
            let is_plain = |value: &Value| matches!(value, Value::String(_) | Value::Int(_));
            let others = others.iter().map(Value::as_array);
            let others = others.collect::<Option<Vec<_>>>()?;
            let mut all = others.iter().flat_map(|array| array.values());
            if !array.values().all(is_plain) || !all.all(is_plain) {
                return None;
            }
            let others = others.iter().flat_map(|array| array.values());
            let others: HashSet<String> = others.map(Value::to_php_string).collect();
            let rest = array.iter();
            let rest = rest.filter(|(_, value)| !others.contains(&value.to_php_string()));
            let rest: Array = rest
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect();
            Some(rest.into())
        }
        ("array_unique", [Value::Array(array)]) => {
            let is_plain = |value: &Value| matches!(value, Value::String(_) | Value::Int(_));
            if !array.values().all(is_plain) {
                return None;
            }
            let mut seen = HashSet::new();
            let first = array.iter();
            let first = first.filter(|(_, value)| seen.insert(value.to_php_string()));
            let first: Array = first
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect();
            Some(first.into())
        }
        ("strlen", [Value::String(string)]) => Some(Value::Int(string.len() as i64)),
        ("strpos", [Value::String(string), Value::String(part)]) => {
            Some(match string.find(part.as_str()) {
                Some(position) => Value::Int(position as i64),
                None => Value::Bool(false),
            })
        }
        ("is_string", [value]) => Some(Value::Bool(matches!(value, Value::String(_)))),
        ("is_int", [value]) => Some(Value::Bool(matches!(value, Value::Int(_)))),
        ("is_scalar", [value]) => Some(Value::Bool(value.is_scalar())),
        ("gmmktime", numbers) => Some(Value::Int(TimeZone::Utc.mktime(date_numbers(numbers)?))),
        ("gmdate", [Value::String(format), Value::Int(time)]) => {
            let date = DateTime::new(*time, TimeZone::Utc).format(format.as_bytes());
            text(String::from_utf8(date).ok()?)
        }
        ("count", [Value::Array(array)]) => Some(Value::Int(array.len() as i64)),
        ("str_contains", [Value::String(text), Value::String(part)]) => {
            Some(Value::Bool(text.contains(part)))
        }
        ("str_starts_with", [Value::String(text), Value::String(part)]) => {
            Some(Value::Bool(text.starts_with(part)))
        }
        ("str_ends_with", [Value::String(text), Value::String(part)]) => {
            Some(Value::Bool(text.ends_with(part)))
        }
        ("in_array", [value, Value::Array(array), Value::Bool(true)]) => Some(Value::Bool(
            array.values().any(|other| is_identical(value, other)),
        )),
        ("array_key_exists", [key, Value::Array(array)]) => {
            Some(Value::Bool(array.contains_key(as_key(key)?)))
        }
        ("version_compare", [Value::String(a), Value::String(b), Value::String(operator)]) => {
            let order = version(a)?.cmp(&version(b)?);
            Some(Value::Bool(match operator.as_str() {
                "<" | "lt" => order.is_lt(),
                "<=" | "le" => order.is_le(),
                ">" | "gt" => order.is_gt(),
                ">=" | "ge" => order.is_ge(),
                "==" | "eq" => order.is_eq(),
                "!=" | "<>" | "ne" => order.is_ne(),
                _ => return None,
            }))
        }
        _ => None,
    }
}

/// The numbers of a version, `None` for one with other parts such as "-dev".
fn version(version: &str) -> Option<Vec<u32>> {
    let parts = version.split('.');
    parts
        .map(|part| {
            let is_number = part.bytes().all(|byte| byte.is_ascii_digit());
            part.parse().ok().filter(|_| is_number)
        })
        .collect()
}

/// `VersionNumberUtility::convertVersionNumberToInteger()`
pub fn version_number(text: &str) -> Option<Value> {
    match version(text)?.as_slice() {
        [major, minor, patch] if *minor < 1000 && *patch < 1000 => Some(Value::Int(
            i64::from(*major) * 1_000_000 + i64::from(*minor) * 1000 + i64::from(*patch),
        )),
        _ => None,
    }
}

/// `%s`, `%d` and `%05d`, also with the number of the argument (`%1$s`).
fn sprintf(format: &str, values: &[Value]) -> Option<String> {
    let mut result = String::new();
    let mut parts = format.split('%');
    result.push_str(parts.next()?);
    let mut next = 0;
    while let Some(mut part) = parts.next() {
        if part.is_empty() {
            // `%%`
            result.push('%');
            result.push_str(parts.next()?);
            continue;
        }
        let digits = |part: &str| part.bytes().take_while(u8::is_ascii_digit).count();
        let mut position = next;
        if part[digits(part)..].starts_with('$') {
            let number: usize = part[..digits(part)].parse().ok()?;
            position = number.checked_sub(1)?;
            part = &part[digits(part) + 1..];
        } else {
            next += 1;
        }
        let has_zeros = part.starts_with('0');
        let width: usize = match &part[..digits(part)] {
            "" => 0,
            width => width.parse().ok().filter(|width| *width <= 100)?,
        };
        part = &part[digits(part)..];
        let value = match (part.chars().next()?, values.get(position)?) {
            ('s', value @ (Value::String(_) | Value::Int(_))) if width == 0 => {
                value.to_php_string()
            }
            ('d', Value::Int(value)) if *value >= 0 && has_zeros => format!("{value:0width$}"),
            ('d', Value::Int(value)) => format!("{value:width$}"),
            _ => return None,
        };
        result.push_str(&value);
        result.push_str(&part[1..]);
        if result.len() > SIZE {
            return None;
        }
    }
    Some(result)
}
