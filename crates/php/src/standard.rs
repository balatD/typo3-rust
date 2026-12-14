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

/// `pathinfo($path)` on a POSIX system: `dirname` is missing for an empty path, `extension`
/// without a dot in the base name.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PathInfo {
    pub dirname: Option<String>,
    pub basename: String,
    pub extension: Option<String>,
    pub filename: String,
}

/// `pathinfo($path)`.
pub fn pathinfo(path: &str) -> PathInfo {
    let dirname = dirname(path);
    let basename = basename(path).to_string();
    let dot = basename.rfind('.');
    PathInfo {
        dirname: (!dirname.is_empty()).then(|| dirname.to_string()),
        extension: dot.map(|position| basename[position + 1..].to_string()),
        filename: basename[..dot.unwrap_or(basename.len())].to_string(),
        basename,
    }
}

/// `strnatcmp()` and `strnatcasecmp()` (`strnatcmp_ex()`): runs of digits compare by value,
/// leading zeros are skipped once at the start, whitespace is skipped.
pub fn strnatcmp_ex(a: &[u8], b: &[u8], case_insensitive: bool) -> i32 {
    if a.is_empty() || b.is_empty() {
        return match a.len().cmp(&b.len()) {
            std::cmp::Ordering::Equal => 0,
            std::cmp::Ordering::Greater => 1,
            std::cmp::Ordering::Less => -1,
        };
    }
    // C strings: reading at the end yields the terminating NUL
    let at = |s: &[u8], i: usize| s.get(i).copied().unwrap_or(0);
    let is_space = |c: u8| matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0B | 0x0C);
    let (mut ap, mut bp) = (0usize, 0usize);
    let mut leading = true;
    loop {
        let mut ca = at(a, ap);
        let mut cb = at(b, bp);
        while leading && ca == b'0' && ap + 1 < a.len() && at(a, ap + 1).is_ascii_digit() {
            ap += 1;
            ca = at(a, ap);
        }
        while leading && cb == b'0' && bp + 1 < b.len() && at(b, bp + 1).is_ascii_digit() {
            bp += 1;
            cb = at(b, bp);
        }
        leading = false;
        while is_space(ca) {
            ap += 1;
            ca = at(a, ap);
        }
        while is_space(cb) {
            bp += 1;
            cb = at(b, bp);
        }
        if ca.is_ascii_digit() && cb.is_ascii_digit() {
            let fractional = ca == b'0' || cb == b'0';
            let result = if fractional {
                natural_compare_left(a, &mut ap, b, &mut bp)
            } else {
                natural_compare_right(a, &mut ap, b, &mut bp)
            };
            if result != 0 {
                return result;
            } else if ap == a.len() && bp == b.len() {
                return 0;
            } else if ap == a.len() {
                return -1;
            } else if bp == b.len() {
                return 1;
            }
            ca = at(a, ap);
            cb = at(b, bp);
        }
        if case_insensitive {
            ca = ca.to_ascii_uppercase();
            cb = cb.to_ascii_uppercase();
        }
        if ca < cb {
            return -1;
        } else if ca > cb {
            return 1;
        }
        ap += 1;
        bp += 1;
        if ap >= a.len() && bp >= b.len() {
            return 0;
        } else if ap >= a.len() {
            return -1;
        } else if bp >= b.len() {
            return 1;
        }
    }
}

fn natural_compare_right(a: &[u8], ap: &mut usize, b: &[u8], bp: &mut usize) -> i32 {
    let mut bias = 0;
    loop {
        let a_digit = *ap < a.len() && a[*ap].is_ascii_digit();
        let b_digit = *bp < b.len() && b[*bp].is_ascii_digit();
        if !a_digit && !b_digit {
            return bias;
        } else if !a_digit {
            return -1;
        } else if !b_digit {
            return 1;
        } else if a[*ap] < b[*bp] {
            if bias == 0 {
                bias = -1;
            }
        } else if a[*ap] > b[*bp] && bias == 0 {
            bias = 1;
        }
        *ap += 1;
        *bp += 1;
    }
}

fn natural_compare_left(a: &[u8], ap: &mut usize, b: &[u8], bp: &mut usize) -> i32 {
    loop {
        let a_digit = *ap < a.len() && a[*ap].is_ascii_digit();
        let b_digit = *bp < b.len() && b[*bp].is_ascii_digit();
        if !a_digit && !b_digit {
            return 0;
        } else if !a_digit {
            return -1;
        } else if !b_digit {
            return 1;
        } else if a[*ap] < b[*bp] {
            return -1;
        } else if a[*ap] > b[*bp] {
            return 1;
        }
        *ap += 1;
        *bp += 1;
    }
}

/// `strnatcasecmp($a, $b)`.
pub fn strnatcasecmp(a: &[u8], b: &[u8]) -> i32 {
    strnatcmp_ex(a, b, true)
}

/// `str_getcsv($string, $separator, $enclosure, $escape)` (`php_fgetcsv()` without a stream):
/// enclosed fields keep escaped enclosures as written and may span lines; an empty string is
/// one empty field (PHP returns `[null]`).
pub fn str_getcsv(input: &[u8], delimiter: u8, enclosure: u8, escape: Option<u8>) -> Vec<Vec<u8>> {
    let mut limit = input.len();
    while limit > 0 && matches!(input[limit - 1], b'\r' | b'\n') {
        limit -= 1;
    }
    let line_end = &input[limit..];
    let is_space = |c: u8| matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0B | 0x0C);
    let mut fields = Vec::new();
    let mut position = 0usize;
    loop {
        let mut field = Vec::new();
        let more;
        if position < limit {
            let mut probe = position;
            while probe < limit && input[probe] != delimiter && is_space(input[probe]) {
                probe += 1;
            }
            if probe < limit && input[probe] == enclosure {
                position = probe;
            }
        }
        if position < limit && input[position] == enclosure {
            position += 1;
            let mut hunk = position;
            let mut state = 0;
            loop {
                if position >= limit {
                    match state {
                        2 => {
                            field.extend_from_slice(&input[hunk..position - 1]);
                            hunk = position;
                        }
                        _ => {
                            field.extend_from_slice(&input[hunk..position]);
                            hunk = position;
                            field.extend_from_slice(line_end);
                        }
                    }
                    break;
                }
                match state {
                    1 => {
                        position += 1;
                        state = 0;
                    }
                    2 => {
                        if input[position] != enclosure {
                            field.extend_from_slice(&input[hunk..position - 1]);
                            hunk = position;
                            break;
                        }
                        field.extend_from_slice(&input[hunk..position]);
                        position += 1;
                        hunk = position;
                        state = 0;
                    }
                    _ => {
                        if input[position] == enclosure {
                            state = 2;
                        } else if escape == Some(input[position]) {
                            state = 1;
                        }
                        position += 1;
                    }
                }
            }
            while position < limit && input[position] != delimiter {
                position += 1;
            }
            field.extend_from_slice(&input[hunk..position]);
            more = position < limit;
            if more {
                position += 1;
            }
        } else {
            let hunk = position;
            while position < limit && input[position] != delimiter {
                position += 1;
            }
            field.extend_from_slice(&input[hunk..position]);
            while matches!(field.last(), Some(b'\r' | b'\n')) {
                field.pop();
            }
            more = position < limit;
            if more {
                position += 1;
            }
        }
        fields.push(field);
        if !more {
            break;
        }
    }
    fields
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_and_csv_functions_match_php() {
        assert_eq!(
            pathinfo("/a/b.c.txt"),
            PathInfo {
                dirname: Some("/a".into()),
                basename: "b.c.txt".into(),
                extension: Some("txt".into()),
                filename: "b.c".into()
            }
        );
        assert_eq!(pathinfo("a").dirname.as_deref(), Some("."));
        assert_eq!(pathinfo("a").extension, None);
        assert_eq!(pathinfo("").dirname, None);
        assert_eq!(strnatcasecmp(b"file2", b"file10"), -1);
        assert_eq!(strnatcasecmp(b"File", b"file"), 0);
        assert_eq!(strnatcasecmp(b"a", b""), 1);
        let csv = |s: &str| -> Vec<String> {
            str_getcsv(s.as_bytes(), b' ', b'"', Some(b'\\'))
                .into_iter()
                .map(|f| String::from_utf8(f).unwrap())
                .collect()
        };
        assert_eq!(csv("foo bar"), vec!["foo", "bar"]);
        assert_eq!(csv("\"foo bar\" baz"), vec!["foo bar", "baz"]);
        assert_eq!(csv("a \"b\"\"c\""), vec!["a", "b\"c"]);
        assert_eq!(csv("a "), vec!["a", ""]);
    }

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
