//! `Policy` with the mutations that make it: `Mutation`, `MutationCollection` and
//! `MutationSuggestion`.

use sha1::{Digest, Sha1};
use typo3_authentication::security::{HashAlgo, HashService};
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::directive::{self, ancestors, family, is_stand_alone};
use crate::hash_proxy::HashContents;
use crate::source::{NONCE_PROXY, REPORT_SAMPLE, STRICT_DYNAMIC, Source};

/// `MutationMode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Set,
    Append,
    InheritOnce,
    InheritAgain,
    Extend,
    Reduce,
    Remove,
}

const MODES: [(&str, Mode); 7] = [
    ("set", Mode::Set),
    ("append", Mode::Append),
    ("inherit-once", Mode::InheritOnce),
    ("inherit-again", Mode::InheritAgain),
    ("extend", Mode::Extend),
    ("reduce", Mode::Reduce),
    ("remove", Mode::Remove),
];

#[derive(Debug, Clone, PartialEq)]
pub struct Mutation {
    pub mode: Mode,
    pub directive: &'static str,
    pub sources: Vec<Source>,
}

impl Mutation {
    pub fn extend(directive: &'static str, sources: Vec<Source>) -> Self {
        Self {
            mode: Mode::Extend,
            directive,
            sources,
        }
    }

    /// `ModelService::buildMutationFromArray()` for the strings of any configuration.
    pub fn parse<'v>(
        mode: &str,
        directive: &str,
        sources: impl Iterator<Item = &'v str>,
    ) -> Result<Self, Error> {
        let (_, mode) = MODES
            .into_iter()
            .find(|(name, _)| *name == mode)
            .ok_or_else(|| Error::value(format!("\"{mode}\" is not a mode of a mutation")))?;
        let directive = directive::find(directive)
            .ok_or_else(|| Error::value(format!("\"{directive}\" is not a directive")))?;
        let sources = sources.map(Source::parse).collect::<Result<Vec<_>, _>>()?;
        if mode == Mode::Remove && !sources.is_empty() {
            return Err(Error::exception(
                1677244893,
                "Cannot remove and declare sources at the same time",
            ));
        }
        Ok(Self {
            mode,
            directive,
            sources,
        })
    }

    fn from_value(value: &Value) -> Result<Self, Error> {
        let Value::Array(array) = value else {
            return Err(Error::value("a mutation is not an array"));
        };
        let sources = match array.get(&Key::from("sources")) {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(sources)) => sources
                .values()
                .map(|source| {
                    string(source).ok_or_else(|| Error::value("a source is not a string"))
                })
                .collect::<Result<_, _>>()?,
            Some(_) => return Err(Error::value("the sources are not an array")),
        };
        Self::parse(
            &text(array, "mode"),
            &text(array, "directive"),
            sources.iter().map(String::as_str),
        )
    }

    fn to_value(&self) -> Value {
        let mode = MODES.into_iter().find(|(_, mode)| *mode == self.mode);
        let mut sources: Vec<Value> = Vec::new();
        for source in &self.sources {
            if source.is_none() {
                sources.clear();
            }
            sources.push(Value::from(source.serialize()));
        }
        let array: Array = [
            ("mode", Value::from(mode.map_or("", |(name, _)| name))),
            ("directive", Value::from(self.directive)),
            ("sources", Value::Array(sources.into_iter().collect())),
        ]
        .into_iter()
        .collect();
        Value::Array(array)
    }
}

fn string(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(String::from_utf8_lossy(text).into_owned()),
        _ => None,
    }
}

pub(crate) fn text(array: &Array, name: &str) -> String {
    array
        .get(&Key::from(name))
        .and_then(string)
        .unwrap_or_default()
}

/// `json_encode()`.
pub(crate) fn json(value: &Value) -> String {
    typo3_php::format::json_encode(value, 0)
        .map(|json| String::from_utf8_lossy(&json).into_owned())
        .unwrap_or_default()
}

/// `MutationCollection`.
pub type Mutations = Vec<Mutation>;

/// `ModelService::buildMutationCollectionFromArray()`.
pub fn mutations_from_value(value: Option<&Value>) -> Result<Mutations, Error> {
    let Some(Value::Array(collection)) = value else {
        return Ok(Mutations::new());
    };
    match collection.get(&Key::from("mutations")) {
        Some(Value::Array(mutations)) => mutations.values().map(Mutation::from_value).collect(),
        _ => Ok(Mutations::new()),
    }
}

pub fn mutations_to_value(mutations: &[Mutation]) -> Value {
    let list: Array = mutations.iter().map(Mutation::to_value).collect();
    Value::Array([("mutations", Value::Array(list))].into_iter().collect())
}

/// `MutationSuggestion`.
#[derive(Debug, Clone, PartialEq)]
pub struct Suggestion {
    pub mutations: Mutations,
    pub identifier: String,
    pub priority: Option<i64>,
    pub label: Option<String>,
}

impl Suggestion {
    /// `ModelService::buildMutationSuggestionFromArray()`.
    pub fn from_value(value: &Array) -> Result<Self, Error> {
        let field = |name: &str| value.get(&Key::from(name)).filter(|value| !value.is_null());
        let identifier = text(value, "identifier");
        if identifier.is_empty() {
            return Err(Error::exception(1679601795, "Identifer cannot be empty"));
        }
        let priority = field("priority").map(typo3_authentication::php::to_int);
        if priority.is_some_and(|priority| !(0..=10).contains(&priority)) {
            return Err(Error::exception(
                1679601774,
                "Priority must be in range [0; 10]",
            ));
        }
        Ok(Self {
            mutations: mutations_from_value(field("collection"))?,
            identifier,
            priority,
            label: field("label").and_then(string),
        })
    }

    fn hash_content(&self) -> String {
        let properties: Array = [
            ("collection", mutations_to_value(&self.mutations)),
            ("identifier", Value::from(self.identifier.as_str())),
        ]
        .into_iter()
        .collect();
        json(&Value::Array(properties))
    }

    pub fn hash(&self) -> String {
        let digest = Sha1::digest(self.hash_content().as_bytes());
        digest.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    /// The signature without which a suggestion cannot be accepted.
    pub fn hmac(&self, hash: &HashService) -> String {
        const SECRET: &str =
            "TYPO3\\CMS\\Core\\Security\\ContentSecurityPolicy\\MutationSuggestion";
        hash.hmac(&self.hash_content(), SECRET, HashAlgo::Sha1)
    }

    pub fn to_value(&self, hash: &HashService) -> Value {
        let array: Array = [
            ("collection", mutations_to_value(&self.mutations)),
            ("identifier", Value::from(self.identifier.as_str())),
            ("priority", self.priority.map_or(Value::Null, Value::Int)),
            (
                "label",
                self.label.as_deref().map_or(Value::Null, Value::from),
            ),
            ("hash", Value::from(self.hash())),
            ("hmac", Value::from(self.hmac(hash))),
        ]
        .into_iter()
        .collect();
        Value::Array(array)
    }
}

/// What a policy depends on besides its directives (`PolicyBag`).
pub struct Compilation<'c> {
    pub nonce: &'c str,
    /// `count($nonce)`.
    pub nonce_count: usize,
    /// `Behavior::$useNonce`.
    pub use_nonce: Option<bool>,
    /// The hashes of `DirectiveHashCollection`, with `Behavior::$useHash`.
    pub hashes: &'c [Mutation],
    /// The files and addresses of `'hash-proxy-…'`.
    pub contents: &'c dyn HashContents,
}

/// A policy: directives in insertion order.
#[derive(Debug, Clone, Default)]
pub struct Policy {
    directives: Vec<(&'static str, Vec<Source>)>,
}

/// `SourceCollection::with()`.
fn merge(collections: &[&[Source]]) -> Vec<Source> {
    let mut merged: Vec<Source> = Vec::new();
    for source in collections.iter().flat_map(|sources| sources.iter()) {
        if !merged.contains(source) {
            merged.push(source.clone());
        }
    }
    merged
}

fn applicable(directive: &str, sources: &[Source]) -> Vec<Source> {
    let sources = merge(&[sources]);
    let mut sources = sources;
    sources.retain(|source| source.is_applicable(directive));
    sources
}

impl Policy {
    pub fn is_empty(&self) -> bool {
        self.directives.is_empty()
    }

    pub fn get(&self, directive: &str) -> Option<&[Source]> {
        self.directives
            .iter()
            .find(|(name, _)| *name == directive)
            .map(|(_, sources)| sources.as_slice())
    }

    /// `mutate()`.
    pub fn mutate(&mut self, mutations: &[Mutation]) {
        for mutation in mutations {
            let (directive, sources) = (mutation.directive, mutation.sources.as_slice());
            match mutation.mode {
                Mode::Set => self.set(directive, sources),
                Mode::Append => self.append(directive, sources),
                Mode::InheritOnce => self.inherit(directive, false),
                Mode::InheritAgain => self.inherit(directive, true),
                Mode::Extend => {
                    self.inherit(directive, false);
                    self.append(directive, sources);
                }
                Mode::Reduce => {
                    if let Some(current) = self.get(directive) {
                        let mut target = current.to_vec();
                        target.retain(|source| !sources.contains(source));
                        self.change(directive, target);
                    }
                }
                Mode::Remove => self.directives.retain(|(name, _)| *name != directive),
            }
        }
    }

    /// `changeDirectiveSources()`.
    fn change(&mut self, directive: &'static str, sources: Vec<Source>) {
        let is_empty = self.get(directive).is_none_or(<[Source]>::is_empty);
        if is_empty && sources.is_empty() && !is_stand_alone(directive) {
            return;
        }
        match self
            .directives
            .iter_mut()
            .find(|(name, _)| *name == directive)
        {
            Some((_, current)) => *current = sources,
            None => self.directives.push((directive, sources)),
        }
    }

    fn inherit(&mut self, directive: &'static str, again: bool) {
        let current = self.get(directive);
        let ancestor = (again || current.is_none())
            .then(|| ancestors(directive).iter().find_map(|name| self.get(name)))
            .flatten();
        let merged = merge(&[ancestor.unwrap_or_default(), current.unwrap_or_default()]);
        self.change(directive, merged);
    }

    fn append(&mut self, directive: &'static str, sources: &[Source]) {
        let sources = applicable(directive, sources);
        if sources.is_empty() && !is_stand_alone(directive) {
            return;
        }
        let merged = merge(&[self.get(directive).unwrap_or_default(), &sources]);
        self.change(directive, merged);
    }

    fn set(&mut self, directive: &'static str, sources: &[Source]) {
        self.change(directive, applicable(directive, sources));
    }

    /// `report()`.
    pub fn report(&mut self, uri: &str) {
        if let Ok(uri) = Source::parse(uri) {
            self.set("report-uri", &[uri]);
        }
        for (directive, sources) in &mut self.directives {
            if REPORT_SAMPLE.is_applicable(directive) && !sources.contains(&REPORT_SAMPLE) {
                sources.push(REPORT_SAMPLE);
            }
        }
    }

    /// `prepare()`: directives equal to one they fall back to are dropped.
    fn prepare(&self, compilation: &Compilation<'_>) -> Vec<(&'static str, Vec<Source>)> {
        let mut target = self.clone();
        target.mutate(compilation.hashes);
        let mut directives = target.directives;
        let without_nonce = compilation.use_nonce == Some(false);
        if without_nonce {
            for (_, sources) in &mut directives {
                sources.retain(|source| *source != NONCE_PROXY);
            }
        }
        let serialized: Vec<(&str, Vec<String>)> = directives
            .iter()
            .map(|(name, sources)| (*name, sources.iter().map(Source::serialize).collect()))
            .collect();
        // a directive that was dropped does not count any more
        let mut dropped: Vec<&str> = Vec::new();
        for (name, sources) in &serialized {
            let is_equal = ancestors(name).iter().any(|ancestor| {
                !dropped.contains(ancestor)
                    && serialized
                        .iter()
                        .find(|(other, _)| other == ancestor)
                        .is_some_and(|(_, others)| {
                            sources.iter().all(|source| others.contains(source))
                                && others.iter().all(|source| sources.contains(source))
                        })
            });
            if is_equal {
                dropped.push(name);
            }
        }
        directives.retain(|(name, _)| !dropped.contains(name));
        for (name, sources) in &mut directives {
            if !sources.contains(&STRICT_DYNAMIC) || !STRICT_DYNAMIC.is_applicable(name) {
                continue;
            }
            if without_nonce {
                sources.retain(|source| *source != STRICT_DYNAMIC);
            } else if !sources.contains(&NONCE_PROXY) {
                sources.push(NONCE_PROXY);
            }
        }
        directives
    }

    /// `compile()`: the header.
    pub fn compile(&self, compilation: &Compilation<'_>) -> Result<String, Error> {
        let mut parts = Vec::new();
        for (directive, sources) in self.prepare(compilation) {
            let mut compiled: Vec<String> = Vec::new();
            for source in &sources {
                if source.is_none() {
                    compiled.clear();
                }
                compiled.push(match source {
                    source if *source == NONCE_PROXY => match compilation.nonce_count {
                        0 => String::new(),
                        _ => format!("'nonce-{}'", compilation.nonce),
                    },
                    source => source.compile(compilation.contents)?,
                });
            }
            compiled.retain(|part| !part.is_empty() && part != "0");
            if !compiled.is_empty() || is_stand_alone(directive) {
                compiled.insert(0, directive.to_string());
                parts.push(compiled.join(" "));
            }
        }
        Ok(parts.join("; "))
    }

    /// `contains()`: whether all sources of the other policy are listed.
    pub(crate) fn contains(&self, other: &Self) -> bool {
        !other.is_empty()
            && other.directives.iter().all(|(directive, sources)| {
                !sources.is_empty()
                    && self
                        .get(directive)
                        .is_some_and(|own| sources.iter().all(|source| own.contains(source)))
            })
    }

    /// `coversDirective()` for an address.
    pub(crate) fn covers(&self, directive: &str, uri: &crate::UriValue) -> bool {
        self.get(directive).is_some_and(|sources| {
            sources
                .iter()
                .any(|source| matches!(source, Source::Uri(own) if own.covers(uri)))
        })
    }
}

/// `AvoidContentSecurityPolicyNonceEventListener::nonceProxyIsAvoidable()` for one policy:
/// `consumed` says whether inline code used the nonce for one of the directives.
pub fn is_nonce_avoidable(policy: &Policy, consumed: impl Fn(&[&str]) -> bool) -> bool {
    directive::WITH_NONCE.iter().all(|name| {
        let Some(sources) = policy.get(name).filter(|list| list.contains(&NONCE_PROXY)) else {
            return true;
        };
        let members: Vec<&str> = family(name).collect();
        !(sources.contains(&STRICT_DYNAMIC)
            || (!sources.contains(&Source::Keyword("unsafe-inline")) && consumed(&members)))
    })
}
