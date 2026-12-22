//! `RequestTokenMiddleware`: the nonces a client sends as cookies, the request token signed
//! with one of them, and the nonce cookies of the response.

use indexmap::IndexMap;

use crate::security::{Nonce, NoncePool, ReceivedRequestToken, RequestToken, SecurityAspect};
use crate::session::Cookie;

const NONCE_COOKIE_PREFIX: &str = "typo3nonce_";

fn cookie_prefix(secure: bool) -> String {
    format!(
        "{}{NONCE_COOKIE_PREFIX}",
        if secure { "__Secure-" } else { "" }
    )
}

/// What the middleware reads of the request.
pub struct TokenRequest<'r> {
    pub method: &'r str,
    pub cookies: &'r IndexMap<String, String>,
    /// The header line of [`RequestToken::HEADER_NAME`].
    pub header: String,
    /// The scalar body parameter [`RequestToken::PARAM_NAME`], else empty.
    pub parameter: String,
    /// `NormalizedParams::isHttps()`.
    pub secure: bool,
}

/// Sets the nonce pool and the received request token of the security aspect.
pub fn receive(
    security: &mut SecurityAspect,
    request: &TokenRequest<'_>,
    encryption_key: &str,
    now: i64,
) {
    let prefix = cookie_prefix(request.secure);
    let nonces: IndexMap<String, Option<Nonce>> = request
        .cookies
        .iter()
        .filter_map(|(name, value)| {
            let name = name.strip_prefix(&prefix)?;
            Some((
                name.to_string(),
                Nonce::from_hash_signed_jwt(value, encryption_key),
            ))
        })
        .collect();
    security
        .nonce_pool
        .merge(NoncePool::new(nonces, now))
        .purge();
    let token = if !request.header.is_empty() {
        request.header.as_str()
    } else if ["POST", "PUT", "PATCH"].contains(&request.method) {
        request.parameter.as_str()
    } else {
        ""
    };
    security.received_request_token = if token.is_empty() {
        ReceivedRequestToken::None
    } else {
        match RequestToken::from_hash_signed_jwt(token, &security.nonce_pool) {
            Some(token) => ReceivedRequestToken::Token(token),
            None => ReceivedRequestToken::Invalid,
        }
    };
}

/// `enrichResponseWithCookie()`: the cookies of new and revoked nonces.
pub fn nonce_cookies(
    security: &SecurityAspect,
    secure: bool,
    site_path: &str,
    encryption_key: &str,
) -> Vec<Cookie> {
    let prefix = cookie_prefix(secure);
    let cookie = |name: &str, value: &str, expire: i64| {
        Cookie::new(
            &format!("{prefix}{name}"),
            value,
            expire,
            site_path,
            None,
            secure,
            "strict",
        )
    };
    let pool = &security.nonce_pool;
    let emitted = pool
        .emittable_nonces()
        .into_iter()
        .map(|(name, nonce)| cookie(name, &nonce.to_hash_signed_jwt(encryption_key), 0));
    let revoked = pool
        .revocable_names()
        .into_iter()
        .map(|name| cookie(name, "", -1));
    emitted.chain(revoked).collect()
}
