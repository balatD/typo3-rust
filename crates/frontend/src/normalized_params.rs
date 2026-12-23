//! `NormalizedParams::createFromServerParams()` (what `getIndpEnv` reads in v14) and the IP
//! helpers of `GeneralUtility` it needs.

use std::net::{Ipv4Addr, Ipv6Addr};

use indexmap::IndexMap;
use typo3_core::php::{trim, trim_explode};

use crate::php;
use crate::request::NormalizedParams;
use crate::utility;

/// The reverse proxy settings of `$GLOBALS['TYPO3_CONF_VARS']['SYS']`.
#[derive(Debug, Clone, Default)]
pub struct ProxyConfiguration {
    pub reverse_proxy_ip: String,
    pub reverse_proxy_header_multi_value: String,
    pub reverse_proxy_ssl: String,
    pub reverse_proxy_prefix: String,
    pub reverse_proxy_prefix_ssl: String,
}

impl NormalizedParams {
    /// The getters by property name, as templates read them.
    pub fn to_php_array(&self) -> typo3_php::Array {
        use typo3_php::Value;
        let text = |text: &String| Value::from(text.as_str());
        [
            ("httpHost", text(&self.http_host)),
            ("https", self.is_https.into()),
            ("requestHost", text(&self.request_host)),
            ("requestHostOnly", text(&self.request_host_only)),
            ("requestPort", self.request_port.into()),
            ("scriptName", text(&self.script_name)),
            ("requestUri", text(&self.request_uri)),
            ("requestUrl", text(&self.request_url)),
            ("requestScript", text(&self.request_script)),
            ("requestDir", text(&self.request_dir)),
            ("behindReverseProxy", self.is_behind_reverse_proxy.into()),
            ("remoteAddress", text(&self.remote_address)),
            ("scriptFilename", text(&self.script_filename)),
            ("documentRoot", text(&self.document_root)),
            ("siteUrl", text(&self.site_url)),
            ("sitePath", text(&self.site_path)),
            ("siteScript", text(&self.site_script)),
            ("pathInfo", text(&self.path_info)),
            ("httpReferer", text(&self.http_referer)),
            ("httpUserAgent", text(&self.http_user_agent)),
            ("httpAcceptLanguage", text(&self.http_accept_language)),
            ("remoteHost", text(&self.remote_host)),
            ("queryString", text(&self.query_string)),
        ]
        .into_iter()
        .collect()
    }

    /// `createFromServerParams()`: `path_this_script` is `Environment::getCurrentScript()`,
    /// `path_site` is `Environment::getPublicPath()`. `requestURIvar` is not supported.
    pub fn from_server_params(
        server: &IndexMap<String, String>,
        configuration: &ProxyConfiguration,
        path_this_script: &str,
        path_site: &str,
    ) -> NormalizedParams {
        let param = |name: &str| server.get(name).cloned().unwrap_or_default();
        let behind_proxy = cmp_ip(
            trim(&param("REMOTE_ADDR")),
            trim(&configuration.reverse_proxy_ip),
        );
        let mut http_host = param("HTTP_HOST");
        if behind_proxy {
            let header = param("HTTP_X_FORWARDED_HOST");
            let forwarded = trim_explode(",", &header, true);
            let chosen = match trim(&configuration.reverse_proxy_header_multi_value) {
                "last" => forwarded.last().copied(),
                "first" => forwarded.first().copied(),
                _ => None,
            };
            if let Some(host) = chosen.filter(|h| crate::Value::from(*h).truthy()) {
                http_host = host.to_string();
            }
        }
        let is_https = determine_https(server, configuration);
        let request_host = format!(
            "{}{http_host}",
            if is_https { "https://" } else { "http://" }
        );
        let request_host_only = match http_host.find(']') {
            Some(position) => http_host[..=position].to_string(),
            None => http_host.split(':').next().unwrap_or("").to_string(),
        };
        let request_port = if http_host.len() > request_host_only.len() {
            php::string_to_int(&http_host[request_host_only.len() + 1..])
        } else {
            0
        };
        let prefix = |is_https: bool| {
            if is_https
                && !configuration.reverse_proxy_prefix_ssl.is_empty()
                && configuration.reverse_proxy_prefix_ssl != "0"
            {
                Some(configuration.reverse_proxy_prefix_ssl.clone())
            } else if !configuration.reverse_proxy_prefix.is_empty()
                && configuration.reverse_proxy_prefix != "0"
            {
                Some(configuration.reverse_proxy_prefix.clone())
            } else {
                None
            }
        };
        let mut script_name_on_file_system = param("SCRIPT_NAME");
        if behind_proxy && let Some(prefix) = prefix(is_https) {
            script_name_on_file_system = format!("{prefix}{script_name_on_file_system}");
        }
        let script_name = script_name_on_file_system
            .split('/')
            .map(php::rawurlencode)
            .collect::<Vec<_>>()
            .join("/");
        let request_uri_param = param("REQUEST_URI");
        let mut proxy_prefix_applied = false;
        let mut request_uri = if !crate::Value::from(request_uri_param.as_str()).truthy() {
            proxy_prefix_applied = true;
            let query = param("QUERY_STRING");
            let query = if crate::Value::from(query.as_str()).truthy() {
                format!("?{query}")
            } else {
                String::new()
            };
            format!("/{}{query}", script_name.trim_start_matches('/'))
        } else {
            format!("/{}", request_uri_param.trim_start_matches('/'))
        };
        if !proxy_prefix_applied
            && behind_proxy
            && let Some(prefix) = prefix(is_https)
        {
            request_uri = format!("{prefix}{request_uri}");
        }
        let request_url = format!("{request_host}{request_uri}");
        let script_directory = match utility::rev_explode_2("/", &script_name).as_slice() {
            [directory, _] => directory.to_string(),
            _ => String::new(),
        };
        let request_dir = format!("{request_host}{script_directory}/");
        let mut remote_address = trim(&param("REMOTE_ADDR")).to_string();
        if behind_proxy {
            let header = param("HTTP_X_FORWARDED_FOR");
            let forwarded = trim_explode(",", &header, true);
            let ip = match trim(&configuration.reverse_proxy_header_multi_value) {
                "last" => forwarded.last().copied().unwrap_or(""),
                "first" => forwarded.first().copied().unwrap_or(""),
                _ => "",
            };
            if valid_ip(ip) {
                remote_address = ip.to_string();
            }
        }
        let document_root = document_root(&script_name_on_file_system, path_this_script);
        let path_site = format!("{path_site}/");
        let this_script_dir = format!(
            "{}/",
            php::substr(
                &typo3_core::php::dirname(path_this_script),
                path_site.len(),
                None
            )
        );
        let site_url = if this_script_dir.len() <= request_dir.len() {
            request_dir[..request_dir.len() - this_script_dir.len()].to_string()
        } else {
            String::new()
        };
        let site_url = format!("{}/", site_url.trim_end_matches('/'));
        NormalizedParams {
            site_path: php::substr(&site_url, request_host.len(), None).to_string(),
            site_script: php::substr(&request_url, site_url.len(), None).to_string(),
            http_host,
            request_host_only,
            request_port,
            path_info: param("PATH_INFO"),
            query_string: param("QUERY_STRING"),
            request_uri,
            http_referer: param("HTTP_REFERER"),
            request_script: format!("{request_host}{script_name}"),
            request_host,
            request_url,
            request_dir,
            site_url,
            is_https,
            is_behind_reverse_proxy: behind_proxy,
            script_name,
            document_root,
            script_filename: path_this_script.to_string(),
            remote_address,
            remote_host: param("REMOTE_HOST"),
            http_user_agent: param("HTTP_USER_AGENT"),
            http_accept_language: param("HTTP_ACCEPT_LANGUAGE"),
        }
    }
}

fn determine_https(server: &IndexMap<String, String>, configuration: &ProxyConfiguration) -> bool {
    let regular = trim(&configuration.reverse_proxy_ip);
    let mut ssl = trim(&configuration.reverse_proxy_ssl);
    if ssl == "*" {
        ssl = regular;
    }
    let remote = server.get("REMOTE_ADDR").map_or("", String::as_str);
    if cmp_ip(remote, ssl) {
        return true;
    }
    if let Some(proto) = server.get("HTTP_X_FORWARDED_PROTO")
        && cmp_ip(remote, regular)
    {
        return php::strtolower(proto) == "https";
    }
    let https = server.get("HTTPS").map_or("", String::as_str);
    crate::Value::from(server.get("SSL_SESSION_ID").map_or("", String::as_str)).truthy()
        || (!https.is_empty() && https != "off" && https != "0")
}

fn document_root(script_name: &str, script_filename: &str) -> String {
    let reversed = |s: &str| s.chars().rev().collect::<String>();
    let name_parts: Vec<String> = reversed(script_name)
        .split('/')
        .map(str::to_string)
        .collect();
    let file_parts: Vec<String> = reversed(script_filename)
        .split('/')
        .map(str::to_string)
        .collect();
    let mut common = Vec::new();
    for (index, segment) in name_parts.iter().enumerate() {
        if file_parts.get(index) == Some(segment) {
            common.push(segment.clone());
        } else {
            break;
        }
    }
    let common_end = reversed(&common.join("/"));
    if common_end.is_empty() || common_end.len() + 1 > script_filename.len() {
        return String::new();
    }
    script_filename[..script_filename.len() - common_end.len() - 1].to_string()
}

/// `GeneralUtility::validIP()`.
pub fn valid_ip(ip: &str) -> bool {
    ip.parse::<Ipv4Addr>().is_ok() || ip.parse::<Ipv6Addr>().is_ok()
}

/// `GeneralUtility::cmpIP()`: whether `ip` matches the comma-separated list.
pub fn cmp_ip(ip: &str, list: &str) -> bool {
    let list = trim(list);
    if list.is_empty() {
        return false;
    }
    if list == "*" {
        return true;
    }
    if ip.contains(':') && ip.parse::<Ipv6Addr>().is_ok() {
        return cmp_ipv6(ip, list);
    }
    cmp_ipv4(ip, list)
}

fn ip2long(ip: &str) -> u32 {
    ip.parse::<Ipv4Addr>().map_or(0, u32::from)
}

fn cmp_ipv4(ip: &str, list: &str) -> bool {
    let request_parts: Vec<&str> = ip.split('.').collect();
    if request_parts.len() != 4 {
        return false;
    }
    for test in trim_explode(",", list, true) {
        let parts: Vec<&str> = test.split('/').collect();
        let (test, mask) = if parts.len() == 2 {
            (parts[0], Some(parts[1]))
        } else {
            (test, None)
        };
        let mask = mask.map_or(0, php::string_to_int);
        let matches = if mask != 0 {
            let binary = |value: u32| format!("{value:032b}");
            let first = |s: String| php::mb_substr(&s, 0, Some(mask));
            first(binary(ip2long(test))) == first(binary(ip2long(ip)))
        } else {
            test.split('.').enumerate().all(|(index, part)| {
                trim(part) == "*" || request_parts.get(index) == Some(&trim(part))
            })
        };
        if matches {
            return true;
        }
    }
    false
}

fn cmp_ipv6(ip: &str, list: &str) -> bool {
    let Ok(base) = ip.parse::<Ipv6Addr>() else {
        return false;
    };
    for test in trim_explode(",", list, true) {
        let parts: Vec<&str> = test.split('/').collect();
        let (test, mask) = if parts.len() == 2 {
            (parts[0], Some(parts[1]))
        } else {
            (test, None)
        };
        let Ok(test) = test.parse::<Ipv6Addr>() else {
            continue;
        };
        let mask_int = mask.map_or(0, php::string_to_int);
        let mask_int = if mask_int == 0 { 128 } else { mask_int };
        let success = if mask == Some("0") {
            true
        } else if mask_int == 128 {
            test == base
        } else {
            let (test_bytes, base_bytes) = (test.octets(), base.octets());
            let full = (mask_int / 8).clamp(0, 16) as usize;
            let rest = mask_int % 8;
            test_bytes[..full] == base_bytes[..full]
                && (rest <= 0
                    || full >= 16
                    || (test_bytes[full] ^ base_bytes[full]) >> (8 - rest) == 0)
        };
        if success {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_ips() {
        assert!(cmp_ip("192.168.1.5", "10.0.0.1, 192.168.1.*"));
        assert!(cmp_ip("192.168.1.5", "192.168.0.0/16"));
        assert!(!cmp_ip("192.169.1.5", "192.168.0.0/16"));
        assert!(cmp_ip("2001:db8::1", "2001:db8::/32"));
        assert!(!cmp_ip("2001:db9::1", "2001:db8::/32"));
        assert!(cmp_ip("anything", "*"));
        assert!(!cmp_ip("1.2.3.4", ""));
    }
}
