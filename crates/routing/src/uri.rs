//! `Uri::withPath()`, `withQuery()` and `withFragment()` for the `Uri` of `typo3-site`.

use typo3_site::uri::Uri;

use crate::Error;
use crate::php::rawurlencode;

/// Runs of bytes outside `allowed` are encoded, so is "%" not starting an escape sequence.
fn encode_disallowed(value: &str, allowed: impl Fn(u8) -> bool) -> String {
    let bytes = value.as_bytes();
    let mut out = String::new();
    let mut run_start: Option<usize> = None;
    let flush = |out: &mut String, run_start: &mut Option<usize>, end: usize| {
        if let Some(start) = run_start.take() {
            out.push_str(&rawurlencode(&bytes[start..end]));
        }
    };
    for (index, &byte) in bytes.iter().enumerate() {
        if byte == b'%' {
            flush(&mut out, &mut run_start, index);
            let escape = index + 2 < bytes.len()
                && bytes[index + 1].is_ascii_hexdigit()
                && bytes[index + 2].is_ascii_hexdigit();
            out.push_str(if escape { "%" } else { "%25" });
        } else if allowed(byte) {
            flush(&mut out, &mut run_start, index);
            out.push(byte as char);
        } else if run_start.is_none() {
            run_start = Some(index);
        }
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

/// `withPath()`.
pub(crate) fn with_path(uri: &Uri, path: &str) -> Result<Uri, Error> {
    if path.contains('?') {
        return Err(Error::new(
            "InvalidArgumentException",
            1436717330,
            "Invalid path provided. Must not contain a query string.",
        ));
    }
    if path.contains('#') {
        return Err(Error::new(
            "InvalidArgumentException",
            1436717332,
            "Invalid path provided; must not contain a URI fragment",
        ));
    }
    let mut uri = uri.clone();
    uri.path = sanitize_path(path);
    Ok(uri)
}

/// `withQuery()`.
pub(crate) fn with_query(uri: &Uri, query: &str) -> Result<Uri, Error> {
    if query.contains('#') {
        return Err(Error::new(
            "InvalidArgumentException",
            1436717336,
            "Query string must not include a URI fragment.",
        ));
    }
    let mut uri = uri.clone();
    uri.query = sanitize_query(query);
    Ok(uri)
}

/// `withFragment()`.
pub(crate) fn with_fragment(uri: &Uri, fragment: &str) -> Uri {
    let mut uri = uri.clone();
    let fragment = if !fragment.is_empty() && fragment != "0" {
        fragment.strip_prefix('#').unwrap_or(fragment)
    } else {
        fragment
    };
    uri.fragment = sanitize_query_or_fragment(fragment);
    uri
}
