//! PHP string semantics the upstream implementation relies on.

use std::cmp::Ordering;

fn is_trim_char(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\0' | '\x0B')
}

/// `trim()` with PHP's default character list, which differs from Rust's Unicode whitespace.
pub fn trim(s: &str) -> &str {
    s.trim_matches(is_trim_char)
}

pub fn ltrim(s: &str) -> &str {
    s.trim_start_matches(is_trim_char)
}

pub fn rtrim(s: &str) -> &str {
    s.trim_end_matches(is_trim_char)
}

/// `dirname()`: trailing slashes are ignored, a path without slash yields ".".
pub fn dirname(path: &str) -> String {
    if path.is_empty() {
        return String::new();
    }
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return "/".to_string();
    }
    match trimmed.rfind('/') {
        None => ".".to_string(),
        Some(index) => match trimmed[..index].trim_end_matches('/') {
            "" => "/".to_string(),
            directory => directory.to_string(),
        },
    }
}

/// `basename()`.
pub fn basename(path: &str) -> &str {
    let trimmed = path.trim_end_matches('/');
    match trimmed.rfind('/') {
        Some(index) => &trimmed[index + 1..],
        None => trimmed,
    }
}

/// Whether PHP turns this string array key into an integer key.
pub fn is_int_key(key: &str) -> bool {
    let digits = key.strip_prefix('-').unwrap_or(key);
    let canonical = !digits.is_empty()
        && digits.bytes().all(|b| b.is_ascii_digit())
        && (digits == "0" && key == "0" || !digits.starts_with('0'));
    canonical && key.parse::<i64>().is_ok()
}

/// PHP `empty()` of a nullable string.
pub fn empty(value: Option<&str>) -> bool {
    !truthy(value)
}

/// `mb_substr($s, $chars)`.
pub fn skip_chars(s: &str, chars: usize) -> &str {
    match s.char_indices().nth(chars) {
        Some((index, _)) => &s[index..],
        None => "",
    }
}

/// `GeneralUtility::trimExplode()` without a limit.
pub fn trim_explode<'a>(delimiter: &str, s: &'a str, remove_empty: bool) -> Vec<&'a str> {
    s.split(delimiter)
        .filter(|item| !remove_empty || !trim(item).is_empty())
        .map(trim)
        .collect()
}

/// `GeneralUtility::trimExplode()` with a positive limit: the rest folds into the last item.
pub fn trim_explode_limit(delimiter: &str, s: &str, remove_empty: bool, limit: usize) -> Vec<String> {
    let mut parts: Vec<String> = s
        .split(delimiter)
        .filter(|item| !remove_empty || !trim(item).is_empty())
        .map(str::to_string)
        .collect();
    if parts.len() > limit {
        let tail = parts.split_off(limit - 1).join(delimiter);
        parts.push(tail);
    }
    parts.into_iter().map(|part| trim(&part).to_string()).collect()
}

/// `str_replace()`; an empty search string leaves the subject untouched in PHP.
pub fn str_replace(search: &str, replace: &str, subject: &str) -> String {
    if search.is_empty() {
        return subject.to_string();
    }
    subject.replace(search, replace)
}

/// PHP truthiness of a nullable string: null, "" and "0" are false.
pub fn truthy(value: Option<&str>) -> bool {
    matches!(value, Some(v) if !v.is_empty() && v != "0")
}

/// The value of a PHP 8 numeric string, `None` if `is_numeric()` would be false.
pub fn numeric(s: &str) -> Option<f64> {
    let t = s.trim_matches(|c| matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0B' | '\x0C'));
    let b = t.as_bytes();
    let digits_from = |mut i: usize| {
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        i
    };
    let mut i = 0;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    let integer_end = digits_from(i);
    let mut digits = integer_end - i;
    i = integer_end;
    if i < b.len() && b[i] == b'.' {
        let fraction_end = digits_from(i + 1);
        digits += fraction_end - i - 1;
        i = fraction_end;
    }
    if digits == 0 {
        return None;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        let mut j = i + 1;
        if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
            j += 1;
        }
        let exponent_end = digits_from(j);
        if exponent_end > j {
            i = exponent_end;
        }
    }
    if i != b.len() {
        return None;
    }
    t.parse().ok()
}

/// String comparison of `sort()` with `SORT_REGULAR`: numeric strings compare as numbers.
pub fn compare_regular(a: &str, b: &str) -> Ordering {
    if let (Some(x), Some(y)) = (numeric(a), numeric(b)) {
        if let (Ok(x), Ok(y)) = (a.trim().parse::<i64>(), b.trim().parse::<i64>()) {
            return x.cmp(&y);
        }
        return x.partial_cmp(&y).unwrap_or(Ordering::Equal);
    }
    a.cmp(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numeric_follows_php_is_numeric() {
        for yes in [
            "1", "-2", "+3", "1.5", ".5", "5.", "1e3", "1E-3", " 7", "7 ",
        ] {
            assert!(numeric(yes).is_some(), "{yes}");
        }
        for no in [
            "", ".", "-", "1e", "e3", "0x1A", "inf", "NaN", "1 2", "- 1", "1,5",
        ] {
            assert!(numeric(no).is_none(), "{no}");
        }
    }

    #[test]
    fn compare_regular_mixes_numeric_and_string_order() {
        assert_eq!(compare_regular("10", "9"), Ordering::Greater);
        assert_eq!(compare_regular("10", "a"), Ordering::Less);
        assert_eq!(compare_regular("1.0", "1"), Ordering::Equal);
    }
}
