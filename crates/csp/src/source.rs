//! The sources of a directive: `SourceKeyword`, `SourceScheme`, `UriValue`, `HashValue` and
//! `RawValue`.

use std::fmt;
use std::rc::Rc;

use typo3_page_renderer::csp::HashValue;
use typo3_site::uri::Uri;

use crate::hash_proxy::{HashContents, HashProxy};
use crate::{Error, directive};

const KEYWORDS: [&str; 9] = [
    "none",
    "self",
    "unsafe-inline",
    "unsafe-eval",
    "unsafe-hashes",
    "wasm-unsafe-eval",
    "report-sample",
    "strict-dynamic",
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

#[derive(Debug, Clone)]
pub enum Source {
    Keyword(&'static str),
    Scheme(&'static str),
    Uri(UriValue),
    Hash(Rc<HashValue>),
    HashProxy(Rc<HashProxy>),
    Raw(Rc<str>),
}

pub const NONCE_PROXY: Source = Source::Keyword("nonce-proxy");
pub(crate) const STRICT_DYNAMIC: Source = Source::Keyword("strict-dynamic");
pub(crate) const REPORT_SAMPLE: Source = Source::Keyword("report-sample");

/// As the original compares: hashes and raw values are only equal to themselves.
impl PartialEq for Source {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Keyword(a), Self::Keyword(b)) | (Self::Scheme(a), Self::Scheme(b)) => a == b,
            (Self::Uri(a), Self::Uri(b)) => a.to_string() == b.to_string(),
            (Self::Hash(a), Self::Hash(b)) => Rc::ptr_eq(a, b),
            (Self::HashProxy(a), Self::HashProxy(b)) => Rc::ptr_eq(a, b),
            (Self::Raw(a), Self::Raw(b)) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }
}

impl Source {
    /// `ModelService::buildSourceFromString()`. Sources that would end the directive in the
    /// header are an error.
    pub fn parse(text: &str) -> Result<Self, Error> {
        let quoted = text
            .strip_prefix('\'')
            .and_then(|text| text.strip_suffix('\''));
        if text.is_empty() {
            return Err(Error::value("a source is empty"));
        }
        if text.starts_with("'nonce-") && text.ends_with('\'') {
            return Ok(NONCE_PROXY);
        }
        if let Some(quoted) = quoted {
            if let Some(keyword) = KEYWORDS.into_iter().find(|known| *known == quoted) {
                return Ok(Self::Keyword(keyword));
            }
            if HashProxy::knows(text) {
                return HashProxy::parse(text).map(|proxy| Self::HashProxy(Rc::new(proxy)));
            }
            if ["sha256-", "sha384-", "sha512-"]
                .iter()
                .any(|name| quoted.starts_with(name) && quoted.len() > name.len())
            {
                return HashValue::from_string(text)
                    .map(|hash| Self::Hash(Rc::new(hash)))
                    .ok_or_else(|| Error::exception(1678620881, "Invalid base64 encoded value"));
            }
        } else if let Some(scheme) = text.strip_suffix(':') {
            if let Some(scheme) = SCHEMES.into_iter().find(|known| *known == scheme) {
                return Ok(Self::Scheme(scheme));
            }
        } else if let Some(uri) = UriValue::parse(text) {
            return Ok(Self::Uri(uri));
        }
        let is_token = !text.is_empty()
            && text
                .bytes()
                .all(|byte| byte.is_ascii_graphic() && !b";,".contains(&byte));
        match is_token {
            true => Ok(Self::Raw(text.into())),
            false => Err(Error::exception(
                1677261214,
                format!("Could not convert source item \"{text}\""),
            )),
        }
    }

    /// `ModelService::serializeSource()`.
    pub fn serialize(&self) -> String {
        match self {
            Self::Keyword(keyword) => format!("'{keyword}'"),
            Self::Scheme(scheme) => format!("{scheme}:"),
            Self::Uri(uri) => uri.to_string(),
            Self::Hash(hash) => format!("'{}'", hash.export()),
            Self::HashProxy(proxy) => proxy.serialize(),
            Self::Raw(value) => value.to_string(),
        }
    }

    /// The source in the header. A policy ends at a comma and a directive at a semicolon, which
    /// the original leaves in addresses, also in those of a reported violation.
    pub(crate) fn compile(&self, contents: &dyn HashContents) -> Result<String, Error> {
        Ok(match self {
            Self::HashProxy(proxy) => proxy.compile(contents)?,
            Self::Uri(uri) => uri.to_string().replace(';', "%3B").replace(',', "%2C"),
            source => source.serialize(),
        })
    }

    pub(crate) fn is_none(&self) -> bool {
        matches!(self, Self::Keyword("none"))
    }

    /// `SourceKeyword::isApplicable()`.
    pub(crate) fn is_applicable(&self, name: &str) -> bool {
        let Self::Keyword(keyword) = self else {
            return true;
        };
        let is_in = |family: &str| directive::family(family).any(|member| member == name);
        match *keyword {
            "report-sample" => is_in("script-src") || is_in("style-src"),
            "strict-dynamic" => is_in("script-src"),
            "unsafe-hashes" | "unsafe-inline" => {
                name == "default-src" || is_in("script-src") || is_in("style-src")
            }
            "nonce-proxy" => directive::WITH_NONCE.contains(&name),
            _ => true,
        }
    }
}

/// `UriValue`: an address, a domain, or either with a wildcard.
#[derive(Debug, Clone, Default)]
pub struct UriValue {
    uri: Uri,
    domain_name: String,
    is_wildcard: bool,
    has_domain_wildcard: bool,
}

impl UriValue {
    /// `None` where the constructor throws.
    pub fn parse(text: &str) -> Option<Self> {
        if text == "*" {
            return Some(Self {
                is_wildcard: true,
                ..Self::default()
            });
        }
        let mut uri = parse_with_wildcard(text)?;
        uri.fragment = String::new();
        let is_only_path = !uri.path.is_empty()
            && uri.scheme.is_empty()
            && uri.host.is_empty()
            && uri.query.is_empty()
            && uri.user_info.is_empty();
        let mut value = Self {
            uri,
            ..Self::default()
        };
        if !is_only_path {
            return Some(value);
        }
        let path = value.uri.path.clone();
        // "*" is encoded in a path
        match path.strip_prefix("%2A") {
            Some(rest) if is_domain(rest.get(1..).unwrap_or_default()) => {
                value.domain_name = rest[1..].to_string();
                value.has_domain_wildcard = true;
            }
            _ if is_domain(&path) => value.domain_name = path,
            _ => {}
        }
        Some(value)
    }

    /// `covers()`.
    pub(crate) fn covers(&self, other: &Self) -> bool {
        if self.is_wildcard {
            return true;
        }
        let host = &other.uri.host;
        if !self.domain_name.is_empty() {
            let is_covered = |name: &str| match self.has_domain_wildcard {
                true => name.ends_with(&format!(".{}", self.domain_name)),
                false => name == self.domain_name,
            };
            if (!other.domain_name.is_empty() && is_covered(&other.domain_name))
                || (!host.is_empty() && is_covered(host))
            {
                return true;
            }
        }
        if !host.is_empty()
            && self.uri.scheme == other.uri.scheme
            && self.uri.host.starts_with("*.")
            && host.ends_with(&self.uri.host[1..])
        {
            return true;
        }
        other.to_string().starts_with(&self.to_string())
    }
}

impl fmt::Display for UriValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_wildcard {
            return f.write_str("*");
        }
        if !self.domain_name.is_empty() {
            let wildcard = if self.has_domain_wildcard { "*." } else { "" };
            return write!(f, "{wildcard}{}", self.domain_name);
        }
        self.uri.fmt(f)
    }
}

/// `new Uri()`, whose `validate()` ignores "*" in the host here.
fn parse_with_wildcard(text: &str) -> Option<Uri> {
    const WILDCARD: &str = "wildcard";
    let host = typo3_site::uri::parse_url(text)?.host.unwrap_or_default();
    if !host.contains('*') {
        return Uri::parse(text).ok();
    }
    let mut uri = Uri::parse(&text.replacen(&host, &host.replace('*', WILDCARD), 1)).ok()?;
    uri.host = host;
    Some(uri)
}

/// `filter_var($value, FILTER_VALIDATE_DOMAIN)` without `FILTER_FLAG_HOSTNAME`: only lengths.
fn is_domain(value: &str) -> bool {
    let value = value.strip_suffix('.').unwrap_or(value);
    let labels: Vec<&str> = value.split('.').collect();
    !value.is_empty()
        && value.len() <= 253
        && labels
            .iter()
            .all(|label| !label.is_empty() && label.len() <= 63)
}
