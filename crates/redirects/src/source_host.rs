//! `Evaluation\SourceHost`: a source host is `*`, a domain or an IP address.

use typo3_php::Value;
use typo3_php::pcre::{preg_match, preg_match_all};
use typo3_php::url::parse_url;

const HOSTNAME: &[u8] = br"/^(([a-zA-Z0-9]|[a-zA-Z0-9][a-zA-Z0-9\-]*[a-zA-Z0-9])\.)*([A-Za-z0-9]|[A-Za-z0-9][A-Za-z0-9\-]*[A-Za-z0-9])$/";

/// `evaluateFieldValue()`: the host to store, empty for anything else.
pub fn evaluate_source_host(value: &str) -> String {
    if value == "*" {
        return value.to_string();
    }
    let has_scheme = value.starts_with("//") || value.find("://").is_some_and(|at| at > 0);
    if has_scheme {
        let host = host_of(value);
        if Value::from(host.as_str()).to_bool() {
            return host;
        }
    }
    let host = value.split('/').next().unwrap_or_default();
    if preg_match_all(HOSTNAME, host.as_bytes()).is_ok_and(|matches| !matches.is_empty()) {
        return host.to_string();
    }
    if value.parse::<std::net::Ipv6Addr>().is_ok() {
        return value.to_string();
    }
    String::new()
}

/// `parseUrl()`: the host without the brackets of an IPv6 address, the value without a host.
fn host_of(value: &str) -> String {
    let host = parse_url(value.as_bytes()).and_then(|url| url.host);
    let Some(host) = host.filter(|host| Value::String(host.clone()).to_bool()) else {
        return value.to_string();
    };
    let address = preg_match(br"/\[([a-zA-Z0-9:]*)\]/", &host).ok().flatten();
    let address = address.and_then(|found| found.get(1).map(<[u8]>::to_vec));
    let address = address.filter(|address| Value::String(address.clone()).to_bool());
    String::from_utf8_lossy(&address.unwrap_or(host)).into_owned()
}
