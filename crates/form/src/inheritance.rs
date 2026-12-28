//! `InheritancesResolverService`: replaces `__inheritances` by the parts of the configuration it
//! names. Deprecated in TYPO3 v14, still in use by configurations of extensions.

use std::collections::HashMap;

use typo3_extbase::{Error, Result};
use typo3_php::php::type_name;
use typo3_php::sort::ksort;
use typo3_php::standard::array_replace_recursive;
use typo3_php::{Array, Key, Value};

use crate::array::{isset, key_string, value_by_path};
use crate::class;

const OPERATOR: &str = "__inheritances";
const MAXIMUM_DEPTH: usize = 50;

struct Resolver<'a> {
    reference: &'a Array,
    /// The inherited paths by the path they are checked for.
    stack: HashMap<String, Vec<String>>,
    path_to_check: String,
    depth: usize,
}

/// `getResolvedConfiguration()`.
pub(crate) fn resolve(configuration: &Array) -> Result<Array> {
    let mut resolver = Resolver {
        reference: configuration,
        stack: HashMap::new(),
        path_to_check: String::new(),
        depth: 0,
    };
    let resolved = resolver.resolve(configuration, &mut Vec::new(), true)?;
    Ok(remove_operator(&resolved))
}

fn cycle(code: i64, message: String) -> Error {
    Error::new(
        class!("Mvc\\Configuration\\Exception\\CycleInheritancesException"),
        code,
        message,
    )
}

fn has_operator(value: &Option<Value>) -> bool {
    matches!(value, Some(Value::Array(array)) if isset(array, OPERATOR).is_some())
}

/// `removeVendorNamespaceFromInheritancePath()` of an entry, which has to be a string.
fn inheritance_path(value: &Value) -> Result<String> {
    let path = value.as_str().ok_or_else(|| {
        Error::new(
            typo3_php::Error::TYPE_ERROR,
            0,
            format!(
                "{}: Argument #1 ($inheritancePath) must be of type string, {} given",
                class!("Mvc\\Configuration\\InheritancesResolverService::removeVendorNamespaceFromInheritancePath()"),
                type_name(value)
            ),
        )
    })?;
    let path = path.strip_prefix("TYPO3.CMS.Form.").unwrap_or(path);
    if path.is_empty() {
        return Err(Error::new(
            "RuntimeException",
            1341397767,
            "Path must not be empty",
        ));
    }
    Ok(path.to_owned())
}

impl Resolver<'_> {
    fn value(&self, path: &str) -> Option<Value> {
        value_by_path(self.reference, path)
    }

    fn inheritances(&self, path: &str) -> Option<Array> {
        match self.value(&format!("{path}.{OPERATOR}")) {
            Some(Value::Array(inheritances)) => Some(inheritances),
            _ => None,
        }
    }

    fn resolve(
        &mut self,
        configuration: &Array,
        path_stack: &mut Vec<String>,
        set_path_to_check: bool,
    ) -> Result<Array> {
        let mut result = configuration.clone();
        for (key, value) in configuration.iter() {
            path_stack.push(key_string(key));
            let path = path_stack.join(".");
            self.check_cycles(&path, &path)?;
            if set_path_to_check {
                self.path_to_check.clone_from(&path);
            }
            if let Value::Array(value) = value {
                let mut value = value.clone();
                if isset(&value, OPERATOR).is_some() {
                    if let Some(inheritances) = self.inheritances(&path) {
                        let inherited = self.resolve_inheritances(&inheritances)?;
                        value = array_replace_recursive(&inherited, &value);
                    }
                    value.remove(&OPERATOR.into());
                }
                let value = self.resolve(&value, path_stack, true)?;
                result.insert(key.clone(), value);
            }
            path_stack.pop();
        }
        Ok(result)
    }

    /// The original never ends when a part inherits what contains it.
    fn resolve_inheritances(&mut self, inheritances: &Array) -> Result<Array> {
        if self.depth == MAXIMUM_DEPTH {
            return Err(Error::unsupported(format!(
                "__inheritances of \"{}\" that contain themselves",
                self.path_to_check
            )));
        }
        self.depth += 1;
        let configurations = self.merge_inheritances(inheritances);
        self.depth -= 1;
        configurations
    }

    fn merge_inheritances(&mut self, inheritances: &Array) -> Result<Array> {
        let mut configurations = Array::new();
        for path in ksort(inheritances).values() {
            let path = inheritance_path(path)?;
            self.check_cycles(&path, &path)?;
            let inherited = self.value(&path);
            let only_inherits = match &inherited {
                Some(Value::Array(array)) if array.len() == 1 => isset(array, OPERATOR).cloned(),
                _ => None,
            };
            let inherited = if let Some(inheritances) = only_inherits {
                if self.path_to_check == path {
                    return Err(cycle(1474900796, format!("{path} has cycle inheritances")));
                }
                match inheritances {
                    Value::Array(inheritances) => {
                        Some(self.resolve_inheritances(&inheritances)?.into())
                    }
                    _ => return Err(Error::unsupported("__inheritances that are no list")),
                }
            } else {
                let mut stack: Vec<String> = crate::array::path_segments(&path)
                    .iter()
                    .map(|segment| String::from_utf8_lossy(segment).into_owned())
                    .collect();
                let key = Key::from(stack.pop().unwrap_or_default());
                let mut wrapped = Array::new();
                wrapped.insert(key.clone(), inherited.unwrap_or(Value::Null));
                self.resolve(&wrapped, &mut stack, false)?
                    .get(&key)
                    .cloned()
            };
            configurations = match inherited {
                Some(Value::Array(inherited)) => {
                    array_replace_recursive(&configurations, &inherited)
                }
                None | Some(Value::Null) => {
                    return Err(cycle(
                        1489260796,
                        format!("{path} does not exist within the configuration"),
                    ));
                }
                Some(value) => {
                    return Err(Error::new(
                        typo3_php::Error::TYPE_ERROR,
                        0,
                        format!(
                            "array_replace_recursive(): Argument #2 must be of type array, {} given",
                            type_name(&value)
                        ),
                    ));
                }
            };
        }
        Ok(configurations)
    }

    /// `throwExceptionIfCycleInheritances()`.
    fn check_cycles(&mut self, path: &str, path_to_check: &str) -> Result<()> {
        if !has_operator(&self.value(path)) {
            return Ok(());
        }
        let Some(inheritances) = self.inheritances(path) else {
            return Ok(());
        };
        let has_cycle = |code| cycle(code, format!("{path_to_check} has cycle inheritances"));
        for inherited in inheritances.values() {
            let inherited = inheritance_path(inherited)?;
            if has_operator(&self.value(&inherited)) {
                for nested in self.inheritances(&inherited).unwrap_or_default().values() {
                    if path_to_check.starts_with(&inheritance_path(nested)?) {
                        return Err(has_cycle(1474900797));
                    }
                }
            }
            let checked = self.stack.entry(path_to_check.to_owned()).or_default();
            if checked.contains(&inherited) {
                return Err(has_cycle(1474900799));
            }
            checked.push(inherited.clone());
            self.check_cycles(&inherited, path_to_check)?;
        }
        self.stack.remove(path_to_check);
        Ok(())
    }
}

/// `removeInheritanceOperatorRecursive()`.
fn remove_operator(array: &Array) -> Array {
    let entries = array.iter().filter(|(key, _)| **key != OPERATOR.into());
    let entries = entries.map(|(key, value)| {
        let value = match value {
            Value::Array(nested) => remove_operator(nested).into(),
            value => value.clone(),
        };
        (key.clone(), value)
    });
    entries.collect()
}

#[cfg(test)]
mod tests {
    use serde_json::{Value as Json, json};
    use typo3_fluid_typo3::php::json_to_value;

    use super::*;

    /// A value as `OracleValues::dump()` writes it.
    fn value(json: &Json) -> Value {
        let Some(entries) = json.get("array").and_then(Json::as_array) else {
            return json_to_value(json);
        };
        let entries = entries.iter().map(|entry| {
            let key = match &entry[0] {
                Json::Number(key) => Key::Int(key.as_i64().unwrap()),
                key => Key::from(key.as_str().unwrap()),
            };
            (key, value(&entry[1]))
        });
        Value::Array(entries.collect())
    }

    fn array(json: &Json) -> Array {
        match value(json) {
            Value::Array(array) => array,
            _ => panic!("no array: {json}"),
        }
    }

    #[test]
    fn inherits_like_the_original() {
        let fixture = include_str!("../tests/fixtures/foundation.json");
        let fixture: Json = serde_json::from_str(fixture).unwrap();
        let cases = fixture["inheritances"].as_object().unwrap();
        for (name, case) in cases {
            let actual = match resolve(&array(&case["configuration"])) {
                Ok(resolved) => format!("{resolved:?}"),
                Err(Error::Exception(e)) => json!([e.class, e.code, e.message]).to_string(),
                Err(error) => panic!("{name}: {error}"),
            };
            let expected = match case.get("exception") {
                Some(exception) => exception.to_string(),
                None => format!("{:?}", array(&case["result"])),
            };
            assert_eq!(actual, expected, "{name}");
        }
    }

    #[test]
    fn a_part_that_inherits_its_parent_is_an_error() {
        let configuration = array(&json!({"array": [["a", {"array": [["b", {"array": [
            ["__inheritances", {"array": [[0, "a"]]}],
        ]}]]}]]}));
        let error = resolve(&configuration).unwrap_err();
        assert!(matches!(error, Error::Unsupported(_)), "{error}");
    }
}
