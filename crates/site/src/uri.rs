//! `TYPO3\CMS\Core\Http\Uri` as far as site bases need it, on top of ports of PHP's
//! `parse_url()` and `filter_var($url, FILTER_VALIDATE_URL)`.

use std::fmt;

use crate::Error;

/// The components `parse_url()` returns.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UrlParts {
    pub scheme: Option<String>,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub user: Option<String>,
    pub pass: Option<String>,
    pub path: Option<String>,
    pub query: Option<String>,
    pub fragment: Option<String>,
}

/// `php_replace_controlchars_ex()`.
fn component(bytes: &[u8]) -> String {
    let replaced: Vec<u8> = bytes
        .iter()
        .map(|b| if b.is_ascii_control() { b'_' } else { *b })
        .collect();
    String::from_utf8_lossy(&replaced).into_owned()
}

/// `parse_url()` (`php_url_parse_ex2()`); `None` where PHP returns false.
pub fn parse_url(url: &str) -> Option<UrlParts> {
    let bytes = url.as_bytes();
    let length = bytes.len();
    let mut ret = UrlParts::default();
    let mut s = 0;
    let find = |from: usize, to: usize, needle: u8| {
        bytes[from..to]
            .iter()
            .position(|b| *b == needle)
            .map(|p| p + from)
    };
    let rfind = |from: usize, to: usize, needle: u8| {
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
                if e + 1 < length && find(0, length, b'?').is_some_and(|question| e < question) {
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
                        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("file"))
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
                let port: u32 = url[p..pp].parse().ok()?;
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
                    let digits = &url[p + 1..e];
                    if digits.len() > 5 {
                        return None;
                    }
                    if !digits.is_empty() {
                        let (number, _) = strtol(digits);
                        match number {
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

/// `ZEND_STRTOL()` of a short digit string: the value and whether digits were read.
fn strtol(digits: &str) -> (Option<i64>, usize) {
    let trimmed = digits.trim_start();
    let (sign, rest) = match trimmed.as_bytes().first() {
        Some(b'-') => (-1, &trimmed[1..]),
        Some(b'+') => (1, &trimmed[1..]),
        _ => (1, trimmed),
    };
    let count = rest.bytes().take_while(u8::is_ascii_digit).count();
    if count == 0 {
        return (None, 0);
    }
    (
        rest[..count].parse::<i64>().ok().map(|value| sign * value),
        count,
    )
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
fn is_userinfo_valid(info: &str) -> bool {
    let bytes = info.as_bytes();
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

/// `filter_var($ip, FILTER_VALIDATE_IP, FILTER_FLAG_IPV6)`.
fn is_ipv6(address: &str) -> bool {
    address.parse::<std::net::Ipv6Addr>().is_ok()
}

/// `filter_var($url, FILTER_VALIDATE_URL) !== false`.
pub fn filter_validate_url(url: &str) -> bool {
    if !url.bytes().all(is_url_byte) {
        return false;
    }
    let Some(parts) = parse_url(url) else {
        return false;
    };
    if let Some(scheme) = &parts.scheme
        && (scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
    {
        let Some(host) = &parts.host else {
            return false;
        };
        if host.len() >= 2
            && host.starts_with('[')
            && host.ends_with(']')
            && is_ipv6(&host[1..host.len() - 1])
        {
            return true;
        }
        if !validate_hostname(host.as_bytes()) {
            return false;
        }
    }
    let Some(scheme) = &parts.scheme else {
        return false;
    };
    if parts.host.is_none() && !["mailto", "news", "file"].contains(&scheme.as_str()) {
        return false;
    }
    parts.user.as_deref().is_none_or(is_userinfo_valid)
        && parts.pass.as_deref().is_none_or(is_userinfo_valid)
}

/// `rawurlencode()`.
fn rawurlencode(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// `preg_replace_callback()` encoding runs of bytes outside `allowed` and "%" not starting
/// an escape sequence.
fn encode_disallowed(value: &str, allowed: impl Fn(u8) -> bool) -> String {
    let bytes = value.as_bytes();
    let mut out = String::new();
    let mut run_start: Option<usize> = None;
    let mut index = 0;
    let flush = |out: &mut String, run_start: &mut Option<usize>, end: usize| {
        if let Some(start) = run_start.take() {
            out.push_str(&rawurlencode(&String::from_utf8_lossy(&bytes[start..end])));
        }
    };
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == b'%' {
            flush(&mut out, &mut run_start, index);
            let escape = index + 2 < bytes.len()
                && bytes[index + 1].is_ascii_hexdigit()
                && bytes[index + 2].is_ascii_hexdigit();
            out.push_str(if escape { "%" } else { "%25" });
            index += 1;
            continue;
        }
        if allowed(byte) {
            flush(&mut out, &mut run_start, index);
            out.push(byte as char);
        } else if run_start.is_none() {
            run_start = Some(index);
        }
        index += 1;
    }
    flush(&mut out, &mut run_start, bytes.len());
    out
}

fn is_unreserved(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.' | b'~')
}

fn sanitize_path(path: &str) -> String {
    encode_disallowed(path, |byte| {
        is_unreserved(byte) || b":@&=+$,/;".contains(&byte)
    })
}

fn sanitize_query_or_fragment(value: &str) -> String {
    encode_disallowed(value, |byte| {
        is_unreserved(byte) || b"!$&'()*+,;=:@/?".contains(&byte)
    })
}

fn sanitize_query(query: &str) -> String {
    let query = query.strip_prefix('?').unwrap_or(query);
    query
        .split('&')
        .map(|part| match part.split_once('=') {
            Some((key, value)) => format!(
                "{}={}",
                sanitize_query_or_fragment(key),
                sanitize_query_or_fragment(value)
            ),
            None => sanitize_query_or_fragment(part),
        })
        .collect::<Vec<_>>()
        .join("&")
}

fn invalid_argument(code: i64, message: String) -> Error {
    Error::new("InvalidArgumentException", code, message)
}

/// `TYPO3\CMS\Core\Http\Uri`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Uri {
    pub scheme: String,
    pub user_info: String,
    pub host: String,
    pub port: Option<u16>,
    pub path: String,
    pub query: String,
    pub fragment: String,
}

impl Uri {
    /// `new Uri($uri)`.
    pub fn parse(uri: &str) -> Result<Self, Error> {
        Self::parse_with(uri, sanitize_scheme)
    }

    /// `Uri::fromAnyScheme($uri)`.
    pub fn parse_any_scheme(uri: &str) -> Result<Self, Error> {
        Self::parse_with(uri, |scheme| Ok(scheme.to_ascii_lowercase()))
    }

    fn parse_with(uri: &str, scheme_of: fn(&str) -> Result<String, Error>) -> Result<Self, Error> {
        let mut target = Self::default();
        if uri.is_empty() || uri == "0" {
            return Ok(target);
        }
        let parts = parse_url(uri).ok_or_else(|| {
            invalid_argument(
                1436717322,
                format!("The parsedUri \"{uri}\" appears to be malformed"),
            )
        })?;
        if let Some(scheme) = &parts.scheme {
            target.scheme = scheme_of(scheme)?;
        }
        if let Some(user) = &parts.user {
            target.user_info = user.clone();
            if let Some(pass) = &parts.pass {
                target.user_info = format!("{user}:{pass}");
            }
        }
        if let Some(host) = &parts.host {
            target.host = if is_ipv6(host) {
                format!("[{host}]")
            } else {
                host.clone()
            };
        }
        if let Some(port) = parts.port {
            if port == 0 {
                return Err(invalid_argument(
                    1728057215,
                    format!(
                        "The URI \"{uri}\" appears to be malformed, invalid port \"{port}\" specified, must be a valid TCP/UDP port"
                    ),
                ));
            }
            target.port = Some(port);
        }
        if let Some(path) = &parts.path {
            target.path = sanitize_path(path);
        }
        if let Some(query) = &parts.query {
            target.query = sanitize_query(query);
        }
        if let Some(fragment) = &parts.fragment {
            target.fragment =
                sanitize_query_or_fragment(fragment.strip_prefix('#').unwrap_or(fragment));
        }
        if !target.validate() {
            return Err(invalid_argument(
                1728057216,
                format!("The URI \"{uri}\" appears to be malformed"),
            ));
        }
        Ok(target)
    }

    fn validate(&self) -> bool {
        let mut url = self.clone();
        if url.scheme.is_empty() {
            url.scheme = "https".to_string();
        }
        if url.host.is_empty() {
            url.host = "localhost".to_string();
        } else if let Some(ascii) = idn_to_ascii(&url.host) {
            url.host = ascii;
        }
        filter_validate_url(&url.to_string())
    }

    fn standard_port(&self) -> Option<u16> {
        match self.scheme.as_str() {
            "http" | "ws" => Some(80),
            "https" | "wss" => Some(443),
            _ => None,
        }
    }

    /// `isNonStandardPort()`.
    fn is_non_standard_port(&self) -> bool {
        let port = self.port.filter(|port| *port != 0);
        if self.scheme.is_empty() {
            return self.host.is_empty() || port.is_some();
        }
        if self.host.is_empty() || port.is_none() {
            return false;
        }
        self.standard_port() != port
    }

    pub fn authority(&self) -> String {
        if self.host.is_empty() || self.host == "0" {
            return String::new();
        }
        let mut authority = self.host.clone();
        if !self.user_info.is_empty() && self.user_info != "0" {
            authority = format!("{}@{authority}", self.user_info);
        }
        if self.is_non_standard_port()
            && let Some(port) = self.port
        {
            authority.push_str(&format!(":{port}"));
        }
        authority
    }

    /// `getPort()`.
    pub fn port(&self) -> Option<u16> {
        if self.is_non_standard_port() {
            self.port
        } else {
            None
        }
    }
}

/// `sanitizeScheme()`.
fn sanitize_scheme(scheme: &str) -> Result<String, Error> {
    let mut scheme = scheme.to_ascii_lowercase();
    if let Some(stripped) = scheme
        .strip_suffix("://")
        .or_else(|| scheme.strip_suffix(':'))
    {
        scheme = stripped.to_string();
    }
    if scheme.is_empty() || scheme == "0" {
        return Ok(String::new());
    }
    if !["http", "https", "ws", "wss"].contains(&scheme.as_str()) {
        return Err(invalid_argument(
            1436717338,
            format!(
                "Unsupported scheme \"{scheme}\"; must be any empty string or in the set (http, https, ws, wss)"
            ),
        ));
    }
    Ok(scheme)
}

impl fmt::Display for Uri {
    /// `__toString()`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let truthy = |value: &str| !value.is_empty() && value != "0";
        if truthy(&self.scheme) {
            write!(f, "{}:", self.scheme)?;
        }
        let authority = self.authority();
        if truthy(&authority) {
            write!(f, "//{authority}")?;
        }
        let mut path = self.path.clone();
        if !path.is_empty() && !path.starts_with('/') {
            if authority.is_empty() {
                if path
                    .split('/')
                    .next()
                    .is_some_and(|segment| segment.contains(':'))
                {
                    path = format!("./{path}");
                }
            } else {
                path = format!("/{path}");
            }
        }
        f.write_str(&path)?;
        if truthy(&self.query) {
            write!(f, "?{}", self.query)?;
        }
        if truthy(&self.fragment) {
            write!(f, "#{}", self.fragment)?;
        }
        Ok(())
    }
}

/// `idn_to_ascii()` as far as URL validation depends on it: lowercased labels, non-ASCII
/// labels Punycode encoded. Full UTS #46 mapping is not applied.
fn idn_to_ascii(host: &str) -> Option<String> {
    let labels: Option<Vec<String>> = host
        .split('.')
        .map(|label| {
            let label = label.to_lowercase();
            if label.is_ascii() {
                Some(label)
            } else {
                punycode(&label).map(|encoded| format!("xn--{encoded}"))
            }
        })
        .collect();
    labels.map(|labels| labels.join("."))
}

/// RFC 3492 Punycode encoding.
fn punycode(input: &str) -> Option<String> {
    const BASE: u32 = 36;
    let adapt = |mut delta: u32, points: u32, first: bool| -> u32 {
        delta = if first { delta / 700 } else { delta / 2 };
        delta += delta / points;
        let mut k = 0;
        while delta > ((BASE - 1) * 26) / 2 {
            delta /= BASE - 1;
            k += BASE;
        }
        k + (BASE * delta) / (delta + 38)
    };
    let digit = |d: u32| -> char {
        (if d < 26 {
            b'a' + d as u8
        } else {
            b'0' + (d - 26) as u8
        }) as char
    };
    let code_points: Vec<u32> = input.chars().map(u32::from).collect();
    let mut output: String = input.chars().filter(char::is_ascii).collect();
    let basic = output.len() as u32;
    if basic > 0 {
        output.push('-');
    }
    let (mut n, mut delta, mut bias, mut handled) = (128u32, 0u32, 72u32, basic);
    while (handled as usize) < code_points.len() {
        let m = *code_points.iter().filter(|c| **c >= n).min()?;
        delta = delta.checked_add((m - n).checked_mul(handled + 1)?)?;
        n = m;
        for c in &code_points {
            if *c < n {
                delta = delta.checked_add(1)?;
            }
            if *c == n {
                let mut q = delta;
                let mut k = BASE;
                loop {
                    let t = if k <= bias {
                        1
                    } else if k >= bias + 26 {
                        26
                    } else {
                        k - bias
                    };
                    if q < t {
                        break;
                    }
                    output.push(digit(t + (q - t) % (BASE - t)));
                    q = (q - t) / (BASE - t);
                    k += BASE;
                }
                output.push(digit(q));
                bias = adapt(delta, handled + 1, handled == basic);
                delta = 0;
                handled += 1;
            }
        }
        delta += 1;
        n += 1;
    }
    Some(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_url_follows_php() {
        assert_eq!(parse_url("https:///"), None);
        assert_eq!(parse_url("https://"), None);
        let parts = parse_url("https://user:pw@example.com:8080/a/b?x=1#frag").unwrap();
        assert_eq!(parts.scheme.as_deref(), Some("https"));
        assert_eq!(parts.user.as_deref(), Some("user"));
        assert_eq!(parts.pass.as_deref(), Some("pw"));
        assert_eq!(parts.host.as_deref(), Some("example.com"));
        assert_eq!(parts.port, Some(8080));
        assert_eq!(parts.path.as_deref(), Some("/a/b"));
        assert_eq!(parts.query.as_deref(), Some("x=1"));
        assert_eq!(parts.fragment.as_deref(), Some("frag"));
        let relative = parse_url("//www.typo3.org/partner").unwrap();
        assert_eq!(relative.host.as_deref(), Some("www.typo3.org"));
        assert_eq!(relative.path.as_deref(), Some("/partner"));
        let port_only = parse_url("localhost:8080").unwrap();
        assert_eq!(port_only.host.as_deref(), Some("localhost"));
        assert_eq!(port_only.port, Some(8080));
    }

    #[test]
    fn uris_render_like_typo3() {
        assert_eq!(
            Uri::parse("https://www.typo3.org/howdy/")
                .unwrap()
                .to_string(),
            "https://www.typo3.org/howdy/"
        );
        assert_eq!(
            Uri::parse("//www.typo3.org").unwrap().to_string(),
            "//www.typo3.org"
        );
        assert_eq!(
            Uri::parse("/partner/?id=a b").unwrap().to_string(),
            "/partner/?id=a%20b"
        );
        assert_eq!(
            Uri::parse("https://example.com:443/").unwrap().to_string(),
            "https://example.com/"
        );
        assert_eq!(
            Uri::parse("http://example.com:8080/").unwrap().to_string(),
            "http://example.com:8080/"
        );
        assert_eq!(
            Uri::parse("ftp://example.com/").unwrap_err().code,
            1436717338
        );
        assert!(filter_validate_url("https://www.typo3.org/"));
        assert!(!filter_validate_url("https://www.ty po3.org/"));
        assert!(!filter_validate_url("/relative"));
        assert_eq!(punycode("bücher").as_deref(), Some("bcher-kva"));
    }
}
