//! `HashProxy`: `'hash-proxy-{"type":"sha256","glob":"EXT:site/Resources/Public/*.js"}'` stands for
//! the hashes of files or of the answers of addresses, computed when the policy is sent.

use typo3_page_renderer::csp::{HashType, HashValue};
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};
use typo3_site::uri::Uri;

use crate::Error;

const PREFIX: &str = "'hash-proxy-";

#[derive(Debug, Clone)]
enum Target {
    Glob(String),
    Resources(Vec<String>),
    Urls(Vec<String>),
}

#[derive(Debug, Clone)]
pub struct HashProxy {
    kind: HashType,
    target: Target,
}

/// Where the contents come from.
pub trait HashContents {
    /// The files a pattern matches, by name.
    fn glob(&self, pattern: &str) -> Result<Vec<Vec<u8>>, Error>;
    /// A system resource like `EXT:site/Resources/Public/main.js`.
    fn resource(&self, identifier: &str) -> Result<Vec<u8>, Error>;
    /// The hash of the answer, `None` if the request fails.
    fn url(&self, url: &str, kind: HashType) -> Result<Option<HashValue>, Error>;
}

impl HashProxy {
    pub(crate) fn knows(text: &str) -> bool {
        text.starts_with(PREFIX) && text.ends_with('\'')
    }

    /// `HashProxy::parse()`. Whether files exist only shows later.
    pub(crate) fn parse(text: &str) -> Result<Self, Error> {
        let invalid = || Error::exception(1678619395, "Cannot parse payload");
        let json = text
            .strip_prefix(PREFIX)
            .and_then(|text| text.strip_suffix('\''));
        let json = crate::reporting::decode(json.unwrap_or_default());
        let Some(Value::Array(properties)) = json else {
            return Err(invalid());
        };
        let list = |name: &str| match properties.at(&[name]) {
            Some(Value::Array(list)) => list
                .values()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect(),
            _ => Vec::new(),
        };
        let glob = properties
            .at(&["glob"])
            .and_then(Value::as_str)
            .unwrap_or_default();
        let (resources, urls) = (list("resources"), list("urls"));
        let target = if !glob.is_empty() {
            Target::Glob(glob.to_string())
        } else if !resources.is_empty() {
            Target::Resources(resources)
        } else if !urls.is_empty() {
            let has_file = |url: &String| {
                Uri::parse(url).is_ok_and(|uri| !uri.path.trim_matches('/').is_empty())
            };
            if let Some(url) = urls.iter().find(|url| !has_file(url)) {
                let message = format!("Value \"{url}\" is not a valid file-like URL");
                return Err(Error::exception(1678616641, message));
            }
            Target::Urls(urls)
        } else {
            return Err(invalid());
        };
        let kind = properties
            .at(&["type"])
            .and_then(Value::as_str)
            .unwrap_or_default();
        let kind = [HashType::Sha256, HashType::Sha384, HashType::Sha512]
            .into_iter()
            .find(|known| known.value() == kind)
            .ok_or_else(|| Error::value(format!("\"{kind}\" is not a type of a hash")))?;
        Ok(Self { kind, target })
    }

    /// `serialize()`.
    pub(crate) fn serialize(&self) -> String {
        let list = |list: &[String]| {
            Value::Array(list.iter().map(|item| Value::from(item.as_str())).collect())
        };
        let (name, target) = match &self.target {
            Target::Glob(pattern) => ("glob", Value::from(pattern.as_str())),
            Target::Resources(resources) => ("resources", list(resources)),
            Target::Urls(urls) => ("urls", list(urls)),
        };
        let properties: Array = [
            (Key::from("type"), Value::from(self.kind.value())),
            (Key::from(name), target),
        ]
        .into_iter()
        .collect();
        // JSON_UNESCAPED_SLASHES
        let json = typo3_php::format::json_encode(&Value::Array(properties), 64);
        format!(
            "{PREFIX}{}'",
            String::from_utf8_lossy(&json.unwrap_or_default())
        )
    }

    /// `compile()`: the hashes without duplicates.
    pub(crate) fn compile(&self, contents: &dyn HashContents) -> Result<String, Error> {
        let files = match &self.target {
            Target::Glob(pattern) => {
                let files = contents.glob(pattern)?;
                if files.is_empty() {
                    let message = "Glob pattern did not resolve any files";
                    return Err(Error::exception(1678615628, message));
                }
                files
            }
            Target::Resources(resources) => {
                let read = |resource: &String| contents.resource(resource);
                resources.iter().map(read).collect::<Result<_, _>>()?
            }
            Target::Urls(urls) => {
                let hash = |url: &String| contents.url(url, self.kind);
                let hashes: Vec<_> = urls.iter().map(hash).collect::<Result<_, _>>()?;
                return Ok(join(hashes.into_iter().flatten()));
            }
        };
        let hash = |file: &Vec<u8>| HashValue::hash(file, self.kind);
        Ok(join(files.iter().map(hash)))
    }
}

fn join(all: impl Iterator<Item = HashValue>) -> String {
    let mut hashes: Vec<String> = Vec::new();
    for hash in all {
        let hash = format!("'{}'", hash.export());
        if !hashes.contains(&hash) {
            hashes.push(hash);
        }
    }
    hashes.join(" ")
}
