//! The parts of `Security\ContentSecurityPolicy` the renderer feeds: `ConsumableNonce`,
//! `HashValue` and `DirectiveHashCollection`.

use indexmap::IndexMap;
use sha2::{Digest, Sha256, Sha384, Sha512};

use crate::resource::{Resource, SystemResources};
use crate::util::{base64_decode_lenient, base64_encode, has_protocol_and_scheme};

/// The CSP directives the renderer consumes nonces for and collects hashes of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Directive {
    ScriptSrcElem,
    StyleSrcElem,
}

impl Directive {
    pub fn value(self) -> &'static str {
        match self {
            Directive::ScriptSrcElem => "script-src-elem",
            Directive::StyleSrcElem => "style-src-elem",
        }
    }
}

/// What a nonce consumption is counted for: a directive, or "default" for `(string)$nonce`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Aspect {
    Default,
    Directive(Directive),
}

/// `ConsumableNonce`: the nonce value plus how often it was used inline and for static resources.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsumableNonce {
    pub value: String,
    inline: IndexMap<Aspect, usize>,
    statics: IndexMap<Aspect, usize>,
}

impl ConsumableNonce {
    /// A nonce with a given value of at least 40 bytes (the request middleware creates it).
    pub fn new(value: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            inline: IndexMap::new(),
            statics: IndexMap::new(),
        }
    }

    pub fn consume_inline(&mut self, directive: Directive) -> String {
        *self.inline.entry(Aspect::Directive(directive)).or_default() += 1;
        self.value.clone()
    }

    pub fn consume_static(&mut self, directive: Directive) -> String {
        *self
            .statics
            .entry(Aspect::Directive(directive))
            .or_default() += 1;
        self.value.clone()
    }

    /// `(string)$nonce`, an inline consumption for the "default" aspect.
    pub fn consume(&mut self) -> String {
        *self.inline.entry(Aspect::Default).or_default() += 1;
        self.value.clone()
    }

    pub fn count_inline(&self, aspect: Option<Aspect>) -> usize {
        match aspect {
            None => self.inline.values().sum(),
            Some(aspect) => self.inline.get(&aspect).copied().unwrap_or(0),
        }
    }

    pub fn count_static(&self, aspect: Option<Aspect>) -> usize {
        match aspect {
            None => self.statics.values().sum(),
            Some(aspect) => self.statics.get(&aspect).copied().unwrap_or(0),
        }
    }

    /// `count($nonce)`, which decides whether the frontend has to substitute the nonce.
    pub fn count(&self) -> usize {
        self.count_inline(None) + self.count_static(None)
    }
}

/// `HashType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HashType {
    Sha256,
    Sha384,
    Sha512,
}

impl HashType {
    pub fn value(self) -> &'static str {
        match self {
            HashType::Sha256 => "sha256",
            HashType::Sha384 => "sha384",
            HashType::Sha512 => "sha512",
        }
    }

    fn length(self) -> usize {
        match self {
            HashType::Sha256 => 32,
            HashType::Sha384 => 48,
            HashType::Sha512 => 64,
        }
    }

    fn digest(self, data: &[u8]) -> Vec<u8> {
        match self {
            HashType::Sha256 => Sha256::digest(data).to_vec(),
            HashType::Sha384 => Sha384::digest(data).to_vec(),
            HashType::Sha512 => Sha512::digest(data).to_vec(),
        }
    }
}

/// `HashValue`: a base64 encoded hash of a type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HashValue {
    pub hash_type: HashType,
    pub value: String,
}

impl HashValue {
    /// `HashValue::hash()`.
    pub fn hash(payload: &[u8], hash_type: HashType) -> Self {
        Self {
            hash_type,
            value: base64_encode(&hash_type.digest(payload)),
        }
    }

    /// The constructor: binary, hex or base64 values; `None` where it throws.
    fn create(value: &str, hash_type: HashType) -> Option<Self> {
        let length = hash_type.length();
        let value = if value.len() == length {
            base64_encode(value.as_bytes())
        } else if value.len() == length * 2 && value.bytes().all(|b| b.is_ascii_hexdigit()) {
            let bytes: Vec<u8> = (0..value.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&value[i..i + 2], 16).unwrap_or(0))
                .collect();
            base64_encode(&bytes)
        } else if base64_decode_lenient(value).len() == length {
            value.to_string()
        } else {
            return None;
        };
        Some(Self { hash_type, value })
    }

    /// `HashValue::fromString()` for the SRI format of `integrity` attributes; `None` where it
    /// throws.
    pub fn from_string(value: &str) -> Option<Self> {
        let value = value.trim_matches('\'');
        let (hash_type, hash) = [HashType::Sha256, HashType::Sha384, HashType::Sha512]
            .into_iter()
            .find_map(|t| {
                value
                    .strip_prefix(t.value())
                    .and_then(|rest| rest.strip_prefix('-'))
                    .map(|rest| (t, rest))
            })?;
        let hash = hash.strip_suffix('\n').unwrap_or(hash);
        if hash.is_empty() || hash.contains('\n') {
            return None;
        }
        Self::create(hash, hash_type)
    }

    /// `export()`, the unquoted form of `integrity` attributes.
    pub fn export(&self) -> String {
        format!("{}-{}", self.hash_type.value(), self.value)
    }
}

/// `ResourceHashCollection::fetchResourceHash()` for resources. URLs would be fetched over HTTP
/// upstream; the port has no HTTP client and behaves like a failed fetch.
pub fn fetch_resource_hash(resources: &SystemResources, resource: &Resource) -> Option<HashValue> {
    if matches!(resource, Resource::Uri(_)) || !resource.is_system_resource() {
        return None;
    }
    let resource = resources.create_resource(&resource.to_string()).ok()?;
    let contents = resources.contents(&resource).ok()?;
    Some(HashValue::hash(&contents, HashType::Sha256))
}

/// `ResourceHashCollection::resolveResourceValue()`: URLs and "EXT:" paths, `Ok(None)` for
/// anything else. Resolving an "EXT:" path can throw.
pub fn resolve_resource_value(
    resources: &SystemResources,
    value: &str,
) -> crate::error::Result<Option<Resource>> {
    if has_protocol_and_scheme(value) {
        return Ok(typo3_site::uri::Uri::parse(value)
            .ok()
            .map(|uri| Resource::Uri(crate::resource::UriResource::from_uri(value, uri))));
    }
    if value.starts_with("EXT:") {
        return resources.create_resource(value).map(Some);
    }
    Ok(None)
}

/// Directive => exported hashes.
pub type HashesByDirective = Vec<(&'static str, Vec<String>)>;

/// `DirectiveHashCollection`: hashes of inline code and resources for the CSP header.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DirectiveHashCollection {
    /// Type ("inline", "resource", "uri", "generic") => directive => exported hashes.
    hash_values: IndexMap<&'static str, IndexMap<&'static str, Vec<String>>>,
}

impl DirectiveHashCollection {
    pub fn new() -> Self {
        let hash_values = ["inline", "resource", "uri", "generic"]
            .into_iter()
            .map(|t| (t, IndexMap::new()))
            .collect();
        Self { hash_values }
    }

    fn add(&mut self, directive: Directive, hash: HashValue, kind: &'static str) {
        self.hash_values
            .entry(kind)
            .or_default()
            .entry(directive.value())
            .or_default()
            .push(hash.export());
    }

    pub fn add_inline_hash(&mut self, directive: Directive, content: &str) {
        self.add(
            directive,
            HashValue::hash(content.as_bytes(), HashType::Sha256),
            "inline",
        );
    }

    /// `addResourceHash()` for a resource string (resolved like `resolveResourceValue()`).
    pub fn add_resource_hash_for_string(
        &mut self,
        resources: &SystemResources,
        directive: Directive,
        value: &str,
    ) -> crate::error::Result<()> {
        if let Some(resource) = resolve_resource_value(resources, value)? {
            self.add_resource_hash(resources, directive, &resource);
        }
        Ok(())
    }

    pub fn add_resource_hash(
        &mut self,
        resources: &SystemResources,
        directive: Directive,
        resource: &Resource,
    ) {
        if let Some(hash) = fetch_resource_hash(resources, resource) {
            let kind = if matches!(resource, Resource::Uri(_)) {
                "uri"
            } else {
                "resource"
            };
            self.add(directive, hash, kind);
        }
    }

    /// `addGenericHashValue()`; values that are no valid hash are skipped.
    pub fn add_generic_hash_value(&mut self, directive: Directive, value: &str) {
        if let Some(hash) = HashValue::from_string(value) {
            self.add(directive, hash, "generic");
        }
    }

    /// `jsonSerialize()`: type => directive => hashes, types without hashes left out.
    pub fn entries(&self) -> Vec<(&'static str, HashesByDirective)> {
        self.hash_values
            .iter()
            .filter(|(_, directives)| !directives.is_empty())
            .map(|(kind, directives)| {
                (
                    *kind,
                    directives.iter().map(|(d, h)| (*d, h.clone())).collect(),
                )
            })
            .collect()
    }

    pub fn is_empty(&self) -> bool {
        self.hash_values.values().all(IndexMap::is_empty)
    }
}
