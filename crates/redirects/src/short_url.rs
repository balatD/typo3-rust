//! `ShortUrlService` and `ShortUrlGeneratorController`: source paths of short URLs that nobody uses yet.

use typo3_authentication::php::{random_bytes, to_string};
use typo3_database::{QueryBuilder, Restriction, Restrictions};
use typo3_extbase::mvc::{Response, RouteContext};
use typo3_extbase::{Extbase, Extension, Result};
use typo3_php::Array;
use typo3_php::array::ArrayPath;

use crate::history::json_response;
use crate::{TABLE, class};

const CHARACTERS: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
const LENGTH: usize = 8;
const ATTEMPTS: usize = 10;

pub(crate) fn register(extension: Extension) -> Extension {
    extension
        .backend_route(
            class!("Controller\\ShortUrlGeneratorController::generate"),
            generate,
        )
        .backend_route(
            class!("Controller\\ShortUrlGeneratorController::validate"),
            validate,
        )
}

fn parameter(context: &RouteContext, name: &str) -> String {
    let body = context.request.parsed_body.as_ref();
    let value = body.and_then(|body| body.at(&[name]));
    value.map(to_string).unwrap_or_default()
}

/// `generate()`.
fn generate(context: &RouteContext) -> Result<Response> {
    let host = parameter(context, "source_host");
    let mut result = Array::new();
    let path = unique_path(|path| is_unique(context.extbase, &host, path))?;
    result.insert("success", path.is_some());
    match path {
        Some(path) => result.insert("shortUrl", path),
        None => result.insert(
            "message",
            "Could not generate a unique short URL after multiple attempts.",
        ),
    };
    json_response(&result, 0)
}

/// `validate()`.
fn validate(context: &RouteContext) -> Result<Response> {
    let mut path = parameter(context, "source_path");
    let mut result = Array::new();
    if path.is_empty() {
        result.insert("isUnique", true);
        return json_response(&result, 0);
    }
    if !path.starts_with('/') {
        path.insert(0, '/');
    }
    let is_unique = is_unique(context.extbase, &parameter(context, "source_host"), &path)?;
    result.insert("isUnique", is_unique);
    if !is_unique {
        let label = "redirects.modules.short_urls:validation.duplicate_short_url";
        result.insert("message", context.host.utility().sl(label)?);
    }
    json_response(&result, 0)
}

/// `generateUniqueShortUrlPath()`: `None` if all attempts are taken.
fn unique_path(is_unique: impl Fn(&str) -> Result<bool>) -> Result<Option<String>> {
    for _ in 0..ATTEMPTS {
        let path: String = std::iter::once('/')
            .chain(std::iter::repeat_with(random_character).take(LENGTH))
            .collect();
        if is_unique(&path)? {
            return Ok(Some(path));
        }
    }
    Ok(None)
}

/// Each character as likely as the others: bytes above the last multiple of their number are dropped.
fn random_character() -> char {
    let limit = 256 - 256 % CHARACTERS.len();
    loop {
        let byte = usize::from(random_bytes(1)[0]);
        if byte < limit {
            return char::from(CHARACTERS[byte % CHARACTERS.len()]);
        }
    }
}

/// `isUniqueShortUrl()`.
pub(crate) fn is_unique(extbase: &Extbase, host: &str, path: &str) -> Result<bool> {
    let (connection, tca) = (extbase.services().connection(), extbase.services().tca());
    let mut restrictions = Restrictions::default();
    restrictions.add(Restriction::Deleted);
    let mut query = QueryBuilder::new(&connection, &tca, restrictions);
    let (host, path) = (
        query.create_named_parameter(host),
        query.create_named_parameter(path),
    );
    let expr = query.expr();
    let condition = expr.and(vec![
        expr.eq("source_host", host),
        expr.eq("source_path", path),
    ]);
    query.count("uid").from(TABLE, None).and_where(condition);
    let count = query.fetch_one_value()?;
    Ok(count.is_none_or(|count| count.as_int() == 0))
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    #[test]
    fn paths_have_eight_letters_that_are_not_mixed_up() {
        for _ in 0..1000 {
            let path = unique_path(|_| Ok(true)).unwrap().unwrap();
            let letters = path.strip_prefix('/').unwrap();
            assert_eq!(letters.len(), 8);
            assert!(letters.bytes().all(|letter| letter.is_ascii_alphabetic()));
            assert!(!letters.contains(['I', 'O', 'l']), "{letters}");
        }
    }

    #[test]
    fn taken_paths_are_tried_ten_times() {
        let attempts = Cell::new(0);
        let taken_until = |last: i32| {
            attempts.set(0);
            unique_path(|_| {
                attempts.set(attempts.get() + 1);
                Ok(attempts.get() > last)
            })
        };
        assert!(taken_until(9).unwrap().is_some());
        assert_eq!(taken_until(10).unwrap(), None);
        assert_eq!(attempts.get(), 10);
    }
}
