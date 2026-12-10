//! The part of `PageTypeLinkResolver::resolveTypolinkParts()` PageRepository uses: whether
//! the `link` of a page of doktype "Link" points to a page, and to which.
//!
//! Ported: `TypoLinkCodecService::decode()` (the URL part), `LinkService::resolve()` and
//! the page branch of `LegacyLinkNotationConverter`. Other link types (files, folders,
//! records, URLs, e-mail, telephone) only report "not a page"; their handlers, the
//! `is_file()` check for links to files in the public folder and the full RFC e-mail
//! validation are not ported.

use typo3_database::Value;

use crate::Error;

/// The `pageuid` of a link of type "page".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PageLink {
    /// `pageuid` is `current`: the link points to the page itself.
    Current,
    /// Any other `pageuid`, cast to int; a missing one is 0.
    Page(i64),
}

const LINK_HANDLERS: [&str; 7] = [
    "page",
    "file",
    "folder",
    "url",
    "email",
    "record",
    "telephone",
];

/// The page a typolink points to, `None` for other link types.
pub(crate) fn resolve(typolink: &str) -> Result<Option<PageLink>, Error> {
    let url = decode_url(typolink);
    if url
        .get(..5)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("t3://"))
    {
        return resolve_urn(&url[5..]);
    }
    let lower = url.to_lowercase();
    if url.starts_with("//")
        || url.find("://").is_some_and(|position| position > 0)
        || lower.starts_with("mailto:")
        || lower.starts_with("tel:")
    {
        return Ok(None);
    }
    resolve_legacy(&url)
}

/// `TypoLinkCodecService::decode()['url']`.
fn decode_url(typolink: &str) -> String {
    let typolink = typo3_core::php::trim(typolink);
    let mut url = String::new();
    let mut chars = typolink.chars().peekable();
    if chars.peek() == Some(&'"') {
        chars.next();
        while let Some(c) = chars.next() {
            match c {
                '\\' => {
                    url.push(c);
                    if let Some(next) = chars.next() {
                        url.push(next);
                    }
                }
                '"' if chars.peek() == Some(&'"') => {
                    chars.next();
                    url.push('"');
                }
                '"' => break,
                _ => url.push(c),
            }
        }
    }
    url.extend(chars.take_while(|&c| c != ' '));
    typo3_core::php::trim(&url.replace("\\\\", "\\").replace("\\\"", "\"")).to_string()
}

/// `LinkService::resolveByStringRepresentation()` for `t3://` links.
fn resolve_urn(rest: &str) -> Result<Option<PageLink>, Error> {
    let rest = rest.split('#').next().unwrap_or_default();
    let (authority, query) = match rest.split_once('?') {
        Some((authority, query)) => (authority, Some(query)),
        None => (rest, None),
    };
    let host = authority
        .split('/')
        .next()
        .unwrap_or_default()
        .split(':')
        .next()
        .unwrap_or_default();
    if !LINK_HANDLERS.contains(&host) {
        return Err(Error::new(
            1460581769,
            format!("LinkHandler for {host} was not registered"),
        ));
    }
    if host != "page" {
        return Ok(None);
    }
    let parameters = parse_query(&html_entity_decode(query.unwrap_or_default()));
    // PageLinkHandler::resolveHandlerData(); parse_str() keeps the last of repeated keys.
    if let Some((_, uid)) = parameters.iter().rev().find(|(key, _)| key == "uid") {
        return Ok(Some(page_uid(uid)));
    }
    Ok(Some(if parameters.is_empty() {
        PageLink::Current
    } else {
        PageLink::Page(0)
    }))
}

/// `LegacyLinkNotationConverter::resolve()`.
fn resolve_legacy(link: &str) -> Result<Option<PageLink>, Error> {
    if rawurldecode(typo3_core::php::trim(link))
        .to_lowercase()
        .starts_with("phar://")
    {
        return Err(Error::new(
            1530030673,
            "phar scheme not allowed as soft reference target",
        ));
    }
    if link.to_lowercase().starts_with("file:")
        || is_email(url_path(link))
        || link.starts_with("tel:")
    {
        return Ok(None);
    }
    if let Some((keyword, value)) = link.split_once(':') {
        let page = typo3_core::php::trim(keyword).to_lowercase() == "page" && !value.is_empty();
        return Ok(page.then_some(PageLink::Page(0)));
    }
    let file_char = link.find('/').unwrap_or(0);
    let url_char = link.find('.').unwrap_or(0);
    let (link, is_id) = match legacy_backend_id(link) {
        Some(id) => (id, true),
        None => (link.to_string(), is_integer_string(link)),
    };
    let mut is_local_file = false;
    let mut contains_slash = false;
    if !is_id {
        let decoded = rawurldecode(&link);
        let root_file = decoded.split('?').next().unwrap_or_default();
        contains_slash = root_file.contains('/');
        let extension = root_file
            .rsplit_once('.')
            .map(|(_, extension)| extension.to_lowercase())
            .unwrap_or_default();
        is_local_file = !contains_slash
            && !typo3_core::php::trim(root_file).is_empty()
            && matches!(extension.as_str(), "php" | "html" | "htm");
    }
    if !is_id && !is_local_file && url_char > 0 && (!contains_slash || url_char < file_char) {
        return Ok(None);
    }
    if contains_slash || is_local_file {
        return Ok(None);
    }
    Ok(Some(page_related_parameters(&link)))
}

/// `LegacyLinkNotationConverter::resolvePageRelatedParameters()['pageuid']`.
fn page_related_parameters(data: &str) -> PageLink {
    let mut data = data.split('#').next().unwrap_or_default();
    if data.contains('?') {
        data = data.split('?').next().unwrap_or_default();
    } else if data.contains('&') {
        data = data.split('&').next().unwrap_or_default();
    }
    let data = data.trim_end_matches(',');
    if data.is_empty() || data == "0" {
        return PageLink::Current;
    }
    let uid = if data.contains(',') {
        data.split(',').next().unwrap_or_default()
    } else if data.contains('/') {
        data.trim_matches('/').split('/').next().unwrap_or_default()
    } else {
        data
    };
    page_uid(uid)
}

fn page_uid(uid: &str) -> PageLink {
    if uid == "current" {
        PageLink::Current
    } else {
        PageLink::Page(Value::Text(uid.to_string()).as_int())
    }
}

/// `MathUtility::canBeInterpretedAsInteger()` of a string.
fn is_integer_string(value: &str) -> bool {
    Value::Text(value.to_string()).as_int().to_string() == value
}

/// The page id of old backend links like `../index.php?id=12`.
fn legacy_backend_id(link: &str) -> Option<String> {
    let chars: Vec<char> = link.chars().collect();
    for start in 0..chars.len() {
        let slash = start + 2;
        if slash >= chars.len()
            || chars[start] == '\n'
            || chars[start + 1] == '\n'
            || chars[slash] != '/'
        {
            continue;
        }
        let rest: String = chars[slash + 1..].iter().collect();
        let rest = rest.strip_prefix("index.php").unwrap_or(&rest);
        if let Some(id) = rest.strip_prefix("?id=") {
            let id: String = id.chars().take_while(|&c| c != '&').collect();
            if !id.is_empty() {
                return Some(id);
            }
        }
    }
    None
}

/// `parse_url($link, PHP_URL_PATH)` for links without scheme.
fn url_path(link: &str) -> &str {
    link.split(['?', '#']).next().unwrap_or_default()
}

/// A plain check in place of `GeneralUtility::validEmail()`.
fn is_email(value: &str) -> bool {
    match value.split_once('@') {
        Some((local, domain)) => {
            !local.is_empty()
                && !domain.is_empty()
                && !domain.contains('@')
                && !value.chars().any(char::is_whitespace)
        }
        None => false,
    }
}

/// `parse_str()` keys and values, without array keys.
fn parse_query(query: &str) -> Vec<(String, String)> {
    query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .filter_map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            let key = urldecode(key)
                .trim_start_matches(' ')
                .replace([' ', '.'], "_");
            (!key.is_empty()).then(|| (key, urldecode(value)))
        })
        .collect()
}

/// `htmlspecialchars_decode()` with `ENT_QUOTES`.
fn html_entity_decode(value: &str) -> String {
    value
        .replace("&quot;", "\"")
        .replace("&#039;", "'")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

fn urldecode(value: &str) -> String {
    rawurldecode(&value.replace('+', " "))
}

fn rawurldecode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(high), Some(low)) = (hex(bytes[i + 1]), hex(bytes[i + 2]))
        {
            decoded.push((high * 16 + low) as u8);
            i += 3;
            continue;
        }
        decoded.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_page_links() {
        assert_eq!(resolve("t3://page?uid=5").unwrap(), Some(PageLink::Page(5)));
        assert_eq!(
            resolve("t3://page?uid=5#c1 _blank").unwrap(),
            Some(PageLink::Page(5))
        );
        assert_eq!(resolve("t3://page").unwrap(), Some(PageLink::Current));
        assert_eq!(
            resolve("t3://page?type=1").unwrap(),
            Some(PageLink::Page(0))
        );
        assert_eq!(resolve("12").unwrap(), Some(PageLink::Page(12)));
        assert_eq!(resolve("#").unwrap(), Some(PageLink::Current));
        assert_eq!(resolve("").unwrap(), Some(PageLink::Current));
        assert_eq!(resolve("https://example.com").unwrap(), None);
        assert_eq!(resolve("example.com").unwrap(), None);
        assert_eq!(resolve("mailto:a@example.com").unwrap(), None);
        assert_eq!(resolve("t3://url?url=https://example.com").unwrap(), None);
        assert_eq!(resolve("t3://unknown").unwrap_err().code, 1460581769);
    }
}
