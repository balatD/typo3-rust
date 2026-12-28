//! `SourceHostProvider`: the hosts of the sites a backend user has access to.

use typo3_extbase::{Extbase, Result};
use typo3_php::standard::strnatcmp_ex;
use typo3_php::url::parse_url;
use typo3_site::Site;
use typo3_site::value::Value;

/// `getHosts()`: for the suggestions of the form.
pub fn hosts(extbase: &Extbase) -> Result<Vec<String>> {
    allowed_source_hosts(extbase, false)
}

/// `getAccessibleHosts()`: those a user may create redirects for, with all base variants.
pub fn accessible_hosts(extbase: &Extbase) -> Result<Vec<String>> {
    allowed_source_hosts(extbase, true)
}

fn allowed_source_hosts(extbase: &Extbase, is_access_check: bool) -> Result<Vec<String>> {
    let user = extbase.services().backend_user()?;
    let mut hosts = Vec::new();
    if is_access_check {
        hosts.push("*".to_string());
    }
    let sites = extbase.services().sites()?;
    for site in extbase.sites_for_backend_user(&sites)? {
        for language in site.languages.values() {
            if user.is_admin() || user.check_language_access(language.language_id) {
                let base = language.base.to_string();
                add_hosts(
                    &mut hosts,
                    site,
                    language.language_id,
                    &base,
                    is_access_check,
                );
            }
        }
    }
    hosts.sort_by(|a, b| strnatcmp_ex(a.as_bytes(), b.as_bytes(), false).cmp(&0));
    Ok(hosts)
}

fn add_hosts(hosts: &mut Vec<String>, site: &Site, language: i64, base: &str, with_variants: bool) {
    let mut bases = vec![base.to_string()];
    if with_variants {
        let languages = site
            .configuration
            .get("languages")
            .and_then(Value::as_array);
        let is_language = |configuration: &&Value| {
            let id = configuration.get("languageId");
            id.is_some_and(|id| id.to_int() == language)
        };
        let configuration = languages.and_then(|all| all.values().rev().find(is_language));
        for base in configured_bases(configuration.and_then(Value::as_array)) {
            if host_of_base(&base).is_empty() {
                // Language bases without host are prefixed with the site base
                bases.extend(configured_bases(Some(&site.configuration)));
            } else {
                bases.push(base);
            }
        }
    }
    for base in bases {
        let host = host_of_base(&base);
        if !host.is_empty() && !hosts.contains(&host) {
            hosts.push(host);
        }
    }
}

/// The base and those of the base variants.
fn configured_bases(configuration: Option<&typo3_site::value::Array>) -> Vec<String> {
    let base = |configuration: &Value| configuration.get("base").map(Value::to_php_string);
    let own = configuration.and_then(|configuration| configuration.get("base"));
    let own = own.map_or(String::new(), Value::to_php_string);
    let variants = configuration.and_then(|configuration| configuration.get("baseVariants"));
    let variants = variants.and_then(Value::as_array);
    let variants = variants.into_iter().flat_map(|all| all.values());
    std::iter::once(own)
        .chain(variants.filter_map(base))
        .collect()
}

/// `getHostFromBase()`.
fn host_of_base(base: &str) -> String {
    // Bases like "www.domain.com/subpage" are treated as domain, see Site::sanitizeBaseUrl()
    let is_domain = !base.contains("//") && !base.starts_with('/') && base.contains('.');
    let base = if is_domain {
        format!("//{base}")
    } else {
        base.to_string()
    };
    let host = parse_url(base.as_bytes()).and_then(|url| url.host);
    String::from_utf8_lossy(&host.unwrap_or_default()).into_owned()
}
