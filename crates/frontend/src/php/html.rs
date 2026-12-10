//! `htmlspecialchars()`, entity decoding, `strip_tags()` and `nl2br()` of `ext/standard`.

use super::entities::HTML401;

/// `ENT_QUOTES`: also encode single quotes (as `&#039;`, HTML 4.01).
pub const ENT_QUOTES: bool = true;
/// `ENT_COMPAT`: leave single quotes alone.
pub const ENT_COMPAT: bool = false;

/// `htmlspecialchars()` for UTF-8 input and the HTML 4.01 doctype.
pub fn htmlspecialchars(s: &str, quote_single: bool, double_encode: bool) -> String {
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len() + 16);
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        match c {
            b'&' => {
                if !double_encode && let Some(length) = valid_entity_at(&b[i + 1..]) {
                    out.push_str(&s[i..i + length + 2]);
                    i += length + 2;
                    continue;
                }
                out.push_str("&amp;");
            }
            b'"' => out.push_str("&quot;"),
            b'\'' if quote_single => out.push_str("&#039;"),
            b'<' => out.push_str("&lt;"),
            b'>' => out.push_str("&gt;"),
            _ => {
                let length = s[i..].chars().next().map_or(1, char::len_utf8);
                out.push_str(&s[i..i + length]);
                i += length;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// For `double_encode = false`: the length of a valid entity body ("amp", "#38") after "&".
fn valid_entity_at(b: &[u8]) -> Option<usize> {
    if b.first() == Some(&b'#') {
        let (_, end) = numeric_entity(&b[1..])?;
        return Some(end + 1);
    }
    let length = b.iter().take_while(|c| c.is_ascii_alphanumeric()).count();
    if length == 0 || b.get(length) != Some(&b';') {
        return None;
    }
    let name = std::str::from_utf8(&b[..length]).ok()?;
    HTML401
        .iter()
        .any(|(entity, _)| *entity == name)
        .then_some(length)
}

/// `process_numeric_entity()`: the code point and the offset of the closing ";".
fn numeric_entity(b: &[u8]) -> Option<(u32, usize)> {
    let hexadecimal = matches!(b.first(), Some(b'x' | b'X'));
    let start = usize::from(hexadecimal);
    let digits = b[start..]
        .iter()
        .take_while(|c| {
            if hexadecimal {
                c.is_ascii_hexdigit()
            } else {
                c.is_ascii_digit()
            }
        })
        .count();
    if digits == 0 {
        return None;
    }
    let end = start + digits;
    if b.get(end) != Some(&b';') {
        return None;
    }
    let text = std::str::from_utf8(&b[start..end]).ok()?;
    let code = i64::from_str_radix(text, if hexadecimal { 16 } else { 10 }).unwrap_or(i64::MAX);
    (code <= 0x10FFFF).then_some((code as u32, end))
}

fn html401_allowed(code: u32) -> bool {
    (0x20..=0x7E).contains(&code)
        || matches!(code, 0x0A | 0x09 | 0x0D)
        || (0xA0..=0xD7FF).contains(&code)
        || (0xE000..=0x10FFFF).contains(&code)
}

fn html5_allowed(code: u32) -> bool {
    (0x20..=0x7E).contains(&code)
        || ((0x09..=0x0D).contains(&code) && code != 0x0B)
        || (0xA0..=0xD7FF).contains(&code)
        || ((0xE000..=0x10FFFF).contains(&code)
            && (code & 0xFFFF) < 0xFFFE
            && !(0xFDD0..=0xFDEF).contains(&code))
}

/// `html_entity_decode($s, ENT_COMPAT, 'UTF-8')`.
pub fn html_entity_decode_compat(s: &str) -> String {
    traverse_for_entities(
        s,
        |name| {
            HTML401
                .iter()
                .find(|(entity, _)| *entity == name)
                .map(|(_, c)| *c)
        },
        html401_allowed,
        false,
    )
}

/// `htmlspecialchars_decode($s, ENT_QUOTES | ENT_HTML5)`.
pub fn htmlspecialchars_decode_html5(s: &str) -> String {
    traverse_for_entities(
        s,
        |name| match name {
            "amp" => Some('&'),
            "apos" => Some('\''),
            "gt" => Some('>'),
            "lt" => Some('<'),
            "quot" => Some('"'),
            _ => None,
        },
        |code| matches!(code, 34 | 38 | 39 | 60 | 62) && html5_allowed(code),
        true,
    )
}

fn traverse_for_entities(
    s: &str,
    named: impl Fn(&str) -> Option<char>,
    numeric_allowed: impl Fn(u32) -> bool,
    quote_single: bool,
) -> String {
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'&' || i + 3 >= b.len() {
            let length = s[i..].chars().next().map_or(1, char::len_utf8);
            out.push_str(&s[i..i + length]);
            i += length;
            continue;
        }
        let decoded = if b[i + 1] == b'#' {
            numeric_entity(&b[i + 2..]).and_then(|(code, end)| {
                let c = char::from_u32(code).filter(|_| numeric_allowed(code))?;
                Some((c, i + 2 + end))
            })
        } else {
            let length = b[i + 1..]
                .iter()
                .take_while(|c| c.is_ascii_alphanumeric())
                .count();
            (length > 0 && b.get(i + 1 + length) == Some(&b';'))
                .then(|| named(&s[i + 1..i + 1 + length]).map(|c| (c, i + 1 + length)))
                .flatten()
        };
        match decoded {
            Some((c, end)) if c != '\'' || quote_single => {
                out.push(c);
                i = end + 1;
            }
            _ => {
                out.push('&');
                i += 1;
            }
        }
    }
    out
}

/// `strip_tags()` without allowed tags (`php_strip_tags_ex()`).
pub fn strip_tags(s: &str) -> String {
    let buf = s.as_bytes();
    let at = |i: usize| buf.get(i).copied().unwrap_or(0);
    let mut out: Vec<u8> = Vec::with_capacity(buf.len());
    let mut p = 0;
    let (mut depth, mut in_q, mut br) = (0usize, 0u8, 0i32);
    let mut lc = 0u8;
    let mut is_xml = false;
    let mut state = 0;
    while p < buf.len() {
        let c = buf[p];
        match state {
            0 => match c {
                0 => {}
                b'<' if in_q != 0 => {}
                b'<' => {
                    if at(p + 1).is_ascii_whitespace() || at(p + 1) == 0x0B {
                        out.push(c);
                    } else {
                        lc = b'<';
                        state = 1;
                    }
                }
                b'>' if depth > 0 => depth -= 1,
                b'>' if in_q != 0 => {}
                _ => out.push(c),
            },
            1 => match c {
                0 => {}
                b'<' if in_q != 0 => {}
                b'<' => {
                    if !(at(p + 1).is_ascii_whitespace() || at(p + 1) == 0x0B) {
                        depth += 1;
                    }
                }
                b'>' if depth > 0 => depth -= 1,
                b'>' if in_q != 0 => {}
                b'>' => {
                    lc = b'>';
                    if !(is_xml && p >= 1 && buf[p - 1] == b'-') {
                        in_q = 0;
                        state = 0;
                        is_xml = false;
                    }
                }
                b'"' | b'\'' => {
                    if p != 0 && (in_q == 0 || c == in_q) {
                        in_q = if in_q != 0 { 0 } else { c };
                    }
                }
                b'!' if p >= 1 && buf[p - 1] == b'<' => {
                    state = 3;
                    lc = c;
                }
                b'?' if p >= 1 && buf[p - 1] == b'<' => {
                    br = 0;
                    state = 2;
                }
                _ => {}
            },
            2 => match c {
                b'(' if lc != b'"' && lc != b'\'' => {
                    lc = b'(';
                    br += 1;
                }
                b')' if lc != b'"' && lc != b'\'' => {
                    lc = b')';
                    br -= 1;
                }
                b'>' if depth > 0 => depth -= 1,
                b'>' if in_q != 0 => {}
                b'>' => {
                    if br == 0 && p >= 1 && lc != b'"' && buf[p - 1] == b'?' {
                        in_q = 0;
                        state = 0;
                    }
                }
                b'"' | b'\'' => {
                    if p >= 1 && buf[p - 1] != b'\\' {
                        if lc == c {
                            lc = 0;
                        } else if lc != b'\\' {
                            lc = c;
                        }
                        if p != 0 && (in_q == 0 || c == in_q) {
                            in_q = if in_q != 0 { 0 } else { c };
                        }
                    }
                }
                b'l' | b'L'
                    if p > 4
                        && buf[p - 1].eq_ignore_ascii_case(&b'm')
                        && buf[p - 2].eq_ignore_ascii_case(&b'x')
                        && buf[p - 3] == b'?'
                        && buf[p - 4] == b'<' =>
                {
                    state = 1;
                    is_xml = true;
                }
                _ => {}
            },
            3 => match c {
                b'>' if depth > 0 => depth -= 1,
                b'>' if in_q != 0 => {}
                b'>' => {
                    in_q = 0;
                    state = 0;
                }
                b'"' | b'\'' => {
                    if p != 0 && buf[p - 1] != b'\\' && (in_q == 0 || c == in_q) {
                        in_q = if in_q != 0 { 0 } else { c };
                    }
                }
                b'-' => {
                    if p >= 2 && buf[p - 1] == b'-' && buf[p - 2] == b'!' {
                        state = 4;
                    }
                }
                b'E' | b'e' if p > 6 && buf[p - 6..p].eq_ignore_ascii_case(b"doctyp") => state = 1,
                _ => {}
            },
            _ => {
                if c == b'>' && in_q == 0 && p >= 2 && buf[p - 1] == b'-' && buf[p - 2] == b'-' {
                    in_q = 0;
                    state = 0;
                }
            }
        }
        p += 1;
    }
    String::from_utf8(out).unwrap_or_default()
}

/// `nl2br()`: inserts a break before every "\r\n", "\n\r", "\n" and "\r".
pub fn nl2br(s: &str, is_xhtml: bool) -> String {
    let tag = if is_xhtml { "<br />" } else { "<br>" };
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    let mut last = 0;
    while i < b.len() {
        if b[i] == b'\r' || b[i] == b'\n' {
            out.push_str(&s[last..i]);
            out.push_str(tag);
            let pair = i + 1 < b.len()
                && ((b[i] == b'\r' && b[i + 1] == b'\n') || (b[i] == b'\n' && b[i + 1] == b'\r'));
            let end = if pair { i + 2 } else { i + 1 };
            out.push_str(&s[i..end]);
            i = end;
            last = end;
        } else {
            i += 1;
        }
    }
    out.push_str(&s[last..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes() {
        assert_eq!(
            htmlspecialchars("<a href=\"x\">'&amp;", true, true),
            "&lt;a href=&quot;x&quot;&gt;&#039;&amp;amp;"
        );
        assert_eq!(
            htmlspecialchars("&amp; &foo; &#039; &#x110000; 'x'", false, false),
            "&amp; &amp;foo; &#039; &amp;#x110000; 'x'"
        );
    }

    #[test]
    fn strips_tags() {
        assert_eq!(
            strip_tags("<p>Hello <b>World</b></p> < 5"),
            "Hello World < 5"
        );
        assert_eq!(strip_tags("a<!-- c -->b<?php echo 1; ?>c"), "abc");
    }

    #[test]
    fn decodes() {
        assert_eq!(
            html_entity_decode_compat("&auml;&amp;&#039;&quot;&#65;"),
            "ä&&#039;\"A"
        );
        assert_eq!(
            htmlspecialchars_decode_html5("&lt;&apos;&auml;"),
            "<'&auml;"
        );
    }
}
