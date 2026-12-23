//! The parts of `GeneralUtility`, `MathUtility`, `PathUtility` and `HttpUtility` the HTML
//! classes use.

use typo3_php::{Array, Key, Value};

use crate::value;

/// `GeneralUtility::trimExplode($delimiter, $string, $removeEmptyValues)`.
pub fn trim_explode(delimiter: &[u8], string: &[u8], remove_empty: bool) -> Vec<Vec<u8>> {
    typo3_php::string::explode(delimiter, string, i64::MAX)
        .unwrap_or_default()
        .into_iter()
        .filter(|item| !remove_empty || !typo3_php::string::trim(item).is_empty())
        .map(|item| typo3_php::string::trim(&item).to_vec())
        .collect()
}

/// `GeneralUtility::inList($list, $item)`.
pub fn in_list(list: &[u8], item: &[u8]) -> bool {
    let mut haystack = b",".to_vec();
    haystack.extend_from_slice(list);
    haystack.push(b',');
    let mut needle = b",".to_vec();
    needle.extend_from_slice(item);
    needle.push(b',');
    typo3_php::string::find(&haystack, &needle, 0).is_some()
}

/// `MathUtility::canBeInterpretedAsInteger($var)`.
pub fn can_be_interpreted_as_integer(var: &Value) -> bool {
    match var {
        Value::Int(_) => true,
        Value::Bool(b) => *b,
        Value::String(s) => value::int(var).to_string().as_bytes() == s.as_slice(),
        Value::Float(f) => {
            !f.is_nan() && value::int(var).to_string() == typo3_php::php::float_to_string(*f)
        }
        _ => false,
    }
}

/// `MathUtility::forceIntegerInRange($theInt, $min, $max, $defaultValue)`.
pub fn force_integer_in_range(the_int: &Value, min: i64, max: i64, default: i64) -> i64 {
    let mut the_int = value::int(the_int);
    if default != 0 && the_int == 0 {
        the_int = default;
    }
    if the_int < min {
        the_int = min;
    }
    if the_int > max {
        the_int = max;
    }
    the_int
}

/// `GeneralUtility::implodeAttributes($arr, $xhtmlSafe, $keepBlankAttributes)`.
pub fn implode_attributes(attributes: &Array, xhtml_safe: bool, keep_blank: bool) -> Vec<u8> {
    let mut attributes = attributes.clone();
    if xhtml_safe {
        let mut safe = Array::new();
        for (name, attribute_value) in attributes.iter() {
            let name = value::string(&name.to_value()).to_ascii_lowercase();
            let key = Key::from_bytes(&name);
            if safe.get(&key).is_none() {
                let mut warnings = Vec::new();
                safe.insert(
                    key,
                    Value::String(typo3_php::string::htmlspecialchars(
                        &value::string(attribute_value),
                        typo3_php::string::ENT_DEFAULT | typo3_php::string::ENT_QUOTES,
                        b"UTF-8",
                        true,
                        &mut typo3_php::Warnings(&mut warnings),
                    )),
                );
            }
        }
        attributes = safe;
    }
    let mut list: Vec<Vec<u8>> = Vec::new();
    for (name, attribute_value) in attributes.iter() {
        let attribute_value = value::string(attribute_value);
        if !attribute_value.is_empty() || keep_blank {
            let mut item = value::string(&name.to_value());
            item.extend_from_slice(b"=\"");
            item.extend_from_slice(&attribute_value);
            item.push(b'"');
            list.push(item);
        }
    }
    list.join(&b' ')
}

/// `HttpUtility::buildUrl($urlParts)`.
pub fn build_url(parts: &typo3_php::url::UrlParts) -> Vec<u8> {
    let mut url = Vec::new();
    if let Some(scheme) = &parts.scheme {
        url.extend_from_slice(scheme);
        url.extend_from_slice(b"://");
    }
    if let Some(user) = &parts.user {
        url.extend_from_slice(user);
        if let Some(pass) = &parts.pass {
            url.push(b':');
            url.extend_from_slice(pass);
        }
        url.push(b'@');
    }
    if let Some(host) = &parts.host {
        url.extend_from_slice(host);
    }
    if let Some(port) = parts.port {
        url.push(b':');
        url.extend_from_slice(port.to_string().as_bytes());
    }
    if let Some(path) = &parts.path {
        url.extend_from_slice(path);
    }
    if let Some(query) = &parts.query {
        url.push(b'?');
        url.extend_from_slice(query);
    }
    if let Some(fragment) = &parts.fragment {
        url.push(b'#');
        url.extend_from_slice(fragment);
    }
    url
}

/// `GeneralUtility::isValidUrl($url)`: hosts outside ASCII need `idn_to_ascii()`, which is not
/// ported.
pub fn is_valid_url(url: &[u8]) -> Result<bool, crate::Error> {
    let Some(parsed) = typo3_php::url::parse_url(url) else {
        return Ok(false);
    };
    let Some(scheme) = parsed.scheme.clone() else {
        return Ok(false);
    };
    let mut url = url.to_vec();
    let mut prefix = scheme.clone();
    prefix.extend_from_slice(b"://");
    if !url.starts_with(&prefix) {
        let mut search = scheme.clone();
        search.push(b':');
        url = typo3_php::string::replace_all(&url, &search, &prefix);
    }
    if build_url(&parsed) != url {
        return Ok(false);
    }
    if let Some(host) = &parsed.host
        && !host
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-'))
    {
        let is_http = matches!(&scheme.to_ascii_lowercase()[..], b"http" | b"https");
        if is_http && host.is_ascii() && !host.starts_with(b"[") {
            // `filter_var()` refuses such hosts of these schemes.
            return Ok(false);
        }
        return Err(crate::Error::unsupported(
            "idn_to_ascii() (ext-intl) in GeneralUtility::isValidUrl()",
        ));
    }
    Ok(typo3_php::url::filter_validate_url(&build_url(&parsed)))
}

/// `GeneralUtility::isOnCurrentHost($url, $request)` with the request host of the
/// normalized parameters.
pub fn is_on_current_host(url: &[u8], request_host: &[u8]) -> bool {
    let mut haystack = url.to_vec();
    haystack.push(b'/');
    let mut needle = request_host.to_vec();
    needle.push(b'/');
    haystack.len() >= needle.len() && haystack[..needle.len()].eq_ignore_ascii_case(&needle)
}

/// What `GeneralUtility::sanitizeLocalUrl()` reads of the request and the instance.
pub struct LocalUrlContext<'a> {
    pub site_url: &'a str,
    pub site_path: &'a str,
    pub script_name: &'a str,
    pub project_path: &'a str,
    /// `$GLOBALS['TYPO3_CONF_VARS']['BE']['lockRootPath']`.
    pub lock_root_paths: Vec<Vec<u8>>,
}

/// `GeneralUtility::sanitizeLocalUrl($url, $request)`: the URL if it stays in this TYPO3
/// installation, else an empty one.
pub fn sanitize_local_url<'u>(
    url: &'u str,
    context: &LocalUrlContext<'_>,
) -> Result<&'u str, crate::Error> {
    let valid = |c: u8| c.is_ascii_alphanumeric() || b"%:/?#[]@!$&'()*+,;=-._~".contains(&c);
    if url == "0" || !url.bytes().all(valid) {
        return Ok("");
    }
    let decoded = typo3_php::url::rawurldecode(url.as_bytes());
    if decoded.first().is_none_or(|c| b" \t\x0b".contains(c)) {
        return Ok("");
    }
    if is_local_url(&decoded, context)? && is_local_url(url.as_bytes(), context)? {
        return Ok(url);
    }
    Ok("")
}

/// `GeneralUtility::isLocalUrl()`.
fn is_local_url(url: &[u8], context: &LocalUrlContext<'_>) -> Result<bool, crate::Error> {
    let site_path = context.site_path.as_bytes();
    let Some(parsed) = typo3_php::url::parse_url(url) else {
        return Ok(false);
    };
    if is_valid_url(url)? {
        let site = typo3_php::url::parse_url(context.site_url.as_bytes());
        let same = |a: &Option<Vec<u8>>, b: &Option<Vec<u8>>| match (a, b) {
            (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
            _ => false,
        };
        return Ok(site.is_some_and(|site| {
            parsed.user.is_none()
                && parsed.pass.is_none()
                && same(&parsed.scheme, &site.scheme)
                && same(&parsed.host, &site.host)
                && parsed.port == site.port
                && parsed.path.unwrap_or_default().starts_with(site_path)
        }));
    }
    // Browsers ignore leading controls and tabs and newlines anywhere, and take a backslash for
    // a slash.
    let slashes = url
        .iter()
        .skip_while(|c| **c <= b' ')
        .filter(|c| !b"\t\n\r".contains(c))
        .take_while(|c| b"/\\".contains(c));
    if slashes.count() > 1 {
        return Ok(false);
    }
    let project_path = context.project_path.as_bytes();
    if is_allowed_abs_path(url, project_path, &context.lock_root_paths) {
        return Ok(true);
    }
    if url.starts_with(b"/") {
        return Ok(resolve_back_path(url).starts_with(site_path));
    }
    let script_name = context.script_name.as_bytes();
    let directory = typo3_php::string::rfind(script_name, b"/").unwrap_or(0);
    let path = [&script_name[..directory], b"/", url].concat();
    Ok(parsed.scheme.is_none_or(|scheme| scheme.is_empty())
        && !url.iter().any(|c| b"*:|\"<>".contains(c))
        && typo3_php::string::find(url, b"\\\\", 0).is_none()
        && resolve_back_path(&path).starts_with(site_path))
}

/// `GeneralUtility::resolveBackPath($pathStr)`.
fn resolve_back_path(path: &[u8]) -> Vec<u8> {
    let mut output: Vec<&[u8]> = Vec::new();
    let mut depth = 0;
    for part in path.split(|c| *c == b'/') {
        if part != b".." {
            depth += 1;
        } else if depth > 0 {
            output.pop();
            depth -= 1;
            continue;
        }
        output.push(part);
    }
    output.join(&b'/')
}

/// `PathUtility::isAbsolutePath($path)` on a POSIX system.
pub fn is_absolute_path(path: &[u8]) -> bool {
    path.starts_with(b"/")
}

/// `PathUtility::hasProtocolAndScheme($path)`.
pub fn has_protocol_and_scheme(path: &[u8]) -> bool {
    path.starts_with(b"//") || typo3_php::string::find(path, b"://", 0).is_some_and(|p| p > 0)
}

/// `GeneralUtility::validPathStr($theFile)`.
pub fn valid_path_str(path: &[u8]) -> bool {
    typo3_php::string::find(path, b"//", 0).is_none()
        && !path.contains(&b'\\')
        && matches!(
            typo3_php::pcre::preg_match(br"#(?:^\.\.|/\.\./|[[:cntrl:]])#u", path),
            Ok(None)
        )
}

/// `GeneralUtility::isAllowedAbsPath($path)` with the project path and
/// `$GLOBALS['TYPO3_CONF_VARS']['BE']['lockRootPath']`.
pub fn is_allowed_abs_path(path: &[u8], project_path: &[u8], lock_root_paths: &[Vec<u8>]) -> bool {
    let sanitize = |path: &[u8]| {
        let end = path.len() - path.iter().rev().take_while(|c| **c == b'/').count();
        let mut sanitized = path[..end].to_vec();
        sanitized.push(b'/');
        sanitized
    };
    let path = sanitize(path);
    let mut project = project_path.to_vec();
    project.push(b'/');
    is_absolute_path(&path)
        && valid_path_str(&path)
        && (path.starts_with(&project)
            || lock_root_paths.iter().any(|allowed| {
                let allowed = typo3_php::string::trim(allowed);
                !allowed.is_empty() && path.starts_with(&sanitize(allowed))
            }))
}

/// `GeneralUtility::validEmail($email)` for common addresses: the RFC validation of
/// egulias/email-validator approximated by a dot-atom or quoted local part and a domain of
/// labels or an address literal (like the soft reference parser of the DataHandler port).
pub fn valid_email(email: &[u8]) -> bool {
    let Ok(email) = std::str::from_utf8(email) else {
        return false;
    };
    if email.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0b']) != email || !email.contains('@') {
        return false;
    }
    let Some((local, domain)) = email.rsplit_once('@') else {
        return false;
    };
    if local.is_empty() || domain.is_empty() {
        return false;
    }
    let atom = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_alphanumeric() || "!#$%&'*+-/=?^_`{|}~".contains(c))
    };
    let local_valid = (local.len() > 1 && local.starts_with('"') && local.ends_with('"'))
        || local.split('.').all(atom);
    let domain_valid = (domain.starts_with('[') && domain.ends_with(']'))
        || domain.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.chars().all(|c| c.is_alphanumeric() || c == '-')
        });
    local_valid && domain_valid
}
