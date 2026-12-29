//! What `Sanitizer` finds and removes in CSS and URLs. Everything works on bytes like the original.

use std::sync::LazyLock;

use regex::bytes::Regex;

/// Patterns without Unicode, so that only ASCII letters have two cases.
macro_rules! pattern {
    ($($pattern:expr),+) => {{
        static PATTERN: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(concat!("(?-u)", $($pattern),+)).expect("valid pattern"));
        &*PATTERN
    }};
}

macro_rules! remote_url {
    () => {
        r"(?:(?:https?|ftp|file):|[/\\]{2})"
    };
}

/// `strpos()`.
pub fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    let rest = haystack.get(from..)?;
    let position = rest.windows(needle.len()).position(|part| part == needle)?;
    Some(from + position)
}

/// `isHrefSafeValue()`.
pub fn is_safe_href(value: &str) -> bool {
    const SAFE: &[&str] = &[
        "#",
        "/",
        "https://",
        "http://",
        "data:image/png",
        "data:image/gif",
        "data:image/jpg",
        "data:image/jpe",
        "data:image/pjp",
        "data:img/png",
        "data:img/gif",
        "data:img/jpg",
        "data:img/jpe",
        "data:img/pjp",
    ];
    value.is_empty() || value == "0" || SAFE.iter().any(|start| value.starts_with(start))
}

fn without_controls(value: &[u8]) -> Vec<u8> {
    let is_control = |byte: &u8| *byte < 0x20 || *byte == 0x7f;
    value.iter().copied().filter(|b| !is_control(b)).collect()
}

/// `hasUnsafeUrlScheme()`.
pub fn has_unsafe_url_scheme(value: &str, is_list: bool) -> bool {
    let value = without_controls(value.as_bytes());
    let list = pattern!(r"(?i)(?:^|,)\s*(?:(?:java|vb)script:|data:)");
    let single = pattern!(r"(?i)^\s*(?:(?:java|vb)script:|data:)");
    let pattern = if is_list { list } else { single };
    // Data URLs of images are allowed
    pattern.find_iter(&value).any(|found| {
        let rest = &value[found.end()..];
        let is_image = rest.len() >= 6 && rest[..6].eq_ignore_ascii_case(b"image/");
        !(found.as_bytes().to_ascii_lowercase().ends_with(b"data:") && is_image)
    })
}

/// `hasRemoteReference()` and `isRemoteUrl()`.
fn is_remote(value: &str) -> bool {
    let printable: Vec<u8> = value
        .bytes()
        .filter(|b| (b' '..=b'~').contains(b))
        .collect();
    let value = printable.trim_ascii();
    pattern!(r#"(?i)url\(\s*['"]?\s*"#, remote_url!()).is_match(value)
        || pattern!(r#"(?i)@import\s+(?:url\(\s*)?['"]?\s*"#, remote_url!()).is_match(value)
        || pattern!(r"(?i)^\s*", remote_url!()).is_match(value)
}

/// Whether `removeRemoteReferences` removes an attribute with this value.
pub fn is_remote_attribute(name: &str, value: &str) -> bool {
    let css = value.as_bytes();
    if is_remote(value) || has_remote_css(css) || name == "srcset" {
        return true;
    }
    let normalized = normalize(css);
    name == "style" && strip_tokens(&normalized) != normalized
}

/// `stripRemoteCssReferences()`.
pub fn strip_remote(css: &[u8]) -> Vec<u8> {
    let normalized = normalize(css);
    let stripped = strip_tokens(&normalized);
    let result = match stripped != normalized && normalized != css {
        true => stripped,
        false => strip_tokens(css),
    };
    match has_remote_css(&result) {
        true => Vec::new(),
        false => result,
    }
}

/// `hasRemoteCssReference()`.
fn has_remote_css(css: &[u8]) -> bool {
    let decoded = without_controls(&decode_escapes(css));
    strip_tokens(&decoded) != decoded
}

/// `stripRemoteCssTokens()`.
fn strip_tokens(css: &[u8]) -> Vec<u8> {
    let urls = pattern!(r#"(?i)url\(\s*['"]?\s*"#, remote_url!(), r"[^)}\r\n]*\)?");
    let css = urls.replace_all(css, &b""[..]);
    let css = pattern!(r"(?i)@import\b[^;]*;?").replace_all(&css, &b""[..]);
    let css = strip_image_sets(&css);
    empty_remote_strings(&css)
}

/// Quoted strings that start with a remote URL become empty ones.
fn empty_remote_strings(css: &[u8]) -> Vec<u8> {
    let strings = pattern!(
        r#"(?is)(['"])\s*"#,
        remote_url!(),
        r#"(?:[^'"\\\r\n]|\\.)*"#
    );
    let mut out = Vec::with_capacity(css.len());
    let mut offset = 0;
    while let Some(found) = strings.find_at(css, offset) {
        let quote = css[found.start()];
        out.extend_from_slice(&css[offset..found.start()]);
        out.extend_from_slice(&[quote, quote]);
        offset = found.end() + usize::from(css.get(found.end()) == Some(&quote));
    }
    out.extend_from_slice(&css[offset..]);
    out
}

/// `stripRemoteImageSets()`.
fn strip_image_sets(css: &[u8]) -> Vec<u8> {
    let lower = css.to_ascii_lowercase();
    let mut out = Vec::with_capacity(css.len());
    let mut offset = 0;
    while let Some(start) = find(&lower, b"image-set", offset) {
        let mut cursor = start + 9;
        while css
            .get(cursor)
            .is_some_and(|byte| b" \t\n\r\x0c\x0b".contains(byte))
        {
            cursor += 1;
        }
        if css.get(cursor) != Some(&b'(') {
            out.extend_from_slice(&css[offset..cursor]);
            offset = cursor;
            continue;
        }
        let end = function_end(css, cursor + 1);
        if !has_quoted_remote_url(css, cursor + 1, end) {
            out.extend_from_slice(&css[offset..end]);
            offset = end;
            continue;
        }
        let has_prefix = start >= offset + 8 && &lower[start - 8..start] == b"-webkit-";
        let remove_from = if has_prefix { start - 8 } else { start };
        out.extend_from_slice(&css[offset..remove_from]);
        offset = end + usize::from(css.get(end) == Some(&b')'));
    }
    out.extend_from_slice(&css[offset..]);
    out
}

/// `findCssFunctionEnd()`.
fn function_end(css: &[u8], from: usize) -> usize {
    let mut depth = 1;
    let mut index = from;
    while index < css.len() {
        match css[index] {
            b'\\' => index += 1,
            b'/' if css.get(index + 1) == Some(&b'*') => match find(css, b"*/", index + 2) {
                Some(end) => index = end + 1,
                None => return css.len(),
            },
            quote @ (b'"' | b'\'') => {
                index += 1;
                while index < css.len() && css[index] != quote && css[index] != b'\n' {
                    index += if css[index] == b'\\' { 2 } else { 1 };
                }
            }
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return index;
                }
            }
            _ => {}
        }
        index += 1;
    }
    css.len()
}

/// `hasQuotedRemoteUrl()`.
fn has_quoted_remote_url(css: &[u8], from: usize, to: usize) -> bool {
    let is_quote = |index: &usize| matches!(css[*index], b'"' | b'\'');
    (from..to)
        .filter(is_quote)
        .any(|quote| pattern!(r"(?i)^\s*", remote_url!()).is_match(&css[quote + 1..]))
}

/// `normalizeCss()`.
fn normalize(css: &[u8]) -> Vec<u8> {
    let css = decode_escapes(css);
    let mut out = Vec::with_capacity(css.len());
    let mut offset = 0;
    while let Some(start) = find(&css, b"/*", offset) {
        out.extend_from_slice(&css[offset..start]);
        out.push(b' ');
        match find(&css, b"*/", start + 2) {
            Some(end) => offset = end + 2,
            None => return out,
        }
    }
    out.extend_from_slice(&css[offset..]);
    out
}

/// `decodeCssEscapes()`.
fn decode_escapes(css: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(css.len());
    let mut index = 0;
    while index < css.len() {
        let next = css.get(index + 1);
        let (b'\\', Some(&next)) = (css[index], next) else {
            out.push(css[index]);
            index += 1;
            continue;
        };
        index += 1;
        let line_break = |index: usize| match css.get(index) {
            Some(b'\r') if css.get(index + 1) == Some(&b'\n') => 2,
            Some(b'\r' | b'\n' | b'\x0c') => 1,
            _ => 0,
        };
        let digits = css[index..].iter().take(6);
        let digits = digits.take_while(|byte| byte.is_ascii_hexdigit()).count();
        if digits > 0 {
            let code = css[index..index + digits].iter().fold(0, |code, digit| {
                code * 16 + char::from(*digit).to_digit(16).unwrap_or(0)
            });
            let character = char::from_u32(code).filter(|character| *character != '\0');
            let character = character.unwrap_or('\u{fffd}');
            out.extend_from_slice(character.encode_utf8(&mut [0; 4]).as_bytes());
            index += digits;
            index += match css.get(index) {
                Some(b' ' | b'\t') => 1,
                _ => line_break(index),
            };
        } else if line_break(index) > 0 {
            index += line_break(index);
        } else {
            out.push(next);
            index += 1;
        }
    }
    out
}
