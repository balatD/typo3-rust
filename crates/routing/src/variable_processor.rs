//! `Enhancer\VariableProcessor`: route variable names for namespaced, nested and long
//! argument names, deflated (hashed) for Symfony and inflated back.

use std::cell::RefCell;
use std::collections::HashMap;

use md5::{Digest, Md5};
use typo3_php::pcre;
use typo3_site::value::{Array, Key, Value};

use crate::Error;

const LEVEL_DELIMITER: &str = "___";
const ARGUMENT_SEPARATOR: &str = "/";

/// `empty()` of a string.
pub(crate) fn php_empty(value: &str) -> bool {
    value.is_empty() || value == "0"
}

/// `array_map('strval', $arguments)`.
fn strval_arguments(arguments: &Array) -> Vec<(Key, String)> {
    arguments
        .iter()
        .map(|(key, value)| (key.clone(), value.to_php_string()))
        .collect()
}

/// `str_replace($search, $replace, $subject)` with arrays: pairs applied one after another.
pub(crate) fn str_replace_pairs(pairs: &[(String, String)], subject: &str) -> String {
    let mut subject = subject.to_string();
    for (search, replace) in pairs {
        if !search.is_empty() {
            subject = subject.replace(search.as_str(), replace);
        }
    }
    subject
}

/// A processor per enhancer instance; it remembers the hashes and nested names it created.
#[derive(Debug, Default)]
pub(crate) struct VariableProcessor {
    hashes: RefCell<HashMap<String, String>>,
    nested_values: RefCell<HashMap<String, String>>,
}

impl VariableProcessor {
    fn add_hash(&self, value: &str) -> String {
        if !requires_hashing(value) {
            return value.to_string();
        }
        let hash = generate_hash(value);
        self.hashes
            .borrow_mut()
            .insert(hash.clone(), value.to_string());
        hash
    }

    fn resolve_hash(&self, hash: &str) -> Result<String, Error> {
        if hash.len() < 31 {
            return Ok(hash.to_string());
        }
        self.hashes
            .borrow()
            .get(hash)
            .cloned()
            .ok_or_else(|| Error::new("OutOfRangeException", 1537633463, "Hash not resolvable"))
    }

    fn add_nested_value(&self, value: &str) -> String {
        if !value.contains(ARGUMENT_SEPARATOR) {
            return value.to_string();
        }
        let nested = value.replace(ARGUMENT_SEPARATOR, LEVEL_DELIMITER);
        self.nested_values
            .borrow_mut()
            .insert(nested.clone(), value.to_string());
        nested
    }

    fn resolve_nested_value(&self, value: &str) -> String {
        if !value.contains(LEVEL_DELIMITER) {
            return value.to_string();
        }
        self.nested_values
            .borrow()
            .get(value)
            .cloned()
            .unwrap_or_else(|| value.to_string())
    }

    /// `deflateRoutePath()`.
    pub fn deflate_route_path(
        &self,
        route_path: &str,
        namespace: Option<&str>,
        arguments: &Array,
    ) -> String {
        self.process_route_path(route_path, |names| {
            self.deflate_values(names, namespace, arguments, true)
        })
        .unwrap_or_else(|_| route_path.to_string())
    }

    fn process_route_path(
        &self,
        route_path: &str,
        process: impl FnOnce(Vec<String>) -> Result<Vec<String>, Error>,
    ) -> Result<String, Error> {
        let found = pcre::preg_match_all(
            br"#\{(?P<modifier>!)?(?P<name>[^}]+)\}#",
            route_path.as_bytes(),
        )
        .unwrap_or_default();
        if found.is_empty() {
            return Ok(route_path.to_string());
        }
        let text =
            |bytes: Option<&[u8]>| String::from_utf8_lossy(bytes.unwrap_or_default()).into_owned();
        let names: Vec<String> = found
            .iter()
            .map(|captures| text(captures.name("name")))
            .collect();
        let processed = process(names)?;
        let pairs: Vec<(String, String)> = found
            .iter()
            .zip(processed)
            .map(|(captures, name)| {
                let modifier = text(captures.name("modifier"));
                (text(captures.get(0)), format!("{{{modifier}{name}}}"))
            })
            .collect();
        Ok(str_replace_pairs(&pairs, route_path))
    }

    /// `deflateNamespaceParameters()`.
    pub fn deflate_namespace_parameters(
        &self,
        parameters: &Array,
        namespace: &str,
        arguments: &Array,
    ) -> Array {
        let namespaced = match parameters.get(namespace) {
            Some(Value::Array(namespaced)) if !php_empty(namespace) && !namespaced.is_empty() => {
                namespaced
            }
            _ => return parameters.clone(),
        };
        let deflated = self.deflate_keys(namespaced, Some(namespace), arguments, false);
        let deflated = self.deflate_array(&deflated, "");
        let mut parameters = parameters.clone();
        parameters.remove(namespace);
        crate::php::array_merge(&parameters, &deflated)
    }

    /// `inflateNamespaceParameters()`.
    pub fn inflate_namespace_parameters(
        &self,
        parameters: &Array,
        namespace: &str,
        arguments: &Array,
    ) -> Result<Array, Error> {
        if php_empty(namespace) || parameters.is_empty() {
            return Ok(parameters.clone());
        }
        let mut parameters = self.inflate_array(parameters, Some(namespace), arguments)?;
        if !arguments.is_empty()
            && let Some(Value::Array(namespaced)) = parameters.get(namespace)
            && !namespaced.is_empty()
        {
            let inflated = self.inflate_keys(namespaced, None, arguments, false)?;
            parameters.insert(namespace, Value::Array(inflated));
        }
        Ok(parameters)
    }

    /// `deflateParameters()`.
    pub fn deflate_parameters(&self, parameters: &Array, arguments: &Array) -> Array {
        let parameters = self.deflate_keys(parameters, None, arguments, false);
        self.deflate_array(&parameters, "")
    }

    /// `inflateParameters()`.
    pub fn inflate_parameters(
        &self,
        parameters: &Array,
        arguments: &Array,
    ) -> Result<Array, Error> {
        let parameters = self.inflate_array(parameters, None, arguments)?;
        self.inflate_keys(&parameters, None, arguments, false)
    }

    /// `deflateKeys()` of the names of an array.
    pub fn deflate_names(
        &self,
        names: Vec<String>,
        namespace: Option<&str>,
        arguments: &Array,
    ) -> Vec<String> {
        if names.is_empty() || (arguments.is_empty() && namespace.is_none_or(php_empty)) {
            return names;
        }
        self.deflate_values(names, namespace, arguments, true)
            .unwrap_or_default()
    }

    /// `deflateKeys()`.
    pub fn deflate_keys(
        &self,
        items: &Array,
        namespace: Option<&str>,
        arguments: &Array,
        hash: bool,
    ) -> Array {
        if items.is_empty() || (arguments.is_empty() && namespace.is_none_or(php_empty)) {
            return items.clone();
        }
        let keys = self
            .deflate_values(
                items.keys().map(Key::to_php_string).collect(),
                namespace,
                arguments,
                hash,
            )
            .unwrap_or_default();
        keys.into_iter()
            .zip(items.values().cloned())
            .map(|(key, value)| (Key::from(key), value))
            .collect()
    }

    /// `inflateKeys()`.
    fn inflate_keys(
        &self,
        items: &Array,
        namespace: Option<&str>,
        arguments: &Array,
        hash: bool,
    ) -> Result<Array, Error> {
        if items.is_empty() || (arguments.is_empty() && namespace.is_none_or(php_empty)) {
            return Ok(items.clone());
        }
        let keys = self.inflate_values(
            items.keys().map(Key::to_php_string).collect(),
            namespace,
            arguments,
            hash,
        )?;
        Ok(keys
            .into_iter()
            .zip(items.values().cloned())
            .map(|(key, value)| (Key::from(key), value))
            .collect())
    }

    fn deflate_values(
        &self,
        values: Vec<String>,
        namespace: Option<&str>,
        arguments: &Array,
        hash: bool,
    ) -> Result<Vec<String>, Error> {
        if values.is_empty() || (arguments.is_empty() && namespace.is_none_or(php_empty)) {
            return Ok(values);
        }
        let prefix = match namespace {
            Some(namespace) if !php_empty(namespace) => format!("{namespace}{LEVEL_DELIMITER}"),
            _ => String::new(),
        };
        let arguments = strval_arguments(arguments);
        Ok(values
            .into_iter()
            .map(|value| {
                let key = Key::from(value.as_str());
                let value = arguments
                    .iter()
                    .find(|(name, _)| *name == key)
                    .map_or(value, |(_, mapped)| mapped.clone());
                let value = format!("{prefix}{}", self.add_nested_value(&value));
                if hash { self.add_hash(&value) } else { value }
            })
            .collect())
    }

    fn inflate_values(
        &self,
        values: Vec<String>,
        namespace: Option<&str>,
        arguments: &Array,
        hash: bool,
    ) -> Result<Vec<String>, Error> {
        if values.is_empty() || (arguments.is_empty() && namespace.is_none_or(php_empty)) {
            return Ok(values);
        }
        let arguments = strval_arguments(arguments);
        let prefix = match namespace {
            Some(namespace) if !php_empty(namespace) => format!("{namespace}{LEVEL_DELIMITER}"),
            _ => String::new(),
        };
        values
            .into_iter()
            .map(|value| {
                let mut value = if hash {
                    self.resolve_hash(&value)?
                } else {
                    value
                };
                if !prefix.is_empty()
                    && let Some(stripped) = value.strip_prefix(&prefix)
                {
                    value = stripped.to_string();
                }
                let value = self.resolve_nested_value(&value);
                Ok(arguments
                    .iter()
                    .find(|(_, mapped)| *mapped == value)
                    .map_or(value, |(name, _)| name.to_php_string()))
            })
            .collect()
    }

    /// `deflateArray()`.
    fn deflate_array(&self, array: &Array, prefix: &str) -> Array {
        let mut prefix = prefix.to_string();
        if !prefix.is_empty() && !prefix.ends_with(LEVEL_DELIMITER) {
            prefix.push_str(LEVEL_DELIMITER);
        }
        let mut result = Array::new();
        for (key, value) in array.iter() {
            match value {
                Value::Array(nested) => {
                    let nested = self.deflate_array(
                        nested,
                        &format!("{prefix}{}{LEVEL_DELIMITER}", key.to_php_string()),
                    );
                    result = crate::php::array_replace(&result, &nested);
                }
                value => {
                    let key = self.add_hash(&format!("{prefix}{}", key.to_php_string()));
                    result.insert(Key::from(key), value.clone());
                }
            }
        }
        result
    }

    /// `inflateArray()`.
    fn inflate_array(
        &self,
        array: &Array,
        namespace: Option<&str>,
        arguments: &Array,
    ) -> Result<Array, Error> {
        let mut result = Array::new();
        for (key, value) in array.iter() {
            let inflated = self.resolve_hash(&key.to_php_string())?;
            let inflated = self.inflate_nested_value(&inflated, namespace, arguments);
            let steps: Vec<&str> = inflated.split(LEVEL_DELIMITER).collect();
            set_path(&mut result, &steps, value.clone());
        }
        Ok(result)
    }

    fn inflate_nested_value(
        &self,
        value: &str,
        namespace: Option<&str>,
        arguments: &Array,
    ) -> String {
        let namespace = namespace.filter(|namespace| !php_empty(namespace));
        let prefix = namespace.map_or(String::new(), |namespace| {
            format!("{namespace}{LEVEL_DELIMITER}")
        });
        if namespace.is_some() && !value.starts_with(&prefix) {
            return value.to_string();
        }
        let arguments = strval_arguments(arguments);
        let possible_key = value.get(prefix.len()..).unwrap_or_default();
        let Some(nested) = self.nested_values.borrow().get(possible_key).cloned() else {
            return value.to_string();
        };
        if !arguments.iter().any(|(_, mapped)| *mapped == nested) {
            return value.to_string();
        }
        format!("{prefix}{nested}")
    }
}

/// `$pointer = &$pointer[$step]` for each step, then `$pointer = $value`.
fn set_path(array: &mut Array, steps: &[&str], value: Value) {
    let key = Key::from(steps[0]);
    if steps.len() == 1 {
        array.insert(key, value);
        return;
    }
    if !matches!(array.get(key.clone()), Some(Value::Array(_))) {
        array.insert(key.clone(), Value::Array(Array::new()));
    }
    let nested = array
        .get_mut(key)
        .and_then(Value::as_array_mut)
        .expect("inserted above");
    set_path(nested, &steps[1..], value);
}

fn requires_hashing(value: &str) -> bool {
    value.len() >= 31
        || value
            .bytes()
            .any(|byte| !(byte.is_ascii_alphanumeric() || byte == b'_'))
}

fn generate_hash(value: &str) -> String {
    let digest = Md5::digest(value.as_bytes());
    let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    let mut hash = hex[..31].to_string();
    let first = hash.as_bytes()[0];
    if first.is_ascii_digit() {
        let replacement = (b'o' + (first - b'0')) as char;
        hash.replace_range(0..1, &replacement.to_string());
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_like_upstream() {
        let processor = VariableProcessor::default();
        let arguments = Array::new();
        assert_eq!(
            processor.deflate_route_path(
                "/list/{page}/{!category}",
                Some("tx_news_pi1"),
                &arguments
            ),
            "/list/{tx_news_pi1___page}/{!tx_news_pi1___category}"
        );
        assert_eq!(
            processor.deflate_route_path(
                "/list/{page/nested}",
                Some("tx_news_pi1_long_namespace"),
                &arguments
            ),
            format!(
                "/list/{{{}}}",
                generate_hash("tx_news_pi1_long_namespace___page___nested")
            )
        );
        assert_eq!(
            processor.deflate_route_path("/list/{page}", None, &arguments),
            "/list/{page}"
        );
    }
}
