//! `Configuration/ContentSecurityPolicies.php`: objects of
//! `TYPO3\CMS\Core\Security\ContentSecurityPolicy` as `ModelService` writes them. A file is only
//! translated as a whole, since a policy without some of its rules is another one.

use typo3_page_renderer::csp::{HashType, HashValue};

use super::*;

const POLICY: &str = "TYPO3\\CMS\\Core\\Security\\ContentSecurityPolicy\\";
const MAP: &str = "TYPO3\\CMS\\Core\\Type\\Map";
const HASH_PROXY: &str = "'hash-proxy-";

/// An object, which is its value in YAML.
fn object(kind: &str, value: Value) -> Value {
    let entries = [("policy", kind.into()), ("value", value)].into_iter();
    Value::Object(
        entries
            .map(|(name, value)| (Key::from(name), value))
            .collect(),
    )
}

/// The value of an object of this kind.
fn of<'v>(value: &'v Value, kind: &str) -> Option<&'v Value> {
    let is_kind = part(value, "policy")?.as_str() == Some(kind);
    part(value, "value").filter(|_| is_kind)
}

/// The value of a case of an enum of the policies.
fn case<'v>(value: &'v Value, name: &str) -> Option<&'v str> {
    let class = part(value, "class")?.as_str()?;
    let is_enum = class.strip_prefix(POLICY) == Some(name);
    part(value, "value")?.as_str().filter(|_| is_enum)
}

/// `ModelService::serializeSource()`
fn source(value: &Value) -> Option<String> {
    if let Some(keyword) = case(value, "SourceKeyword") {
        return Some(format!("'{keyword}'"));
    }
    if let Some(scheme) = case(value, "SourceScheme") {
        return Some(format!("{scheme}:"));
    }
    of(value, "source")?.as_str().map(str::to_string)
}

/// Whether a text can be a source: anything else could end the directive.
fn is_token(text: &str) -> bool {
    let is_part = |byte: u8| byte.is_ascii_graphic() && !b";,'\"".contains(&byte);
    !text.is_empty() && text.bytes().all(is_part)
}

fn hash_proxy(target: &str, value: serde_json::Value) -> Option<Value> {
    let json = serde_json::json!({"type": "sha256", target: value}).to_string();
    let text = json.is_ascii().then(|| format!("{HASH_PROXY}{json}'"))?;
    Some(object("source", text.into()))
}

impl Translator<'_> {
    /// `new Mutation(…)`, or with a method `Scope::backend()`.
    pub(super) fn policy(
        &mut self,
        expression: &Expression,
        class: &Class,
        method: Option<&str>,
        arguments: &[Argument],
    ) -> Result<Value> {
        let mut values = Vec::new();
        for argument in arguments {
            if argument.name.is_some() {
                return unsupported(expression, "no counterpart for these arguments");
            }
            match argument.is_spread {
                true => values.extend(self.array(&argument.value)?.values().cloned()),
                false => values.push(self.value(&argument.value)?),
            }
        }
        let class = match class {
            Class::Name(name) if name == MAP => Some("Map"),
            Class::Name(name) => name.strip_prefix(POLICY),
            Class::Expression(_) => None,
        };
        match class.and_then(|class| create(class, method, &values)) {
            Some(value) => Ok(value),
            None => unsupported(expression, "no counterpart for this part of a policy"),
        }
    }

    /// `HashProxy::urls(…)->withType(…)`
    pub(super) fn policy_method(
        &mut self,
        expression: &Expression,
        proxy: &Expression,
        name: &str,
        arguments: &[Argument],
    ) -> Result<Value> {
        let proxy = self.value(proxy)?;
        let text = of(&proxy, "source").and_then(Value::as_str);
        let start = format!("{HASH_PROXY}{{\"type\":\"sha256\"");
        let rest = text.and_then(|text| text.strip_prefix(start.as_str()));
        if let ("withType", Some(rest), [argument]) = (name, rest, arguments)
            && let Some(kind) = case(&self.value(&argument.value)?, "HashType")
        {
            let text = format!("{HASH_PROXY}{{\"type\":\"{kind}\"{rest}");
            return Ok(object("source", text.into()));
        }
        unsupported(expression, "no counterpart for this part of a policy")
    }
}

/// The policies of a file by scope.
pub(super) fn policies(expression: &Expression, value: Value) -> Result<Value> {
    if let Some(map) = of(&value, "map") {
        return Ok(map.clone());
    }
    match &value {
        Value::Array(array) if array.is_empty() => Ok(value),
        _ => unsupported(expression, "the file returns no policies"),
    }
}

/// The object a constructor or a static method creates, `None` when that is not understood.
fn create(class: &str, method: Option<&str>, arguments: &[Value]) -> Option<Value> {
    let texts = || {
        arguments
            .iter()
            .map(Value::as_str)
            .collect::<Option<Vec<_>>>()
    };
    let scope = |name: &str| object("scope", name.into());
    let is_site = |name: &str| is_token(name) && !name.contains('.');
    match (class, method, arguments) {
        ("Map", Some("fromEntries"), entries) => {
            let mut map = Array::new();
            for entry in entries {
                let mut parts = entry.as_array()?.values();
                let (scope, mutations) = (parts.next()?, parts.next()?);
                let mutations = of(mutations, "collection")?.clone();
                map.insert(of(scope, "scope")?.as_str()?, mutations);
            }
            Some(object("map", map.into()))
        }
        ("Scope", Some(name @ ("backend" | "frontend")), []) => Some(scope(name)),
        ("Scope", Some("frontendSiteIdentifier"), [Value::String(site)]) if is_site(site) => {
            Some(scope(&format!("frontend.{site}")))
        }
        ("Scope", Some("from"), [Value::String(name)]) => {
            let is_known = ["backend", "frontend"].contains(&name.as_str())
                || name.strip_prefix("frontend.").is_some_and(is_site);
            is_known.then(|| scope(name))
        }
        ("MutationCollection", None, mutations) => {
            let mutations = mutations.iter().map(|value| of(value, "mutation").cloned());
            let mutations = Array::list(mutations.collect::<Option<Vec<_>>>()?);
            Some(object(
                "collection",
                mapping([("mutations", mutations.into())]),
            ))
        }
        ("Mutation", None, [mode, directive, sources @ ..]) => {
            let mode = case(mode, "MutationMode")?;
            let directive = case(directive, "Directive")?;
            let mut texts: Vec<String> = Vec::new();
            for value in sources {
                let text = source(value)?;
                // It vetoes those before
                if text == "'none'" {
                    texts.clear();
                }
                texts.push(text);
            }
            if mode == "remove" && !texts.is_empty() {
                return None;
            }
            let sources = Array::list(texts.into_iter().map(Value::from));
            let mutation = mapping([
                ("mode", mode.into()),
                ("directive", directive.into()),
                ("sources", sources.into()),
            ]);
            Some(object("mutation", mutation))
        }
        // A raw value with a wildcard would be an address when it is read again
        ("UriValue" | "RawValue", None, [Value::String(text)])
            if is_token(text) && (class == "UriValue" || !text.contains(['*', '%'])) =>
        {
            Some(object("source", text.as_str().into()))
        }
        ("HashValue", method, [Value::String(text), kind @ ..]) if kind.len() < 2 => {
            let kind = match kind.first() {
                Some(kind) => case(kind, "HashType")?,
                None => "sha256",
            };
            let value = match method {
                Some("hash") => {
                    let kinds = [HashType::Sha256, HashType::Sha384, HashType::Sha512];
                    let kind = kinds.into_iter().find(|known| known.value() == kind)?;
                    HashValue::hash(text.as_bytes(), kind)
                }
                None | Some("create") => HashValue::from_string(&format!("{kind}-{text}"))?,
                Some("fromString" | "parse") => HashValue::from_string(text)?,
                _ => return None,
            };
            Some(object("source", format!("'{}'", value.export()).into()))
        }
        ("HashProxy", Some("glob"), [Value::String(glob)]) => {
            hash_proxy("glob", glob.as_str().into())
        }
        ("HashProxy", Some("urls"), [_, ..]) => hash_proxy("urls", texts()?.into()),
        ("HashProxy", Some("resource"), [_, ..]) => hash_proxy("resources", texts()?.into()),
        _ => None,
    }
}
