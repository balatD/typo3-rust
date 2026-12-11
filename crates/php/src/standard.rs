//! More `ext/standard` functions of PHP 8.3: `substr()`, `basename()`, `dirname()` and the
//! array functions `array` does not have yet.

use crate::{Array, Key, Value};

/// `substr($string, $offset, $length)`.
pub fn substr(s: &[u8], offset: i64, length: Option<i64>) -> &[u8] {
    let len = s.len() as i64;
    if offset > len {
        return &[];
    }
    let start = if offset < 0 {
        (len + offset).max(0)
    } else {
        offset
    };
    let available = len - start;
    let take = match length {
        None => available,
        Some(l) if l < 0 => (available + l).max(0),
        Some(l) => l.min(available),
    };
    &s[start as usize..(start + take) as usize]
}

/// `basename($path)` on a POSIX system with an ASCII-compatible locale.
pub fn basename(path: &str) -> &str {
    let trimmed = path.trim_end_matches('/');
    match trimmed.rfind('/') {
        Some(position) => &trimmed[position + 1..],
        None => trimmed,
    }
}

/// `dirname($path)` on a POSIX system.
pub fn dirname(path: &str) -> &str {
    if path.is_empty() {
        return "";
    }
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return "/";
    }
    let Some(position) = trimmed.rfind('/') else {
        return ".";
    };
    let parent = trimmed[..position].trim_end_matches('/');
    if parent.is_empty() { "/" } else { parent }
}

/// `hexdec($hex_string)` (`_php_math_basetozval()`): invalid characters are skipped (PHP
/// deprecates them), the result turns into a float once it exceeds `PHP_INT_MAX`.
pub fn hexdec(s: &[u8]) -> Value {
    let cutoff = i64::MAX / 16;
    let cutlim = i64::MAX % 16;
    let mut num: i64 = 0;
    let mut fnum: f64 = 0.0;
    let mut float = false;
    for &c in s {
        let Some(digit) = char::from(c).to_digit(16) else {
            continue;
        };
        let digit = i64::from(digit);
        if !float {
            if num < cutoff || (num == cutoff && digit <= cutlim) {
                num = num * 16 + digit;
                continue;
            }
            fnum = num as f64;
            float = true;
        }
        fnum = fnum * 16.0 + digit as f64;
    }
    if float {
        Value::Float(fnum)
    } else {
        Value::Int(num)
    }
}

/// `array_is_list($array)`.
pub fn array_is_list(array: &Array) -> bool {
    array
        .iter()
        .enumerate()
        .all(|(i, (key, _))| *key == Key::Int(i as i64))
}

/// `array_replace_recursive($array, $replacements)`.
pub fn array_replace_recursive(array: &Array, replacements: &Array) -> Array {
    let mut result = array.clone();
    for (key, value) in replacements.iter() {
        let merged = match (value, result.get(key)) {
            (Value::Array(replacement), Some(Value::Array(existing))) => {
                Value::Array(array_replace_recursive(existing, replacement))
            }
            _ => value.clone(),
        };
        result.insert(key.clone(), merged);
    }
    result
}

/// `array_unique($array)` (`SORT_STRING`) for arrays of strings and integers: the first
/// occurrence of each value keeps its key.
pub fn array_unique(array: &Array) -> Array {
    fn string(value: &Value) -> Option<Vec<u8>> {
        match value {
            Value::String(s) => Some(s.clone()),
            Value::Int(i) => Some(i.to_string().into_bytes()),
            _ => None,
        }
    }
    let mut seen: Vec<Vec<u8>> = Vec::new();
    let mut result = Array::new();
    for (key, value) in array.iter() {
        if let Some(s) = string(value) {
            if seen.contains(&s) {
                continue;
            }
            seen.push(s);
        }
        result.insert(key.clone(), value.clone());
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn substr_matches_php() {
        assert_eq!(substr(b"1[0]", 2, Some(-1)), b"0");
        assert_eq!(substr(b"abc", 1, Some(-1)), b"b");
        assert_eq!(substr(b"x", 1, Some(-1)), b"");
        assert_eq!(substr(b"abc", 5, None), b"");
        assert_eq!(substr(b"abc", -5, Some(2)), b"ab");
        assert_eq!(substr(b"abc", 0, Some(0)), b"");
    }

    #[test]
    fn path_functions_match_php() {
        assert_eq!(basename("a/b/"), "b");
        assert_eq!(basename("/"), "");
        assert_eq!(basename("file.xlf"), "file.xlf");
        assert_eq!(dirname("file.xlf"), ".");
        assert_eq!(dirname("/a"), "/");
        assert_eq!(dirname("a//b/"), "a");
        assert_eq!(dirname("///"), "/");
        assert_eq!(dirname(""), "");
    }

    #[test]
    fn array_functions_match_php() {
        assert!(array_is_list(&[Value::Int(1)].into_iter().collect()));

        let nested = |v: i64| -> Array {
            [(
                "n",
                Value::Array([("a", Value::Int(v))].into_iter().collect()),
            )]
            .into_iter()
            .collect()
        };
        let replaced = array_replace_recursive(&nested(1), &nested(2));
        let Some(Value::Array(inner)) = replaced.get(&Key::from("n")) else {
            panic!()
        };
        assert!(matches!(inner.get(&Key::from("a")), Some(Value::Int(2))));

        let unique = array_unique(
            &[
                Value::String(b"a".to_vec()),
                Value::String(b"a".to_vec()),
                Value::Int(1),
            ]
            .into_iter()
            .collect(),
        );
        let keys: Vec<Key> = unique.iter().map(|(k, _)| k.clone()).collect();
        assert_eq!(keys, vec![Key::Int(0), Key::Int(2)]);
    }
}
