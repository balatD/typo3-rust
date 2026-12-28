//! `RedirectService::matchRedirect()`: the redirect for a host, path and query.

use typo3_authentication::php::to_int;
use typo3_extbase::Result;
use typo3_php::array::ArrayPath;
use typo3_php::pcre::{PregError, preg_match};
use typo3_php::url::rawurldecode;
use typo3_php::{Array, Key, Value};

use crate::cache::{Services, kind, redirects, uid_of};
use crate::event::BeforeRedirectMatchDomainEvent;

/// `matchRedirect()`: `path` and `query` as they are in the address.
pub(crate) fn match_redirect(
    services: &impl Services,
    domain: &str,
    path: &str,
    query: &str,
) -> Result<Option<Array>> {
    let path = rawurldecode(path.as_bytes());
    let has_query = !query.is_empty() && query != "0";
    for host in [domain, "*"] {
        let event = services
            .events()
            .dispatch(|| BeforeRedirectMatchDomainEvent {
                domain: domain.to_string(),
                path: String::from_utf8_lossy(&path).into_owned(),
                query: query.to_string(),
                match_domain_name: host.to_string(),
                matched_redirect: None,
            })?;
        let given = event.and_then(|event| event.matched_redirect);
        if let Some(redirect) = given.filter(|redirect| !redirect.is_empty()) {
            return Ok(Some(redirect));
        }
        let redirects = redirects(services, host)?;
        let search = Search {
            services,
            redirects: &redirects,
        };
        if has_query && let Some(redirect) = search.with_query(&path, query) {
            return Ok(Some(redirect));
        }
        let flat = [trim_slashes(&path), b"/"].concat();
        if let Some(redirect) = search.active(kind::FLAT, &flat).flatten() {
            return Ok(Some(redirect));
        }
        let mut path_and_query = path.clone();
        if has_query {
            path_and_query.push(b'?');
            path_and_query.extend(query.trim_start_matches('?').bytes());
        }
        let mut found = search.expression(kind::REGEXP_QUERY, &path_and_query, true);
        found = found.or_else(|| search.expression(kind::REGEXP, &path_and_query, true));
        if has_query {
            // Expressions without the query in mind
            found = found.or_else(|| search.expression(kind::REGEXP, &path, false));
        }
        if found.is_some() {
            return Ok(found);
        }
    }
    Ok(None)
}

struct Search<'s, S> {
    services: &'s S,
    redirects: &'s Array,
}

impl<S: Services> Search<'_, S> {
    /// The first active redirect of a source path, `None` if there is none at all.
    fn active(&self, kind: &str, path: &[u8]) -> Option<Option<Array>> {
        let redirects = self.redirects.array_at(&[kind])?;
        let Some(Value::Array(redirects)) = redirects.get(&Key::from_bytes(path)) else {
            return None;
        };
        let time = self.services.access_time();
        let mut redirects = redirects.values().filter_map(|redirect| match redirect {
            Value::Array(redirect) => Some(redirect),
            _ => None,
        });
        Some(
            redirects
                .find(|redirect| is_active(redirect, time))
                .cloned(),
        )
    }

    /// A redirect with a query of its own, with or without a slash before it.
    fn with_query(&self, path: &[u8], query: &str) -> Option<Array> {
        let query = query.trim_start_matches('?');
        // Brackets are encoded in a request, while records may contain them literally
        let literal = replace_ignoring_case(query, &[("%5b", "["), ("%5d", "]")]);
        let mut queries = vec![query.to_string()];
        if literal != query {
            queries.push(literal);
        }
        queries.iter().find_map(|query| {
            let source = |slash: &str| {
                let query = format!("{slash}?{query}");
                [trim_slashes(path), query.as_bytes()].concat()
            };
            let without_slash = self.active(kind::QUERY, &source(""));
            without_slash
                .or_else(|| self.active(kind::QUERY, &source("/")))
                .flatten()
        })
    }

    fn expression(&self, kind: &str, subject: &[u8], reports: bool) -> Option<Array> {
        let redirects = self.redirects.array_at(&[kind])?;
        redirects.keys().find_map(|source| {
            let source = match source {
                Key::Int(number) => number.to_string().into_bytes(),
                Key::String(source) => source.to_vec(),
            };
            match preg_match(&source, subject) {
                Ok(Some(_)) => self.active(kind, &source).flatten(),
                Ok(None) => None,
                Err(error) => {
                    if reports {
                        self.report(kind, &source, &error);
                    }
                    None
                }
            }
        })
    }

    fn report(&self, kind: &str, source: &[u8], error: &PregError) {
        let uid = match self.redirects.at(&[kind]) {
            Some(Value::Array(redirects)) => match redirects.get(&Key::from_bytes(source)) {
                Some(Value::Array(records)) => {
                    records.values().next().map_or(0, |record| match record {
                        Value::Array(record) => uid_of(record),
                        _ => 0,
                    })
                }
                _ => 0,
            },
            _ => 0,
        };
        let reason = match error {
            PregError::Warning(message) => String::from_utf8_lossy(message).into_owned(),
            PregError::Execution(code) => format!("error {code} while matching"),
        };
        self.services
            .report(format!("Invalid regex in redirect {uid}: {reason}"));
    }
}

fn trim_slashes(path: &[u8]) -> &[u8] {
    let end = path.iter().rposition(|byte| *byte != b'/');
    &path[..end.map_or(0, |end| end + 1)]
}

/// `str_ireplace()` for ASCII.
fn replace_ignoring_case(text: &str, replacements: &[(&str, &str)]) -> String {
    let mut text = text.to_string();
    for (search, replacement) in replacements {
        let mut from = 0;
        while let Some(at) = text[from..].to_ascii_lowercase().find(search) {
            let at = from + at;
            text.replace_range(at..at + search.len(), replacement);
            from = at + replacement.len();
        }
    }
    text
}

/// `isRedirectActive()`.
fn is_active(redirect: &Array, time: i64) -> bool {
    let number = |name: &str| redirect.at(&[name]).map_or(0, to_int);
    let end = number("endtime");
    number("disabled") == 0 && number("starttime") <= time && (end == 0 || end >= time)
}
