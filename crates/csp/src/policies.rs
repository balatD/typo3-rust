//! Which mutations make the policy of a scope: `MutationRepository`, `ScopeRepository`,
//! `CspConfigurationFactory` and `DispositionConfiguration`.

use typo3_configuration::Value as Configuration;
use typo3_core::{Environment, Package};
use typo3_site::{Array, Value};

use crate::policy::{Mutation, Mutations};
use crate::{Error, Resolution};

/// `Disposition`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Disposition {
    Enforce,
    Report,
}

impl Disposition {
    pub fn name(self) -> &'static str {
        match self {
            Self::Enforce => "enforce",
            Self::Report => "report",
        }
    }

    pub fn header(self) -> &'static str {
        match self {
            Self::Enforce => "Content-Security-Policy",
            Self::Report => "Content-Security-Policy-Report-Only",
        }
    }
}

/// The features `security.frontend.enforceContentSecurityPolicy` and
/// `security.frontend.reportContentSecurityPolicy`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Features {
    pub enforce: bool,
    pub report: bool,
}

impl Features {
    /// `resolveFallbackDispositions()`.
    fn dispositions(self) -> Vec<Disposition> {
        [
            (self.enforce, Disposition::Enforce),
            (self.report, Disposition::Report),
        ]
        .into_iter()
        .filter(|(is_enabled, _)| *is_enabled)
        .map(|(_, disposition)| disposition)
        .collect()
    }
}

/// The scopes with a policy: `ScopeRepository::findAll()`.
pub fn scopes<'s>(sites: impl Iterator<Item = &'s str>) -> Vec<String> {
    ["backend".to_string(), "frontend".to_string()]
        .into_iter()
        .chain(sites.map(|site| format!("frontend.{site}")))
        .collect()
}

/// The mutations in `Configuration/ContentSecurityPolicies.yaml` of the packages, by scope and
/// package name.
#[derive(Debug, Clone, Default)]
pub struct PackageMutations(Vec<(String, Vec<(String, Mutations)>)>);

impl PackageMutations {
    pub fn load(environment: &Environment, packages: &[Package]) -> Result<Self, Error> {
        let real: Vec<Package> = packages
            .iter()
            .map(|package| Package {
                path: format!("{}/", environment.real_path(&package.path).display()),
                ..package.clone()
            })
            .collect();
        let policies = typo3_configuration::merge::content_security_policies(&real)
            .map_err(|error| Error::value(error.message))?;
        let mut target = Self::default();
        for (key, scopes) in policies.iter() {
            let key = key.to_php_string();
            let name = packages
                .iter()
                .find(|package| package.key == key)
                .and_then(|package| package.composer_name.clone())
                .unwrap_or_default();
            for (scope, configuration) in scopes.as_array().into_iter().flat_map(|all| all.iter()) {
                let scope = scope.to_php_string();
                let list = configuration.get("mutations");
                let list = list.and_then(Configuration::as_array).into_iter();
                let mutations = list
                    .flat_map(|list| list.values())
                    .enumerate()
                    .map(|(index, mutation)| {
                        from_configuration(mutation).map_err(|error| {
                            Error::value(format!(
                                "EXT:{key}/Configuration/ContentSecurityPolicies.yaml: {scope}: mutation {}: {error}",
                                index + 1
                            ))
                        })
                    })
                    .collect::<Result<Mutations, Error>>()?;
                let entry = (name.clone(), mutations);
                match target.0.iter_mut().find(|(other, _)| *other == scope) {
                    Some((_, packages)) => packages.push(entry),
                    None => target.0.push((scope, vec![entry])),
                }
            }
        }
        Ok(target)
    }

    fn of(&self, scope: &str) -> &[(String, Mutations)] {
        self.0
            .iter()
            .find(|(name, _)| name == scope)
            .map_or(&[], |(_, packages)| packages)
    }
}

fn from_configuration(value: &Configuration) -> Result<Mutation, Error> {
    let text = |name: &str| {
        value
            .get(name)
            .and_then(Configuration::as_str)
            .unwrap_or_default()
    };
    let sources = value.get("sources").and_then(Configuration::as_array);
    let sources = sources.into_iter().flat_map(|sources| sources.values());
    Mutation::parse(
        text("mode"),
        text("directive"),
        sources.map(|source| source.as_str().unwrap_or_default()),
    )
}

/// `Behavior`: whether to use nonces and hashes, `None` to decide by the page.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Behavior {
    pub use_nonce: Option<bool>,
    pub use_hash: Option<bool>,
}

impl Behavior {
    /// `CspConfigurationFactory::buildBehavior()` for `contentSecurityPolicies` of a site.
    pub fn of_site(configuration: Option<&Array>) -> Self {
        let behavior = configuration.and_then(|all| all.get("behavior")?.as_array());
        let setting = |name: &str| {
            let value = behavior?.get(name).filter(|value| !value.is_null());
            value.map(Value::truthy)
        };
        Self {
            use_nonce: setting("useNonce"),
            use_hash: setting("useHash"),
        }
    }
}

/// Where violations are reported to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReportingUrl {
    /// The endpoint of this instance.
    Local,
    Disabled,
    Other(String),
}

impl ReportingUrl {
    /// `normalizeReportingUrl()`: `None` when nothing is configured.
    pub fn parse(value: &Value) -> Option<Self> {
        Some(match value {
            Value::Null | Value::Array(_) | Value::Object(_) => return None,
            Value::Bool(true) | Value::Int(1) => Self::Local,
            Value::Bool(false) | Value::Int(0) => Self::Disabled,
            value => match typo3_routing::php::scalar_string(value).as_str() {
                "" | "1" => Self::Local,
                "0" => Self::Disabled,
                url => Self::Other(url.to_string()),
            },
        })
    }

    /// `getReportingUrlFor()`; `local` is the address of the own endpoint.
    pub fn resolve(&self, local: impl FnOnce() -> String) -> Option<String> {
        match self {
            Self::Local => Some(local()),
            Self::Disabled => None,
            Self::Other(url) => typo3_site::uri::Uri::parse(url)
                .ok()
                .map(|uri| uri.to_string()),
        }
    }
}

/// `DispositionConfiguration`.
#[derive(Debug, Clone)]
pub struct DispositionConfiguration {
    inherit_default: bool,
    include_resolutions: bool,
    /// Of this site, before the setting of the instance.
    pub reporting_url: Option<ReportingUrl>,
    mutations: Array,
    packages: Array,
}

impl DispositionConfiguration {
    fn new(assignment: Option<&Array>, site: Option<&Array>) -> Self {
        let array = |value: Option<&Value>| value.and_then(Value::as_array).cloned();
        let is_on = |value: Option<&Value>| {
            value
                .filter(|value| !value.is_null())
                .is_none_or(Value::truthy)
        };
        match assignment {
            // `enforce: true` takes the settings of the level above
            None => {
                let setting = |name: &str| site.and_then(|site| site.get(name));
                Self {
                    inherit_default: is_on(setting("inheritDefault")),
                    include_resolutions: true,
                    reporting_url: None,
                    mutations: array(setting("mutations")).unwrap_or_default(),
                    packages: Array::new(),
                }
            }
            Some(own) => Self {
                inherit_default: is_on(own.get("inheritDefault")),
                include_resolutions: is_on(own.get("includeResolutions")),
                reporting_url: own.get("reportingUrl").and_then(ReportingUrl::parse),
                mutations: array(own.get("mutations")).unwrap_or_default(),
                packages: array(own.get("packages")).unwrap_or_default(),
            },
        }
    }

    /// `resolveEffectivePackages()`.
    fn effective_packages<'p>(&self, names: &[&'p str]) -> Vec<&'p str> {
        if self.packages.is_empty() {
            return names.to_vec();
        }
        let setting = |name: &str| match self.packages.get(name) {
            Some(Value::Bool(value)) => Some(*value),
            _ => None,
        };
        let all = setting("*") == Some(true);
        names
            .iter()
            .copied()
            .filter(|name| setting(name).unwrap_or(all))
            .collect()
    }
}

/// `CspConfigurationFactory::buildDispositionMap()` for `contentSecurityPolicies` of a site.
pub fn disposition_map(
    site: Option<&Array>,
    features: Features,
) -> Vec<(Disposition, DispositionConfiguration)> {
    let setting = |name: &str| site.and_then(|site| site.get(name));
    if setting("active").is_some_and(|active| !active.is_null() && !active.truthy()) {
        return Vec::new();
    }
    let own: Vec<_> = [Disposition::Enforce, Disposition::Report]
        .into_iter()
        .filter_map(|disposition| {
            let assignment = match setting(disposition.name())? {
                Value::Bool(true) => None,
                Value::Array(assignment) => Some(assignment),
                _ => return None,
            };
            let configuration = DispositionConfiguration::new(assignment, site);
            Some((disposition, configuration))
        })
        .collect();
    if !own.is_empty() {
        return own;
    }
    features
        .dispositions()
        .into_iter()
        .filter(|disposition| setting(disposition.name()) != Some(&Value::Bool(false)))
        .map(|disposition| (disposition, DispositionConfiguration::new(None, site)))
        .collect()
}

fn resolutions_of<'r>(
    resolutions: &'r [Resolution],
    scope: &'r str,
) -> impl Iterator<Item = &'r Mutation> {
    resolutions
        .iter()
        .filter(move |resolution| resolution.scope == scope)
        .flat_map(|resolution| &resolution.mutations)
}

/// The mutations of the backend, which has only the disposition "enforce".
pub fn mutations_of_backend(
    packages: &PackageMutations,
    resolutions: &[Resolution],
) -> Vec<Mutation> {
    of_generic_scope(packages, resolutions, "backend")
}

fn of_generic_scope(
    packages: &PackageMutations,
    resolutions: &[Resolution],
    scope: &str,
) -> Vec<Mutation> {
    let packages = packages.of(scope).iter().flat_map(|(_, list)| list);
    packages
        .chain(resolutions_of(resolutions, scope))
        .cloned()
        .collect()
}

/// The mutations of the frontend for one disposition: of a site, with its identifier and its
/// `contentSecurityPolicies`, or without a site.
pub fn mutations_of_site(
    packages: &PackageMutations,
    resolutions: &[Resolution],
    site: Option<(&str, Option<&Array>)>,
    disposition: Disposition,
    features: Features,
) -> Result<Vec<Mutation>, Error> {
    let Some((identifier, configuration)) = site else {
        return Ok(match features.dispositions().contains(&disposition) {
            true => of_generic_scope(packages, resolutions, "frontend"),
            false => Vec::new(),
        });
    };
    let map = disposition_map(configuration, features);
    let Some((_, configuration)) = map.iter().find(|(other, _)| *other == disposition) else {
        return Ok(Vec::new());
    };
    let scope = format!("frontend.{identifier}");
    let default = match configuration.inherit_default {
        true => packages.of("frontend"),
        false => &[],
    };
    let of_packages: Vec<_> = default.iter().chain(packages.of(&scope)).collect();
    let names: Vec<&str> = of_packages.iter().map(|(name, _)| name.as_str()).collect();
    let effective = configuration.effective_packages(&names);
    let mut mutations: Vec<Mutation> = of_packages
        .into_iter()
        .filter(|(name, _)| effective.contains(&name.as_str()))
        .flat_map(|(_, list)| list.clone())
        .collect();
    if configuration.include_resolutions {
        mutations.extend(resolutions_of(resolutions, &scope).cloned());
    }
    for mutation in configuration.mutations.values() {
        mutations.push(from_site(mutation).map_err(|error| {
            Error::value(format!(
                "contentSecurityPolicies of the site {identifier}: {error}"
            ))
        })?);
    }
    Ok(mutations)
}

fn from_site(value: &Value) -> Result<Mutation, Error> {
    let array = value
        .as_array()
        .ok_or_else(|| Error::value("a mutation is not a mapping"))?;
    let text = |name: &str| array.get(name).and_then(Value::as_str).unwrap_or_default();
    let sources = array.get("sources").and_then(Value::as_array);
    let sources = sources.into_iter().flat_map(Array::values);
    Mutation::parse(
        text("mode"),
        text("directive"),
        sources.map(|source| source.as_str().unwrap_or_default()),
    )
}

/// The site of a scope, `None` for the generic ones.
pub fn site_of_scope(scope: &str) -> Option<&str> {
    scope.strip_prefix("frontend.")
}
