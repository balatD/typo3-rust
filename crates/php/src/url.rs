//! URL functions of PHP 8.3's `ext/standard` and `ext/filter`: `parse_url()`,
//! `filter_var($url, FILTER_VALIDATE_URL)`, `urldecode()`, `rawurldecode()`, `urlencode()`,
//! `http_build_query()` and `parse_str()`, on bytes.

use crate::{Array, Key, Value};

/// The components `parse_url()` returns.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UrlParts {
    pub scheme: Option<Vec<u8>>,
    pub host: Option<Vec<u8>>,
    pub port: Option<u16>,
    pub user: Option<Vec<u8>>,
    pub pass: Option<Vec<u8>>,
    pub path: Option<Vec<u8>>,
    pub query: Option<Vec<u8>>,
    pub fragment: Option<Vec<u8>>,
}

/// `php_replace_controlchars_ex()`.
fn component(bytes: &[u8]) -> Vec<u8> {
    bytes
        .iter()
        .map(|b| if b.is_ascii_control() { b'_' } else { *b })
        .collect()
}

/// `ZEND_STRTOL()` of a short digit string.
fn strtol(digits: &[u8]) -> Option<i64> {
    let start = digits
        .iter()
        .take_while(|c| matches!(c, b' ' | b'\t' | b'\n' | b'\r' | b'\x0b' | b'\x0c'))
        .count();
    let rest = &digits[start..];
    let (sign, rest) = match rest.first() {
        Some(b'-') => (-1, &rest[1..]),
        Some(b'+') => (1, &rest[1..]),
        _ => (1, rest),
    };
    let count = rest.iter().take_while(|c| c.is_ascii_digit()).count();
    if count == 0 {
        return None;
    }
    std::str::from_utf8(&rest[..count])
        .ok()?
        .parse::<i64>()
        .ok()
        .map(|value| sign * value)
}

/// `parse_url($url)` (`php_url_parse_ex2()`); `None` where PHP returns false.
pub fn parse_url(bytes: &[u8]) -> Option<UrlParts> {
    let length = bytes.len();
    let mut ret = UrlParts::default();
    let mut s = 0;
    let find = |from: usize, to: usize, needle: u8| {
        if from >= to {
            return None;
        }
        bytes[from..to]
            .iter()
            .position(|b| *b == needle)
            .map(|p| p + from)
    };
    let rfind = |from: usize, to: usize, needle: u8| {
        if from >= to {
            return None;
        }
        bytes[from..to]
            .iter()
            .rposition(|b| *b == needle)
            .map(|p| p + from)
    };
    let is_relative_scheme = |s: usize| s + 1 < length && bytes[s] == b'/' && bytes[s + 1] == b'/';

    enum Next {
        Port(usize),
        Host,
        Path,
    }
    let colon = find(0, length, b':');
    let next = match colon {
        Some(e) if e != 0 => {
            let valid_scheme = bytes[..e]
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'.' | b'-'));
            if !valid_scheme {
                if e + 1 < length && !bytes[..e].iter().any(|b| matches!(b, b'?' | b'#')) {
                    Next::Port(e)
                } else if is_relative_scheme(s) {
                    s += 2;
                    Next::Host
                } else {
                    Next::Path
                }
            } else if e + 1 == length {
                ret.scheme = Some(component(&bytes[..e]));
                return Some(ret);
            } else if bytes[e + 1] != b'/' {
                let mut p = e + 1;
                while p < length && bytes[p].is_ascii_digit() {
                    p += 1;
                }
                if (p == length || bytes[p] == b'/') && p - e < 7 {
                    Next::Port(e)
                } else {
                    ret.scheme = Some(component(&bytes[..e]));
                    s = e + 1;
                    Next::Path
                }
            } else {
                ret.scheme = Some(component(&bytes[..e]));
                if e + 2 < length && bytes[e + 2] == b'/' {
                    s = e + 3;
                    if ret
                        .scheme
                        .as_deref()
                        .is_some_and(|scheme| scheme.eq_ignore_ascii_case(b"file"))
                        && e + 3 < length
                        && bytes[e + 3] == b'/'
                    {
                        if e + 5 < length && bytes[e + 5] == b':' {
                            s = e + 4;
                        }
                        Next::Path
                    } else {
                        Next::Host
                    }
                } else {
                    s = e + 1;
                    Next::Path
                }
            }
        }
        Some(e) => Next::Port(e),
        None if is_relative_scheme(s) => {
            s += 2;
            Next::Host
        }
        None => Next::Path,
    };

    let next = match next {
        Next::Port(e) => {
            let p = e + 1;
            let mut pp = p;
            while pp < length && pp - p < 6 && bytes[pp].is_ascii_digit() {
                pp += 1;
            }
            if pp - p > 0 && pp - p < 6 && (pp == length || bytes[pp] == b'/') {
                let port: u32 = std::str::from_utf8(&bytes[p..pp]).ok()?.parse().ok()?;
                if port > 65535 {
                    return None;
                }
                ret.port = Some(port as u16);
                if is_relative_scheme(s) {
                    s += 2;
                }
                Next::Host
            } else if p == pp && pp == length {
                return None;
            } else if is_relative_scheme(s) {
                s += 2;
                Next::Host
            } else {
                Next::Path
            }
        }
        next => next,
    };

    if let Next::Host = next {
        let mut e = length;
        for needle in *b"/?#" {
            if let Some(p) = find(s, e, needle) {
                e = p;
            }
        }
        if let Some(at) = rfind(s, e, b'@') {
            match find(s, at, b':') {
                Some(colon) => {
                    ret.user = Some(component(&bytes[s..colon]));
                    ret.pass = Some(component(&bytes[colon + 1..at]));
                }
                None => ret.user = Some(component(&bytes[s..at])),
            }
            s = at + 1;
        }
        let port_colon = if s < length && bytes[s] == b'[' && e > 0 && bytes[e - 1] == b']' {
            None
        } else {
            rfind(s.min(e), e, b':')
        };
        let host_end = match port_colon {
            Some(p) => {
                if ret.port.is_none() {
                    let digits = &bytes[p + 1..e];
                    if digits.len() > 5 {
                        return None;
                    }
                    if !digits.is_empty() {
                        match strtol(digits) {
                            Some(port) if (0..=65535).contains(&port) => {
                                ret.port = Some(port as u16)
                            }
                            _ => return None,
                        }
                    }
                }
                p
            }
            None => e,
        };
        if host_end <= s {
            return None;
        }
        ret.host = Some(component(&bytes[s..host_end]));
        if e == length {
            return Some(ret);
        }
        s = e;
    }

    let mut e = length;
    if let Some(p) = find(s, e, b'#') {
        ret.fragment = Some(component(&bytes[p + 1..e]));
        e = p;
    }
    if let Some(p) = find(s, e, b'?') {
        ret.query = Some(component(&bytes[p + 1..e]));
        e = p;
    }
    if s < e || s == length {
        ret.path = Some(component(&bytes[s..e]));
    }
    Some(ret)
}

/// `php_filter_url()` keeps these bytes; validation fails if it removes any.
fn is_url_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"$-_.+!*'(),{}|\\^~[]`<>#%\";/?:@&=".contains(&byte)
}

/// `_php_filter_validate_domain()` with `FILTER_FLAG_HOSTNAME`.
fn validate_hostname(domain: &[u8]) -> bool {
    let mut end = domain.len();
    if end > 0 && domain[end - 1] == b'.' {
        end -= 1;
    }
    if end > 253 {
        return false;
    }
    let at = |index: usize| -> u8 { domain.get(index).copied().unwrap_or(0) };
    if at(0) == b'.' || !at(0).is_ascii_alphanumeric() {
        return false;
    }
    let mut label_length = 1;
    for (index, &c) in domain.iter().enumerate().take(end) {
        if c == b'.' {
            if at(index + 1) == b'.'
                || index == 0
                || !at(index - 1).is_ascii_alphanumeric()
                || !at(index + 1).is_ascii_alphanumeric()
            {
                return false;
            }
            label_length = 1;
        } else {
            if label_length > 63
                || ((c != b'-' || at(index + 1) == 0) && !c.is_ascii_alphanumeric())
            {
                return false;
            }
            label_length += 1;
        }
    }
    true
}

/// `is_userinfo_valid()`.
fn is_userinfo_valid(bytes: &[u8]) -> bool {
    let mut index = 0;
    while index < bytes.len() {
        let c = bytes[index];
        if c.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:".contains(&c) {
            index += 1;
        } else if c == b'%'
            && index + 2 < bytes.len()
            && bytes[index + 1].is_ascii_digit()
            && bytes[index + 2].is_ascii_hexdigit()
        {
            index += 3;
        } else {
            return false;
        }
    }
    true
}

/// `filter_var($url, FILTER_VALIDATE_URL) !== false`.
pub fn filter_validate_url(url: &[u8]) -> bool {
    if !url.iter().copied().all(is_url_byte) {
        return false;
    }
    let Some(parts) = parse_url(url) else {
        return false;
    };
    if let Some(scheme) = &parts.scheme
        && (scheme.eq_ignore_ascii_case(b"http") || scheme.eq_ignore_ascii_case(b"https"))
    {
        let Some(host) = &parts.host else {
            return false;
        };
        if host.len() >= 2
            && host.starts_with(b"[")
            && host.ends_with(b"]")
            && std::str::from_utf8(&host[1..host.len() - 1])
                .is_ok_and(|address| address.parse::<std::net::Ipv6Addr>().is_ok())
        {
            return true;
        }
        if !validate_hostname(host) {
            return false;
        }
    }
    let Some(scheme) = &parts.scheme else {
        return false;
    };
    if parts.host.is_none() && ![&b"mailto"[..], b"news", b"file"].contains(&scheme.as_slice()) {
        return false;
    }
    parts.user.as_deref().is_none_or(is_userinfo_valid)
        && parts.pass.as_deref().is_none_or(is_userinfo_valid)
}

fn url_decode(bytes: &[u8], plus_as_space: bool) -> Vec<u8> {
    let hex = |byte: u8| (byte as char).to_digit(16).map(|digit| digit as u8);
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == b'+' && plus_as_space {
            out.push(b' ');
        } else if byte == b'%'
            && index + 2 < bytes.len()
            && let (Some(high), Some(low)) = (hex(bytes[index + 1]), hex(bytes[index + 2]))
        {
            out.push(high * 16 + low);
            index += 2;
        } else {
            out.push(byte);
        }
        index += 1;
    }
    out
}

/// `urldecode($string)`.
pub fn urldecode(bytes: &[u8]) -> Vec<u8> {
    url_decode(bytes, true)
}

/// `rawurldecode($string)`.
pub fn rawurldecode(bytes: &[u8]) -> Vec<u8> {
    url_decode(bytes, false)
}

/// `urlencode($string)`: like `rawurlencode()`, but spaces become `+` and `~` is encoded.
pub fn urlencode(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    for &byte in bytes {
        if byte == b' ' {
            out.push(b'+');
        } else if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.') {
            out.push(byte);
        } else {
            out.extend_from_slice(format!("%{byte:02X}").as_bytes());
        }
    }
    out
}

/// `http_build_query($data, '', '&', $encoding)`: `PHP_QUERY_RFC3986` (`rawurlencode()`) or
/// `PHP_QUERY_RFC1738` (`urlencode()`). Floats use the default `precision`.
pub fn http_build_query(data: &Array, rfc3986: bool) -> Vec<u8> {
    fn encode(bytes: &[u8], rfc3986: bool) -> Vec<u8> {
        if rfc3986 {
            crate::string::rawurlencode(bytes)
        } else {
            urlencode(bytes)
        }
    }
    fn build(parts: &mut Vec<Vec<u8>>, data: &Array, prefix: Option<&[u8]>, rfc3986: bool) {
        for (key, value) in data.iter() {
            let encoded = match key {
                Key::Int(int) => int.to_string().into_bytes(),
                Key::String(string) => encode(string, rfc3986),
            };
            let name = match prefix {
                Some(prefix) => {
                    let mut name = prefix.to_vec();
                    name.extend_from_slice(b"%5B");
                    name.extend_from_slice(&encoded);
                    name.extend_from_slice(b"%5D");
                    name
                }
                None => encoded,
            };
            let scalar = match value {
                Value::Array(nested) => {
                    build(parts, nested, Some(&name), rfc3986);
                    continue;
                }
                Value::Null | Value::Object(_) => continue,
                Value::Bool(b) => vec![if *b { b'1' } else { b'0' }],
                Value::Int(i) => i.to_string().into_bytes(),
                Value::Float(f) => encode(crate::php::float_to_string(*f).as_bytes(), rfc3986),
                Value::String(s) => encode(s, rfc3986),
            };
            let mut part = name;
            part.push(b'=');
            part.extend_from_slice(&scalar);
            parts.push(part);
        }
    }
    let mut parts = Vec::new();
    build(&mut parts, data, None, rfc3986);
    parts.join(&b'&')
}

/// `parse_str($string, $result)`: `php_default_treat_data()` with
/// `php_register_variable_ex()`.
pub fn parse_str(query: &[u8]) -> Array {
    let mut result = Array::new();
    for pair in query
        .split(|byte| *byte == b'&')
        .filter(|pair| !pair.is_empty())
    {
        let (name, value) = match pair.iter().position(|byte| *byte == b'=') {
            Some(position) => (&pair[..position], &pair[position + 1..]),
            None => (pair, &b""[..]),
        };
        let mut name = url_decode(name, true);
        if let Some(nul) = name.iter().position(|byte| *byte == 0) {
            name.truncate(nul);
        }
        register_variable(&mut result, &name, Value::String(url_decode(value, true)));
    }
    result
}

/// `php_register_variable_ex()`: "a[b][]" names nest arrays.
fn register_variable(track: &mut Array, name: &[u8], value: Value) {
    let start = name.iter().take_while(|byte| **byte == b' ').count();
    let mut buffer = name[start..].to_vec();
    buffer.push(0);
    let c_length = |buffer: &[u8], from: usize| {
        buffer[from..]
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(0)
    };
    let mut is_array = false;
    let mut ip = 0;
    let mut p = 0;
    while buffer[p] != 0 {
        if buffer[p] == b' ' || buffer[p] == b'.' {
            buffer[p] = b'_';
        } else if buffer[p] == b'[' {
            is_array = true;
            ip = p;
            buffer[p] = 0;
            break;
        }
        p += 1;
    }
    let variable_length = p;
    if variable_length == 0 {
        return;
    }
    let mut index: Option<(usize, usize)> = Some((0, variable_length));
    let mut path: Vec<Option<Vec<u8>>> = Vec::new();
    if is_array {
        let mut nest_level = 0;
        loop {
            nest_level += 1;
            if nest_level > 64 {
                track.remove(&Key::from_bytes(&buffer[..variable_length]));
                return;
            }
            ip += 1;
            let mut index_start = Some(ip);
            if buffer[ip] == b' ' {
                ip += 1;
            }
            let mut new_index_length = 0;
            if buffer[ip] == b']' {
                index_start = None;
            } else {
                let end = ip + c_length(&buffer, ip);
                match buffer[ip..end].iter().position(|byte| *byte == b']') {
                    None => {
                        let begin = index_start.unwrap_or(ip);
                        buffer[begin - 1] = b'_';
                        let mut q = begin;
                        while buffer[q] != 0 {
                            if matches!(buffer[q], b' ' | b'.' | b'[') {
                                buffer[q] = b'_';
                            }
                            q += 1;
                        }
                        index = index.map(|(from, _)| (from, c_length(&buffer, from)));
                        break;
                    }
                    Some(offset) => {
                        ip += offset;
                        buffer[ip] = 0;
                        new_index_length = c_length(&buffer, index_start.unwrap_or(ip));
                    }
                }
            }
            path.push(index.map(|(from, length)| buffer[from..from + length].to_vec()));
            index = index_start.map(|from| (from, new_index_length));
            ip += 1;
            if buffer[ip] == b'[' {
                buffer[ip] = 0;
            } else {
                break;
            }
        }
    }
    let key = index.map(|(from, length)| buffer[from..from + length].to_vec());
    insert_at(track, &path, key, value);
}

/// Sets a value below a path of keys (`None`: the next index), creating arrays on the way.
fn insert_at(array: &mut Array, path: &[Option<Vec<u8>>], key: Option<Vec<u8>>, value: Value) {
    let set = |array: &mut Array, key: &Option<Vec<u8>>, value: Value| match key {
        Some(key) => array.insert(Key::from_bytes(key), value),
        None => array.push(value),
    };
    match path.split_first() {
        None => set(array, &key, value),
        Some((first, rest)) => {
            let mut inner = match first
                .as_ref()
                .and_then(|first| array.get(&Key::from_bytes(first)))
            {
                Some(Value::Array(inner)) => inner.clone(),
                _ => Array::new(),
            };
            insert_at(&mut inner, rest, key, value);
            set(array, first, Value::Array(inner));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What PHP 8.2, 8.3 and 8.5 answer for colons and ports in places where a visitor puts them.
    #[test]
    fn colons_and_ports_are_read_like_php() {
        let urls = [
            (&b"/:99999"[..], None),
            (&b"/:0"[..], None),
            (&b"/:8080"[..], None),
            (&b"/:80/b"[..], None),
            (&b"/a:80"[..], None),
            (&b"/a:80/b"[..], None),
            (&b"/a:80?x"[..], Some("path=/a:80&query=x")),
            (&b"/a?x:80"[..], Some("path=/a&query=x:80")),
            (&b"/a:80#x"[..], Some("path=/a:80&fragment=x")),
            (&b"/a#b:80"[..], Some("path=/a&fragment=b:80")),
            (&b"/a#b:80?c"[..], Some("path=/a&fragment=b:80?c")),
            (&b"a b:80"[..], Some("host=a b&port=80")),
            (&b"a b:80/c"[..], Some("host=a b&port=80&path=/c")),
            (&b"/a:b"[..], Some("path=/a:b")),
            (&b"/a:b?c"[..], Some("path=/a:b&query=c")),
            (&b"/a:"[..], Some("path=/a:")),
            (&b"/a:?x"[..], Some("path=/a:&query=x")),
            (&b"//h/a:80"[..], Some("host=h&port=80&path=/a:80")),
            (&b"//h:80/a"[..], Some("host=h&port=80&path=/a")),
            (&b"//h:99999"[..], None),
            (&b"//h/a:99999/x"[..], None),
            (&b"a_b:80"[..], Some("host=a_b&port=80")),
            (&b"a_b:80/x"[..], Some("host=a_b&port=80&path=/x")),
            (&b"a_b:x"[..], Some("path=a_b:x")),
            (&b"/:"[..], Some("path=/:")),
            (&b"/:/"[..], Some("path=/:/")),
            (&b"/?:"[..], Some("path=/&query=:")),
            (&b"?a:80"[..], Some("query=a:80")),
            (&b"#a:80"[..], Some("fragment=a:80")),
            (&b"/a:123456"[..], Some("path=/a:123456")),
            (&b"/a:12345"[..], None),
            (&b"/a/b:1/c?d=e:f"[..], None),
            (&b"_:1"[..], Some("host=_&port=1")),
            (&b"/a@b:80"[..], None),
            (&b"//:80"[..], None),
            (&b"//:80/x"[..], None),
            (&b"///x:80"[..], None),
            (&b"/\x01:80"[..], None),
            (&b"/a:80:90"[..], Some("path=/a:80:90")),
            (&b"http://h/a:80"[..], Some("scheme=http&host=h&path=/a:80")),
            (&b"\xc3\xa9:80"[..], Some("host=é&port=80")),
            (&b"/\xc3\xa9:80/x"[..], None),
        ];
        for (url, expected) in urls {
            let actual = parse_url(url).map(|parts| {
                let text =
                    |part: Option<Vec<u8>>| part.map(|part| String::from_utf8(part).unwrap());
                [
                    ("scheme", text(parts.scheme)),
                    ("user", text(parts.user)),
                    ("pass", text(parts.pass)),
                    ("host", text(parts.host)),
                    ("port", parts.port.map(|port| port.to_string())),
                    ("path", text(parts.path)),
                    ("query", text(parts.query)),
                    ("fragment", text(parts.fragment)),
                ]
                .into_iter()
                .filter_map(|(name, part)| Some(format!("{name}={}", part?)))
                .collect::<Vec<_>>()
                .join("&")
            });
            assert_eq!(
                actual.as_deref(),
                expected,
                "{}",
                String::from_utf8_lossy(url)
            );
        }
    }

    #[test]
    fn urls_are_parsed_like_php() {
        let parts = parse_url(b"https://user:pw@example.org:8080/p?q=1#f").unwrap();
        assert_eq!(parts.scheme.as_deref(), Some(&b"https"[..]));
        assert_eq!(parts.host.as_deref(), Some(&b"example.org"[..]));
        assert_eq!(parts.port, Some(8080));
        assert_eq!(parts.path.as_deref(), Some(&b"/p"[..]));
        assert_eq!(parts.query.as_deref(), Some(&b"q=1"[..]));
        assert_eq!(parts.fragment.as_deref(), Some(&b"f"[..]));
        assert!(filter_validate_url(b"javascript://alert(1)"));
        assert!(!filter_validate_url(b"/path"));
        let parsed = parse_str(b"uid=1&a[b]=2&a[]=3");
        assert_eq!(
            http_build_query(&parsed, true),
            b"uid=1&a%5Bb%5D=2&a%5B0%5D=3"
        );
    }
}
