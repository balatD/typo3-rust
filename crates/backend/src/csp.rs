//! The Content-Security-Policy of the backend scope: `PolicyProvider::provideFor()` with the
//! static mutations of the packages, `Policy::report()`, `prepare()` and `compile()`.

use typo3_configuration::Value as Configuration;
use typo3_core::{Environment, Package};

use crate::Error;
use crate::application::{BackendRequest, Scope, backend_uri_from_request};
use crate::security::HashAlgo;

const DIRECTIVES: [&str; 26] = [
    "default-src",
    "base-uri",
    "child-src",
    "connect-src",
    "font-src",
    "form-action",
    "frame-ancestors",
    "frame-src",
    "img-src",
    "manifest-src",
    "media-src",
    "object-src",
    "plugin-types",
    "report-to",
    "report-uri",
    "require-trusted-types-for",
    "sandbox",
    "script-src",
    "script-src-attr",
    "script-src-elem",
    "style-src",
    "style-src-attr",
    "style-src-elem",
    "trusted-types",
    "upgrade-insecure-requests",
    "worker-src",
];

/// A source of a directive.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Source {
    Keyword(&'static str),
    Scheme(&'static str),
    Uri(String),
}

/// Without "strict-dynamic", which brings the nonce with it.
const KEYWORDS: [&str; 8] = [
    "none",
    "self",
    "unsafe-inline",
    "unsafe-eval",
    "unsafe-hashes",
    "wasm-unsafe-eval",
    "report-sample",
    "nonce-proxy",
];

const SCHEMES: [&str; 8] = [
    "blob",
    "data",
    "filesystem",
    "http",
    "https",
    "mediastream",
    "ws",
    "wss",
];

const NONCE_PROXY: Source = Source::Keyword("nonce-proxy");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Extend,
    Append,
    Set,
}

/// `Directive::getAncestors()`.
fn ancestors(directive: &str) -> &'static [&'static str] {
    match directive {
        "child-src" | "connect-src" | "font-src" | "img-src" | "manifest-src" | "media-src"
        | "object-src" | "script-src" | "style-src" | "worker-src" => &["default-src"],
        "frame-src" => &["child-src", "default-src"],
        "script-src-attr" | "script-src-elem" => &["script-src", "default-src"],
        "style-src-attr" | "style-src-elem" => &["style-src", "default-src"],
        _ => &[],
    }
}

fn family(directive: &str) -> Vec<&'static str> {
    let mut family: Vec<&'static str> = DIRECTIVES
        .iter()
        .copied()
        .filter(|d| *d == directive)
        .collect();
    family.extend(
        DIRECTIVES
            .iter()
            .copied()
            .filter(|d| ancestors(d).contains(&directive)),
    );
    family
}

fn is_stand_alone(directive: &str) -> bool {
    directive == "upgrade-insecure-requests"
}

/// `SourceKeyword::isApplicable()`.
fn is_applicable(source: &Source, directive: &str) -> bool {
    let Source::Keyword(keyword) = source else {
        return true;
    };
    let mut allowed: Vec<&str> = match *keyword {
        "report-sample" => [family("script-src"), family("style-src")].concat(),
        "strict-dynamic" => family("script-src"),
        "unsafe-hashes" | "unsafe-inline" => [
            vec!["default-src"],
            family("script-src"),
            family("style-src"),
        ]
        .concat(),
        "nonce-proxy" => vec![
            "default-src",
            "script-src",
            "script-src-elem",
            "style-src",
            "style-src-elem",
        ],
        _ => return true,
    };
    allowed.dedup();
    allowed.contains(&directive)
}

/// A change of the policy by an extension.
pub(crate) struct Mutation {
    mode: Mode,
    directive: &'static str,
    sources: Vec<Source>,
}

/// The mutations of the backend scope in `Configuration/ContentSecurityPolicies.yaml` of the
/// packages, in loading order.
pub(crate) fn package_mutations(
    environment: &Environment,
    packages: &[Package],
) -> Result<Vec<Mutation>, Error> {
    let packages: Vec<Package> = packages
        .iter()
        .map(|package| Package {
            path: format!("{}/", environment.real_path(&package.path).display()),
            ..package.clone()
        })
        .collect();
    let policies = typo3_configuration::merge::content_security_policies(&packages)
        .map_err(|error| Error::Engine(error.message))?;
    let mut mutations = Vec::new();
    for (package, scopes) in policies.iter() {
        let list = scopes
            .get("backend")
            .and_then(|scope| scope.get("mutations"))
            .and_then(Configuration::as_array);
        for (index, mutation) in list.into_iter().flat_map(|list| list.values()).enumerate() {
            mutations.push(Mutation::parse(mutation).map_err(|message| {
                Error::Engine(format!(
                    "EXT:{}/Configuration/ContentSecurityPolicies.yaml: backend: mutation {}: {message}",
                    package.to_php_string(),
                    index + 1
                ))
            })?);
        }
    }
    Ok(mutations)
}

impl Mutation {
    fn parse(value: &Configuration) -> Result<Self, String> {
        let text = |name: &str| {
            value
                .get(name)
                .and_then(Configuration::as_str)
                .unwrap_or_default()
        };
        let mode = match text("mode") {
            "extend" => Mode::Extend,
            "append" => Mode::Append,
            "set" => Mode::Set,
            mode => return Err(format!("unsupported mode \"{mode}\"")),
        };
        let directive = DIRECTIVES
            .into_iter()
            .find(|directive| *directive == text("directive"))
            .ok_or_else(|| format!("unknown directive \"{}\"", text("directive")))?;
        let sources = value.get("sources").and_then(Configuration::as_array);
        Ok(Self {
            mode,
            directive,
            sources: sources
                .into_iter()
                .flat_map(|sources| sources.values())
                .map(|source| {
                    let text = source.as_str().unwrap_or_default();
                    Source::parse(text).ok_or_else(|| format!("unsupported source \"{text}\""))
                })
                .collect::<Result<_, _>>()?,
        })
    }
}

impl Source {
    /// `ModelService::buildSourceFromString()` for keywords, schemes and addresses.
    fn parse(text: &str) -> Option<Self> {
        if let Some(keyword) = text.strip_prefix('\'') {
            let keyword = keyword.strip_suffix('\'')?;
            let known = KEYWORDS.into_iter().find(|known| *known == keyword)?;
            return Some(Self::Keyword(known));
        }
        if let Some(scheme) = text.strip_suffix(':') {
            let known = SCHEMES.into_iter().find(|known| *known == scheme)?;
            return Some(Self::Scheme(known));
        }
        // Would end the source or the directive in the header
        let is_address = !text.is_empty()
            && text
                .bytes()
                .all(|byte| byte.is_ascii_graphic() && !b";,'\"".contains(&byte));
        is_address.then(|| Self::Uri(text.to_string()))
    }
}

/// A policy: directives in insertion order.
#[derive(Debug, Clone, Default)]
struct Policy {
    directives: Vec<(String, Vec<Source>)>,
}

impl Policy {
    fn get(&self, directive: &str) -> Option<&Vec<Source>> {
        self.directives
            .iter()
            .find(|(name, _)| name == directive)
            .map(|(_, sources)| sources)
    }

    fn merged(collections: &[&[Source]]) -> Vec<Source> {
        let mut merged: Vec<Source> = Vec::new();
        for source in collections.iter().flat_map(|collection| collection.iter()) {
            if !merged.contains(source) {
                merged.push(source.clone());
            }
        }
        merged
    }

    fn change(&mut self, directive: &str, sources: Vec<Source>) {
        let already_empty = self.get(directive).is_none_or(Vec::is_empty);
        if already_empty && sources.is_empty() && !is_stand_alone(directive) {
            return;
        }
        match self
            .directives
            .iter_mut()
            .find(|(name, _)| name == directive)
        {
            Some((_, existing)) => *existing = sources,
            None => self.directives.push((directive.to_string(), sources)),
        }
    }

    fn inherit(&mut self, directive: &str) {
        let current = self.get(directive).cloned();
        let mut ancestor = None;
        if current.is_none() {
            ancestor = ancestors(directive)
                .iter()
                .find_map(|a| self.get(a).cloned());
        }
        let merged = Self::merged(&[
            ancestor.as_deref().unwrap_or(&[]),
            current.as_deref().unwrap_or(&[]),
        ]);
        self.change(directive, merged);
    }

    fn append(&mut self, directive: &str, sources: &[Source]) {
        let applicable: Vec<Source> = sources
            .iter()
            .filter(|s| is_applicable(s, directive))
            .cloned()
            .collect();
        if applicable.is_empty() && !is_stand_alone(directive) {
            return;
        }
        let current = self.get(directive).cloned().unwrap_or_default();
        self.change(directive, Self::merged(&[&current, &applicable]));
    }

    fn set(&mut self, directive: &str, sources: &[Source]) {
        let applicable: Vec<Source> = sources
            .iter()
            .filter(|s| is_applicable(s, directive))
            .cloned()
            .collect();
        self.change(directive, Self::merged(&[&applicable]));
    }

    /// `report()`.
    fn report(&mut self, uri: &str) {
        self.set("report-uri", &[Source::Uri(uri.to_string())]);
        let sample = Source::Keyword("report-sample");
        for (directive, sources) in &mut self.directives {
            if is_applicable(&sample, directive) && !sources.contains(&sample) {
                sources.push(sample.clone());
            }
        }
    }

    /// `prepare()` without hashes and with the nonce in use: directives equal to an ancestor
    /// are dropped.
    fn prepare(&self) -> Vec<(String, Vec<Source>)> {
        let mut directives = self.directives.clone();
        let snapshot = directives.clone();
        directives.retain(|(directive, sources)| {
            !ancestors(directive).iter().any(|ancestor| {
                snapshot
                    .iter()
                    .find(|(name, _)| name == ancestor)
                    .is_some_and(|(_, ancestor_sources)| {
                        sources.iter().all(|s| ancestor_sources.contains(s))
                            && ancestor_sources.iter().all(|s| sources.contains(s))
                    })
            })
        });
        directives
    }

    /// `compile()`.
    fn compile(&self, nonce: &str, nonce_used: bool) -> String {
        let mut parts = Vec::new();
        for (directive, sources) in self.prepare() {
            let mut compiled: Vec<String> = Vec::new();
            for source in &sources {
                if *source == Source::Keyword("none") {
                    compiled.clear();
                }
                compiled.push(match source {
                    Source::Keyword("nonce-proxy") => {
                        if nonce_used {
                            format!("'nonce-{nonce}'")
                        } else {
                            String::new()
                        }
                    }
                    Source::Keyword(keyword) => format!("'{keyword}'"),
                    Source::Scheme(scheme) => format!("{scheme}:"),
                    Source::Uri(uri) => uri.clone(),
                });
            }
            compiled.retain(|part| !part.is_empty());
            if !compiled.is_empty() || is_stand_alone(&directive) {
                compiled.insert(0, directive.clone());
                parts.push(compiled.join(" "));
            }
        }
        parts.join("; ")
    }
}

/// `PolicyProvider::getDefaultReportingUriBase()` for the backend.
pub(crate) fn reporting_uri_base(
    scope: &Scope<'_>,
    request: &BackendRequest,
    absolute: bool,
) -> String {
    let uri = backend_uri_from_request(scope, request, "");
    let mut uri = typo3_site::uri::Uri::parse(&uri).unwrap_or_default();
    if !absolute {
        uri.scheme.clear();
        uri.host.clear();
        uri.port = None;
    }
    uri.path = format!("{}@http-reporting", uri.path);
    uri.query = "csp=report".into();
    uri.to_string()
}

/// `PolicyProvider::getReportingUrlFor()`: `None` when reporting is disabled.
pub(crate) fn reporting_url(scope: &Scope<'_>, request: &BackendRequest) -> Option<String> {
    let configured = scope.backend.be(&["contentSecurityPolicyReportingUrl"]);
    match configured {
        Some(typo3_php::Value::Bool(false)) => return None,
        Some(value) => {
            let value = crate::php::to_string(value);
            if value == "0" {
                return None;
            }
            if !value.is_empty() && value != "1" {
                return typo3_site::uri::Uri::parse(&value)
                    .ok()
                    .map(|uri| uri.to_string());
            }
        }
        None => {}
    }
    let time = scope.globals.request_id.microtime.to_string();
    let hash = scope.backend.hash.hmac(
        &time,
        "TYPO3\\CMS\\Core\\Middleware\\AbstractContentSecurityPolicyReporter",
        HashAlgo::Sha1,
    );
    let base = reporting_uri_base(scope, request, true);
    Some(format!("{base}&requestTime={time}&requestHash={hash}"))
}

/// The compiled `Content-Security-Policy` header of the backend scope.
pub(crate) fn backend_policy(scope: &Scope<'_>, reporting_url: &Option<String>) -> String {
    let mut policy = Policy::default();
    for mutation in &scope.backend.policy_mutations {
        let Mutation {
            mode,
            directive,
            sources,
        } = mutation;
        if *mode == Mode::Extend {
            policy.inherit(directive);
        }
        match mode {
            Mode::Extend | Mode::Append => policy.append(directive, sources),
            Mode::Set => policy.set(directive, sources),
        }
    }
    if scope.error_page_policy.get() {
        policy.inherit("style-src-elem");
        policy.append("style-src-elem", &[NONCE_PROXY]);
    }
    if let Some(origin) = scope.frame_source.borrow().as_ref() {
        policy.inherit("frame-src");
        policy.append("frame-src", &[Source::Uri(origin.clone())]);
    }
    if policy.directives.is_empty() {
        return String::new();
    }
    if let Some(url) = reporting_url {
        policy.report(url);
    }
    let nonce = scope.nonce.borrow();
    policy.compile(&scope.globals.request_id.nonce, nonce.count() > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn package(content: &str) -> Result<usize, String> {
        let directory = tempfile::tempdir().unwrap();
        let configuration = directory.path().join("Configuration");
        std::fs::create_dir(&configuration).unwrap();
        std::fs::write(configuration.join("ContentSecurityPolicies.yaml"), content).unwrap();
        let package = Package {
            key: "my_ext".into(),
            composer_name: None,
            path: "/instance/my_ext/".into(),
        };
        let environment = Environment {
            mounts: vec![("/instance/my_ext/".into(), directory.path().into())],
            ..Environment::default()
        };
        package_mutations(&environment, &[package])
            .map(|mutations| mutations.len())
            .map_err(|error| error.to_string())
    }

    #[test]
    fn mutations_of_an_extension() {
        let mutation = |mode: &str, directive: &str, source: &str| {
            package(&format!(
                "backend: {{mutations: [{{mode: {mode}, directive: {directive}, sources: [\"{source}\"]}}]}}"
            ))
        };
        assert_eq!(mutation("append", "img-src", "https://example.com"), Ok(1));
        assert_eq!(mutation("set", "img-src", "'self'"), Ok(1));
        assert_eq!(mutation("extend", "img-src", "data:"), Ok(1));
        assert_eq!(package("frontend: {mutations: [{mode: other}]}"), Ok(0));
        for (mode, directive, source) in [
            ("reduce", "img-src", "'self'"),
            ("extend", "image-src", "'self'"),
            ("extend", "script-src", "'strict-dynamic'"),
            ("extend", "img-src", "a; script-src *"),
            ("extend", "img-src", "a;b"),
            ("extend", "img-src", ""),
        ] {
            let error = mutation(mode, directive, source).unwrap_err();
            assert!(
                error.contains(
                    "EXT:my_ext/Configuration/ContentSecurityPolicies.yaml: backend: mutation 1"
                ),
                "{error}"
            );
        }
    }
}
