//! What `Sanitizer` checks and removes before libxml2 sees a document.

use std::sync::LazyLock;

use regex::bytes::Regex;

const MAX_ATTRIBUTES: usize = 4096;

fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    let rest = haystack.get(from..)?;
    let position = rest.windows(needle.len()).position(|part| part == needle)?;
    Some(from + position)
}

/// `stripPhpTags()`.
pub fn strip_php_tags(dirty: &[u8]) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::with_capacity(dirty.len());
    // Where the first open tag of the line and its content start
    let mut open: Option<(usize, usize)> = None;
    for &byte in dirty {
        out.push(byte);
        let size = out.len();
        match (byte, open) {
            (b'\n', _) => open = None,
            (b'>', Some((start, content))) => {
                if size - 2 > content && out[size - 2] == b'?' {
                    out.truncate(start);
                    open = None;
                }
            }
            (b'p' | b'P', None) if size >= 5 && out[size - 5..].eq_ignore_ascii_case(b"<?php") => {
                open = Some((size - 5, size));
            }
            (b'=', None) if out.ends_with(b"<?=") => open = Some((size - 3, size)),
            _ => {}
        }
    }
    out
}

/// `removeDoctype()`; `None` if there is still one.
pub fn remove_doctype(dirty: &[u8]) -> Option<Vec<u8>> {
    const START: &[u8] = b"<!doctype";
    let lower = dirty.to_ascii_lowercase();
    let mut out = Vec::with_capacity(dirty.len());
    let mut offset = 0;
    while let Some(start) = find(&lower, START, offset) {
        out.extend_from_slice(&dirty[offset..start]);
        let mut index = start + START.len();
        let mut depth = 0_usize;
        while index < dirty.len() {
            let byte = dirty[index];
            if dirty[index..].starts_with(b"<!--") {
                index = find(dirty, b"-->", index + 4).map_or(dirty.len(), |end| end + 3);
                continue;
            }
            match byte {
                b'"' | b'\'' => {
                    index = find(dirty, &[byte], index + 1).unwrap_or(dirty.len());
                }
                b'[' => depth += 1,
                b']' => depth = depth.saturating_sub(1),
                b'>' if depth == 0 => {
                    index += 1;
                    break;
                }
                _ => {}
            }
            index += 1;
        }
        offset = index.min(dirty.len());
    }
    out.extend_from_slice(&dirty[offset..]);
    find(&out.to_ascii_lowercase(), START, 0)
        .is_none()
        .then_some(out)
}

/// `hasInternalDtdSubset()`.
pub fn has_internal_subset(markup: &[u8]) -> bool {
    let lower = markup.to_ascii_lowercase();
    let mut offset = 0;
    while let Some(start) = find(&lower, b"<!doctype", offset) {
        let mut index = start + 9;
        loop {
            match markup.get(index) {
                None => return false,
                Some(b'[') => return true,
                Some(b'>') => break,
                Some(quote @ (b'"' | b'\'')) => match find(markup, &[*quote], index + 1) {
                    Some(end) => index = end + 1,
                    None => return false,
                },
                Some(_) => index += 1,
            }
        }
        offset = index + 1;
    }
    false
}

/// `hasElementWithTooManyAttributes()`.
pub fn has_too_many_attributes(markup: &[u8]) -> bool {
    let mut offset = 0;
    while let Some(start) = find(markup, b"<", offset) {
        let next = start + 1;
        let rest = &markup[next..];
        let skip_to: Option<&[u8]> = if rest.starts_with(b"!--") {
            Some(b"-->")
        } else if rest.starts_with(b"![CDATA[") {
            Some(b"]]>")
        } else if rest.starts_with(b"?") {
            Some(b"?>")
        } else if rest.starts_with(b"!") || rest.starts_with(b"/") {
            Some(b">")
        } else {
            None
        };
        if let Some(end) = skip_to {
            match find(markup, end, next) {
                Some(position) => offset = position + end.len(),
                None => return false,
            }
            continue;
        }
        let mut attributes = 0;
        let mut index = next;
        loop {
            match markup.get(index) {
                None => return false,
                Some(b'>') => break,
                Some(b'=') => {
                    attributes += 1;
                    if attributes > MAX_ATTRIBUTES {
                        return true;
                    }
                }
                Some(quote @ (b'"' | b'\'')) => match find(markup, &[*quote], index + 1) {
                    Some(end) => index = end,
                    None => return false,
                },
                Some(_) => {}
            }
            index += 1;
        }
        offset = index + 1;
    }
    false
}

/// `findDeclaredEncoding()`.
pub fn declared_encoding(markup: &[u8]) -> Option<String> {
    static ENCODING: LazyLock<Regex> = LazyLock::new(|| {
        let pattern = r#"(?-u)\bencoding\s*=\s*(?:"([^"']*)"|'([^"']*)')"#;
        Regex::new(pattern).expect("valid pattern")
    });
    let start = markup
        .iter()
        .position(|byte| !b"\xef\xbb\xbf".contains(byte))?;
    if !markup[start..].starts_with(b"<?xml") {
        return None;
    }
    let end = find(markup, b"?>", 0).unwrap_or(200).min(markup.len());
    let found = ENCODING.captures(&markup[..end])?;
    let encoding = found.get(1).or(found.get(2))?;
    Some(String::from_utf8_lossy(encoding.as_bytes()).into_owned())
}

/// `isAsciiCompatibleEncoding()`.
pub fn is_ascii_compatible(encoding: &str) -> bool {
    static NAMES: LazyLock<Regex> = LazyLock::new(|| {
        let pattern = concat!(
            r"(?i-u)^(?:utf-?8|(?:us-)?ascii|iso[-_]?8859[-_]?\d+|iso[-_]?646[-_\w]*|latin-?\d+|l\d",
            r"|(?:windows|cp)-?(?:125\d|874|932|936|949|950)|koi8-?[ru]|shift[-_]?jis|sjis|windows-31j",
            r"|euc-?(?:jp|kr|cn|tw)|gb2312|gbk|gb18030|big5(?:-hkscs)?|tis-?620)$",
        );
        Regex::new(pattern).expect("valid pattern")
    });
    NAMES.is_match(encoding.as_bytes())
}
