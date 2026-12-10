//! The TYPO3 utilities the condition functions use: `GeneralUtility::cmpIP()`,
//! `VersionNumberUtility::convertVersionNumberToInteger()`,
//! `StringUtility::searchStringWildcard()` and `ArrayUtility::getValueByPath()`.
//!
//! `cmpIP()` duplicates the one in `typo3-frontend` (which compares IPv6 addresses
//! semantically instead of by their normalized strings); both belong in a shared crate.

use std::net::{Ipv4Addr, Ipv6Addr};

use typo3_php::standard::substr;
use typo3_php::string::trim;
use typo3_php::{Array, Key, Value, Warnings, operators, pcre};

fn to_int(s: &[u8]) -> i64 {
    operators::to_int(&Value::String(s.to_vec()), &mut Warnings(&mut Vec::new()))
}

fn split(s: &[u8], separator: u8) -> Vec<&[u8]> {
    s.split(|&c| c == separator).collect()
}

/// `GeneralUtility::trimExplode($separator, $string, true)`.
fn trim_explode(separator: u8, s: &[u8]) -> Vec<&[u8]> {
    split(s, separator)
        .into_iter()
        .map(trim)
        .filter(|part| !part.is_empty())
        .collect()
}

/// `str_pad(decbin($value), $length, '0', STR_PAD_LEFT)`.
fn padded_binary(value: u64, length: usize) -> Vec<u8> {
    format!("{value:0length$b}").into_bytes()
}

/// `GeneralUtility::validIPv6()`.
fn valid_ipv6(ip: &[u8]) -> bool {
    std::str::from_utf8(ip).is_ok_and(|ip| ip.parse::<Ipv6Addr>().is_ok())
}

/// `inet_pton()` of an IPv6 address, empty for `false`.
fn inet_pton6(ip: &[u8]) -> Vec<u8> {
    std::str::from_utf8(ip)
        .ok()
        .and_then(|ip| ip.parse::<Ipv6Addr>().ok())
        .map(|ip| ip.octets().to_vec())
        .unwrap_or_default()
}

/// `(int)ip2long($ip)`.
fn ip2long(ip: &[u8]) -> u64 {
    std::str::from_utf8(ip)
        .ok()
        .and_then(|ip| ip.parse::<Ipv4Addr>().ok())
        .map_or(0, |ip| u64::from(u32::from(ip)))
}

/// `GeneralUtility::cmpIP()`: whether `base_ip` matches the comma-separated `list`.
pub fn cmp_ip(base_ip: &[u8], list: &[u8]) -> bool {
    let list = trim(list);
    if list.is_empty() {
        return false;
    }
    if list == b"*" {
        return true;
    }
    if base_ip.contains(&b':') && valid_ipv6(base_ip) {
        return cmp_ipv6(base_ip, list);
    }
    cmp_ipv4(base_ip, list)
}

/// A test entry split into address and `/mask` (`None` is PHP's `false`).
fn address_and_mask(test: &[u8]) -> (&[u8], Option<&[u8]>) {
    match split(test, b'/').as_slice() {
        [address, mask] => (address, Some(mask)),
        _ => (test, None),
    }
}

fn cmp_ipv4(base_ip: &[u8], list: &[u8]) -> bool {
    let request_parts = split(base_ip, b'.');
    if request_parts.len() != 4 {
        return false;
    }
    for test in trim_explode(b',', list) {
        let (test, mask) = address_and_mask(test);
        let mask = mask.map_or(0, to_int);
        let matches = if mask != 0 {
            let network = padded_binary(ip2long(test), 32);
            let ip = padded_binary(ip2long(base_ip), 32);
            substr(&network, 0, Some(mask)) == substr(&ip, 0, Some(mask))
        } else {
            split(test, b'.').iter().enumerate().all(|(index, part)| {
                let part = trim(part);
                part == b"*"
                    || request_parts
                        .get(index)
                        .is_some_and(|request| *request == part)
            })
        };
        if matches {
            return true;
        }
    }
    false
}

fn cmp_ipv6(base_ip: &[u8], list: &[u8]) -> bool {
    let base_ip = normalize_ipv6(base_ip);
    let mut success = false;
    for test in trim_explode(b',', list) {
        let (test, mask) = address_and_mask(test);
        if valid_ipv6(test) {
            let test = normalize_ipv6(test);
            let mask_int = match mask.map_or(0, to_int) {
                0 => 128,
                mask => mask,
            };
            if mask == Some(b"0") {
                success = true;
            } else if mask_int == 128 {
                success = test == base_ip;
            } else {
                let test_binary = inet_pton6(&test);
                let base_binary = inet_pton6(&base_ip);
                success = true;
                let modulo = mask_int % 8;
                // `(int)($maskInt / 8)` divides as float and truncates towards zero.
                let full = mask_int / 8;
                let prefix = substr(&base_binary, 0, Some(full));
                if !test_binary.starts_with(prefix) {
                    success = false;
                } else if modulo > 0 {
                    let last_bits = |binary: &[u8]| {
                        let byte = substr(binary, full, Some(1)).first().copied().unwrap_or(0);
                        padded_binary(u64::from(byte), 8)
                    };
                    let length = modulo as usize;
                    if last_bits(&test_binary)[..length] != last_bits(&base_binary)[..length] {
                        success = false;
                    }
                }
            }
        }
        if success {
            return true;
        }
    }
    false
}

/// `GeneralUtility::normalizeIPv6()`.
pub fn normalize_ipv6(address: &[u8]) -> Vec<u8> {
    let address = address.to_ascii_lowercase();
    if address.len() == 39 {
        return address;
    }
    let chunks: Vec<&[u8]> = match address.windows(2).position(|pair| pair == b"::") {
        Some(position) if !address[position + 2..].windows(2).any(|pair| pair == b"::") => {
            vec![&address[..position], &address[position + 2..]]
        }
        _ => vec![&address[..]],
    };
    let stage_one = if let [left_chunk, right_chunk] = chunks.as_slice() {
        let left_parts = split(left_chunk, b':');
        let mut left = left_parts.len();
        let right = split(right_chunk, b':').len();
        if left == 1 && left_parts[0].is_empty() {
            left = 0;
        }
        let hidden = 8i64 - (left + right) as i64;
        let hidden_part = b"0000:".repeat(hidden.max(0) as usize);
        if left == 0 {
            [hidden_part.as_slice(), right_chunk].concat()
        } else {
            [*left_chunk, b":", &hidden_part, right_chunk].concat()
        }
    } else {
        address.clone()
    };
    let mut normalized = Vec::new();
    for (index, block) in split(&stage_one, b':').into_iter().enumerate() {
        normalized.extend(std::iter::repeat_n(
            b'0',
            4usize.saturating_sub(block.len()),
        ));
        normalized.extend_from_slice(block);
        if index < 7 {
            normalized.push(b':');
        }
    }
    normalized
}

/// `VersionNumberUtility::convertVersionNumberToInteger()`.
pub fn convert_version_number_to_integer(version_number: &[u8]) -> i64 {
    let parts = split(version_number, b'.');
    let mut version = parts[0].to_vec();
    for i in 1..3 {
        match parts.get(i) {
            Some(part) if !part.is_empty() && *part != b"0" => {
                let number = to_int(part).to_string();
                version.extend(std::iter::repeat_n(
                    b'0',
                    3usize.saturating_sub(number.len()),
                ));
                version.extend_from_slice(number.as_bytes());
            }
            _ => version.extend_from_slice(b"000"),
        }
    }
    to_int(&version)
}

/// `StringUtility::searchStringWildcard()`: `*` and `?` wildcards, or a regex in "/…/".
pub fn search_string_wildcard(haystack: &[u8], needle: &[u8]) -> bool {
    if haystack == needle {
        return true;
    }
    if needle.is_empty() || needle == b"0" {
        return false;
    }
    let is_regex = matches!(pcre::preg_match(br"/^\/.+\/$/", needle), Ok(Some(_)));
    let regex = if is_regex {
        needle.to_vec()
    } else {
        let needle = typo3_php::string::str_replace(
            &[b"*".to_vec(), b"?".to_vec()],
            &[b"%%%MANY%%%".to_vec(), b"%%%ONE%%%".to_vec()],
            needle,
        );
        let regex = [
            b"/^".as_slice(),
            &pcre::preg_quote(&needle, Some(b'/')),
            b"$/",
        ]
        .concat();
        typo3_php::string::str_replace(
            &[b"%%%MANY%%%".to_vec(), b"%%%ONE%%%".to_vec()],
            &[b".*".to_vec(), b".".to_vec()],
            &regex,
        )
    };
    matches!(pcre::preg_match(&regex, haystack), Ok(Some(_)))
}

/// `str_getcsv($input, $delimiter, $enclosure, $escape)` of a single line; `None` stands for
/// the `[null]` PHP returns for an empty line.
pub fn str_getcsv(input: &[u8], delimiter: u8, enclosure: u8, escape: u8) -> Vec<Option<Vec<u8>>> {
    let limit = without_line_end(input);
    let line_end = &input[limit..];
    let mut values = Vec::new();
    let mut b = 0;
    let mut first = true;
    loop {
        let mut field = Vec::new();
        if b < limit {
            let mut t = b;
            // C's isspace(), unbounded by the line end like upstream.
            while t < input.len()
                && input[t] != delimiter
                && matches!(input[t], b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
            {
                t += 1;
            }
            if t < limit && input[t] == enclosure {
                b = t;
            }
        }
        if first && b == limit {
            return vec![None];
        }
        first = false;
        let more;
        if b < limit && input[b] == enclosure {
            b += 1;
            let mut hunk = b;
            let mut state = 0;
            loop {
                if b >= limit {
                    match state {
                        2 => field.extend_from_slice(&input[hunk..b - 1]),
                        _ => {
                            field.extend_from_slice(&input[hunk..b]);
                            field.extend_from_slice(line_end);
                        }
                    }
                    hunk = b;
                    break;
                }
                match state {
                    1 => {
                        b += 1;
                        state = 0;
                    }
                    2 if input[b] != enclosure => {
                        field.extend_from_slice(&input[hunk..b - 1]);
                        hunk = b;
                        break;
                    }
                    2 => {
                        field.extend_from_slice(&input[hunk..b]);
                        b += 1;
                        hunk = b;
                        state = 0;
                    }
                    _ => {
                        if input[b] == enclosure {
                            state = 2;
                        } else if input[b] == escape {
                            state = 1;
                        }
                        b += 1;
                    }
                }
            }
            while b < limit && input[b] != delimiter {
                b += 1;
            }
            field.extend_from_slice(&input[hunk..b]);
            more = b < limit;
            if more {
                b += 1;
            }
        } else {
            let hunk = b;
            while b < limit && input[b] != delimiter {
                b += 1;
            }
            field.extend_from_slice(&input[hunk..b]);
            field.truncate(without_line_end(&field));
            more = b < limit;
            if b < input.len() && input[b] == delimiter {
                b += 1;
            }
        }
        values.push(Some(field));
        if !more {
            return values;
        }
    }
}

/// `php_fgetcsv_lookup_trailing_spaces()`: the length without one trailing line ending.
fn without_line_end(s: &[u8]) -> usize {
    match s {
        [.., b'\r', b'\n'] => s.len() - 2,
        [.., b'\n' | b'\r'] => s.len() - 1,
        _ => s.len(),
    }
}

/// `ArrayUtility::getValueByPath($array, $path)` with a non-empty string path and "/" as
/// delimiter; `None` for a `MissingArrayPathException`.
pub fn get_value_by_path(array: &Array, path: &[u8]) -> Option<Value> {
    let mut value = Value::Array(array.clone());
    for segment in str_getcsv(path, b'/', b'"', b'\\') {
        let key = Key::from_bytes(&segment.unwrap_or_default());
        value = match &value {
            Value::Array(array) => array.get(&key)?.clone(),
            _ => return None,
        };
    }
    Some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn csv(input: &str) -> Vec<Option<String>> {
        str_getcsv(input.as_bytes(), b'/', b'"', b'\\')
            .into_iter()
            .map(|field| field.map(|f| String::from_utf8(f).unwrap()))
            .collect()
    }

    #[test]
    fn splits_paths_like_str_getcsv() {
        assert_eq!(csv("a/b"), [Some("a".into()), Some("b".into())]);
        assert_eq!(csv("a/\"b/c\""), [Some("a".into()), Some("b/c".into())]);
        assert_eq!(csv("a/"), [Some("a".into()), Some(String::new())]);
        assert_eq!(csv("\n"), [None]);
        assert_eq!(csv("\"a\"b"), [Some("ab".into())]);
    }

    #[test]
    fn compares_ips() {
        assert!(cmp_ip(b"192.168.1.5", b"10.0.0.1, 192.168.1.*"));
        assert!(cmp_ip(b"192.168.1.5", b"192.168.0.0/16"));
        assert!(!cmp_ip(b"192.169.1.5", b"192.168.0.0/16"));
        assert!(cmp_ip(b"2001:db8::1", b"2001:db8::/32"));
        assert!(!cmp_ip(b"2001:db9::1", b"2001:db8::/32"));
        assert_eq!(
            normalize_ipv6(b"2001:db8::42"),
            b"2001:0db8:0000:0000:0000:0000:0000:0042"
        );
    }

    #[test]
    fn converts_version_numbers() {
        assert_eq!(convert_version_number_to_integer(b"14.3.13"), 14_003_013);
        assert_eq!(convert_version_number_to_integer(b"14.3"), 14_003_000);
        assert_eq!(convert_version_number_to_integer(b"abc"), 0);
    }
}
