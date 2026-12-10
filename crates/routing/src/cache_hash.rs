//! `CacheHashCalculator` and `CacheHashConfiguration` of `typo3/sysext/frontend`, and the
//! cHash check of the `PageArgumentValidator` middleware.

use indexmap::IndexMap;
use md5::Md5;
use sha3::{Digest, Sha3_256};
use typo3_site::uri::Uri;
use typo3_site::value::{Array, Key, Value};

use crate::page_arguments::PageArguments;
use crate::php::{http_build_query, ksort, lossy, rawurldecode, serialize};
use crate::{Configuration, Error};

const CACHED_PARAMETERS_WHITELIST: &str = "cachedParametersWhiteList";
const EXCLUDED_PARAMETERS: &str = "excludedParameters";
const EXCLUDED_PARAMETERS_IF_EMPTY: &str = "excludedParametersIfEmpty";
const REQUIRED_CACHE_HASH_PRESENCE_PARAMETERS: &str = "requireCacheHashPresenceParameters";
const EXCLUDE_ALL_EMPTY_PARAMETERS: &str = "excludeAllEmptyParameters";
const ASPECTS: [&str; 4] = [
    CACHED_PARAMETERS_WHITELIST,
    EXCLUDED_PARAMETERS,
    EXCLUDED_PARAMETERS_IF_EMPTY,
    REQUIRED_CACHE_HASH_PRESENCE_PARAMETERS,
];

/// `CacheHashConfiguration`: parameter names per aspect, by indicator (`=`, `^`, `~`).
#[derive(Debug, Clone, Default)]
pub struct CacheHashConfiguration {
    exclude_all_empty_parameters: bool,
    data: IndexMap<&'static str, IndexMap<char, Vec<String>>>,
}

fn logic(code: i64, message: String) -> Error {
    Error::new("LogicException", code, message)
}

impl CacheHashConfiguration {
    /// From `$GLOBALS['TYPO3_CONF_VARS']['FE']['cacheHash']`.
    pub fn new(configuration: &Array) -> Result<Self, Error> {
        let mut result = Self {
            exclude_all_empty_parameters: configuration
                .get(EXCLUDE_ALL_EMPTY_PARAMETERS)
                .is_some_and(Value::truthy),
            data: IndexMap::new(),
        };
        for aspect in ASPECTS {
            let Some(values) = configuration.get(aspect).filter(|value| value.truthy()) else {
                continue;
            };
            let Value::Array(values) = values else {
                return Err(logic(
                    1580225311,
                    format!("Expected array value, got {}", values.gettype()),
                ));
            };
            let mut data: IndexMap<char, Vec<String>> = IndexMap::new();
            for value in values.values() {
                if !value.is_scalar() {
                    return Err(logic(
                        1580225312,
                        format!("Expected scalar value, got {}", value.gettype()),
                    ));
                }
                if *value == Value::String(String::new()) {
                    continue;
                }
                let mut string = value.to_php_string();
                let first = match value {
                    Value::String(string) => string
                        .chars()
                        .next()
                        .filter(|c| matches!(c, '^' | '~' | '=')),
                    _ => None,
                };
                let indicator = first.unwrap_or_else(|| {
                    string = format!("={string}");
                    '='
                });
                if string.len() == 1 {
                    return Err(logic(
                        1580225313,
                        format!("Empty value after {indicator} indicator"),
                    ));
                }
                data.entry(indicator)
                    .or_default()
                    .push(string[1..].to_string());
            }
            if !data.is_empty() {
                result.data.insert(aspect, data);
            }
        }
        Ok(result)
    }

    fn data(&self, aspect: &str, indicator: char) -> &[String] {
        self.data
            .get(aspect)
            .and_then(|data| data.get(&indicator))
            .map_or(&[], Vec::as_slice)
    }

    /// `applies()`.
    pub fn applies(&self, aspect: &str, value: &str) -> bool {
        self.data(aspect, '=').iter().any(|item| item == value)
            || self
                .data(aspect, '~')
                .iter()
                .any(|item| value.contains(item.as_str()))
            || self
                .data(aspect, '^')
                .iter()
                .any(|item| value.starts_with(item.as_str()))
    }

    /// `hasData()`.
    pub fn has_data(&self, aspect: &str) -> bool {
        self.data.contains_key(aspect)
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// `hash_hmac('sha3-256', ...)`.
fn hmac_sha3_256(key: &[u8], message: &[u8]) -> String {
    const BLOCK_SIZE: usize = 136;
    let mut key = if key.len() > BLOCK_SIZE {
        Sha3_256::digest(key).to_vec()
    } else {
        key.to_vec()
    };
    key.resize(BLOCK_SIZE, 0);
    let pad = |byte: u8| key.iter().map(|k| k ^ byte).collect::<Vec<u8>>();
    let inner = Sha3_256::new()
        .chain_update(pad(0x36))
        .chain_update(message)
        .finalize();
    let outer = Sha3_256::new()
        .chain_update(pad(0x5c))
        .chain_update(inner)
        .finalize();
    hex(&outer)
}

/// `CacheHashCalculator`.
#[derive(Debug, Clone)]
pub struct CacheHashCalculator {
    configuration: CacheHashConfiguration,
    encryption_key: String,
}

impl CacheHashCalculator {
    pub fn new(configuration: &Configuration) -> Result<Self, Error> {
        Ok(Self {
            configuration: CacheHashConfiguration::new(&configuration.cache_hash)?,
            encryption_key: configuration.encryption_key.clone(),
        })
    }

    /// `calculateCacheHash()`.
    pub fn calculate_cache_hash(&self, parameters: &Array) -> String {
        if parameters.is_empty() {
            return String::new();
        }
        let mut parameters = parameters.clone();
        parameters.remove("encryptionKey");
        if parameters.is_empty() {
            return String::new();
        }
        let parameters = ksort(&parameters);
        let secret = format!(
            "{}TYPO3\\CMS\\Frontend\\Page\\CacheHashCalculator",
            self.encryption_key
        );
        hmac_sha3_256(
            secret.as_bytes(),
            serialize(&Value::Array(parameters)).as_bytes(),
        )
    }

    /// `calculateLegacyCacheHash()`.
    pub fn calculate_legacy_cache_hash(&self, parameters: &Array) -> String {
        if parameters.is_empty() {
            return String::new();
        }
        let mut parameters = parameters.clone();
        parameters.insert("encryptionKey", Value::String(self.encryption_key.clone()));
        let parameters = ksort(&parameters);
        hex(&Md5::digest(
            serialize(&Value::Array(parameters)).as_bytes(),
        ))
    }

    /// `generateForParameters()`.
    pub fn generate_for_parameters(&self, query: &str) -> Result<String, Error> {
        Ok(self.calculate_cache_hash(&self.relevant_parameters(query)?))
    }

    /// `doParametersRequireCacheHash()`.
    pub fn parameters_require_cache_hash(&self, query: &str) -> bool {
        if !self
            .configuration
            .has_data(REQUIRED_CACHE_HASH_PRESENCE_PARAMETERS)
        {
            return false;
        }
        split_query(query).keys().any(|name| {
            self.configuration.applies(
                REQUIRED_CACHE_HASH_PRESENCE_PARAMETERS,
                &name.to_php_string(),
            )
        })
    }

    /// `getRelevantParameters()`.
    pub fn relevant_parameters(&self, query: &str) -> Result<Array, Error> {
        let parameters = split_query(query);
        let mut relevant = Array::new();
        for (key, value) in parameters.iter() {
            let name = key.to_php_string();
            let is_admin = matches!(key, Key::String(name) if ["ADMCMD_simUser", "ADMCMD_simTime", "ADMCMD_prev"].contains(&name.as_str()));
            let is_core = matches!(key, Key::String(name) if ["id", "type", "no_cache", "cHash", "MP", "logintype"].contains(&name.as_str()));
            if is_admin || self.configuration.applies(EXCLUDED_PARAMETERS, &name) || is_core {
                continue;
            }
            if self.configuration.has_data(CACHED_PARAMETERS_WHITELIST)
                && !self
                    .configuration
                    .applies(CACHED_PARAMETERS_WHITELIST, &name)
            {
                continue;
            }
            let empty = value.to_php_string().is_empty();
            if empty
                && (self.configuration.exclude_all_empty_parameters
                    || self
                        .configuration
                        .applies(EXCLUDED_PARAMETERS_IF_EMPTY, &name))
            {
                continue;
            }
            relevant.insert(key.clone(), value.clone());
        }
        if !relevant.is_empty() {
            let id = parameters.get("id").cloned().unwrap_or(Value::Null);
            if !id.truthy() {
                return Err(Error::new(
                    "RuntimeException",
                    1467983513,
                    "ID parameter needs to be passed for the cHash calculation!",
                ));
            }
            relevant.insert("id", id);
            relevant = ksort(&relevant);
        }
        Ok(relevant)
    }
}

/// `splitQueryStringToArray()`.
fn split_query(query: &str) -> Array {
    let mut result = Array::new();
    for parameter in query.trim_start_matches('?').split('&') {
        if parameter.is_empty() || parameter == "0" {
            continue;
        }
        let parts: Vec<&str> = parameter.split('=').map(crate::php::trim).collect();
        let name = parts[0];
        let value = parts.get(1).copied().unwrap_or_default();
        if crate::php::trim(name).is_empty() {
            continue;
        }
        result.insert(
            Key::from(lossy(rawurldecode(name.as_bytes()))),
            Value::String(lossy(rawurldecode(value.as_bytes()))),
        );
    }
    result
}

/// What `PageArgumentValidator` does with the arguments of a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CacheHashValidation {
    /// The request is handled with caching allowed.
    Valid,
    /// A cHash was given that nothing needs: a 308 redirect to this URI.
    Redirect { location: Uri },
    /// 404, "Request parameters could not be validated (&cHash comparison failed)".
    ComparisonFailed,
    /// 404, "Request parameters could not be validated (&cHash empty)".
    Empty,
    /// The request is handled with caching disabled.
    CachingDisabled,
}

fn relevant_for_arguments(
    calculator: &CacheHashCalculator,
    arguments: &PageArguments,
) -> Result<Array, Error> {
    let mut parameters = arguments.dynamic_arguments().clone();
    parameters.insert("id", Value::Int(arguments.page_id()));
    calculator.relevant_parameters(&http_build_query(&parameters))
}

/// `PageArgumentValidator::process()` for the routing result of a request to `uri`.
pub fn validate_cache_hash(
    arguments: &PageArguments,
    uri: &Uri,
    configuration: &Configuration,
) -> Result<CacheHashValidation, Error> {
    let calculator = CacheHashCalculator::new(configuration)?;
    let page_not_found = configuration.page_not_found_on_cache_hash_error;
    let cache_hash = arguments
        .arguments()
        .get("cHash")
        .filter(|value| value.is_scalar())
        .map(Value::to_php_string)
        .unwrap_or_default();
    let dynamic = arguments.dynamic_arguments();
    if cache_hash.is_empty() && dynamic.is_empty() {
        return Ok(CacheHashValidation::Valid);
    }
    let relevant = relevant_for_arguments(&calculator, arguments)?;
    if !cache_hash.is_empty() {
        if relevant.is_empty() {
            let mut query = dynamic.clone();
            query.remove("cHash");
            return Ok(CacheHashValidation::Redirect {
                location: crate::uri::with_query(uri, &http_build_query(&query))?,
            });
        }
        if calculator.calculate_cache_hash(&relevant) == cache_hash
            || (configuration.cache_hash_flag("fallbackToLegacyHash")
                && calculator.calculate_legacy_cache_hash(&relevant) == cache_hash)
        {
            return Ok(CacheHashValidation::Valid);
        }
        return Ok(if page_not_found {
            CacheHashValidation::ComparisonFailed
        } else {
            CacheHashValidation::CachingDisabled
        });
    }
    if !configuration.cache_hash_flag("enforceValidation") {
        if !calculator.parameters_require_cache_hash(&http_build_query(dynamic)) {
            return Ok(CacheHashValidation::Valid);
        }
        return Ok(if page_not_found {
            CacheHashValidation::Empty
        } else {
            CacheHashValidation::CachingDisabled
        });
    }
    if relevant.is_empty() {
        return Ok(CacheHashValidation::Valid);
    }
    Ok(if page_not_found {
        CacheHashValidation::Empty
    } else {
        CacheHashValidation::CachingDisabled
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_like_upstream() {
        let configuration = Configuration {
            encryption_key: "4408d27a916d51e624b69af3554f516dbab61037a9f7b9fd6f81b4d3bedeccb6"
                .to_string(),
            ..Configuration::default()
        };
        let calculator = CacheHashCalculator::new(&configuration).unwrap();
        let parameters: Array = [("id", "1100"), ("testing[value]", "1")]
            .into_iter()
            .map(|(key, value)| (Key::from(key), Value::from(value)))
            .collect();
        assert_eq!(calculator.calculate_cache_hash(&parameters).len(), 64);
        assert_eq!(
            hmac_sha3_256(b"key", b"The quick brown fox jumps over the lazy dog"),
            "8c6e0683409427f8931711b10ca92a506eb1fafa48fadd66d76126f47ac2c333"
        );
    }
}
