//! `Mvc\View\JsonView`.

use typo3_fluid_typo3::date::PhpDateTime;
use typo3_php::format::{JSON_UNESCAPED_UNICODE, json_encode};
use typo3_php::{Array, Key, Value};

use crate::configuration::{array_at, text};
use crate::domain_object::DomainObject;
use crate::persistence::ObjectStorage;
use crate::reflection::ObjectAccess;
use crate::{Error, Extbase, Result};

/// Renders assigned variables as JSON.
pub struct JsonView {
    variables: Array,
    /// The names of the variables to render, by default "value".
    pub variables_to_render: Vec<String>,
    /// Which properties of the variables to render: `_only`, `_exclude`, `_descend`,
    /// `_descendAll`, `_recursive`, `_exposeObjectIdentifier`, `_exposeClassName`.
    pub configuration: Array,
}

impl Default for JsonView {
    fn default() -> Self {
        Self {
            variables: Array::new(),
            variables_to_render: vec!["value".into()],
            configuration: Array::new(),
        }
    }
}

/// Whether a list of the configuration has a name; `None` if there is no such list.
fn listed(configuration: &Array, list: &str, name: &Key) -> Option<bool> {
    match configuration.get(&list.into()) {
        Some(Value::Array(names)) => Some(names.values().any(|n| match (n, name) {
            (Value::String(n), Key::String(name)) => **n == **name,
            (Value::Int(n), Key::Int(name)) => n == name,
            _ => false,
        })),
        _ => None,
    }
}

fn is_skipped(configuration: &Array, name: &Key) -> bool {
    listed(configuration, "_only", name) == Some(false)
        || listed(configuration, "_exclude", name) == Some(true)
}

fn array_of(configuration: &Array, key: &Key) -> Array {
    match configuration.get(key) {
        Some(Value::Array(array)) => array.clone(),
        _ => Array::new(),
    }
}

impl JsonView {
    pub fn assign(&mut self, name: &str, value: Value) {
        self.variables.insert(name, value);
    }

    /// `render()`.
    pub fn render(&self, extbase: &Extbase) -> Result<Vec<u8>> {
        let variable = |name: &String| {
            let value = self.variables.get(&name.as_str().into());
            value.cloned().unwrap_or(Value::Null)
        };
        let transformed = match self.variables_to_render.as_slice() {
            [name] => {
                let configuration = array_of(&self.configuration, &name.as_str().into());
                self.transform(&variable(name), &configuration, Some(name), extbase)?
            }
            names => {
                let values: Array = names
                    .iter()
                    .map(|name| (name.as_str(), variable(name)))
                    .collect();
                self.transform(&values.into(), &self.configuration, None, extbase)?
            }
        };
        json_encode(&transformed, JSON_UNESCAPED_UNICODE).ok_or_else(|| {
            Error::new(
                typo3_php::Error::TYPE_ERROR,
                0,
                "TYPO3\\CMS\\Extbase\\Mvc\\View\\JsonView::render(): Return value must be of type string, false returned",
            )
        })
    }

    /// `transformValue()`; `current` is the variable the value belongs to, `None` for the array
    /// of all variables.
    fn transform(
        &self,
        value: &Value,
        configuration: &Array,
        current: Option<&str>,
        extbase: &Extbase,
    ) -> Result<Value> {
        let entries: Vec<(Key, Value)> = match value {
            Value::Array(array) => array.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
            Value::Object(object) => {
                if let Some(storage) = ObjectStorage::from_value(value) {
                    let objects = storage.to_vec()?.into_iter().enumerate();
                    objects.map(|(k, v)| (Key::Int(k as i64), v)).collect()
                } else if object.is_array_access() {
                    let entries = object.iterate().unwrap_or_default().into_iter();
                    entries
                        .map(|(key, value)| match key {
                            Value::Int(key) => (Key::Int(key), value),
                            key => (Key::from(text(Some(&key))), value),
                        })
                        .collect()
                } else {
                    return self.transform_object(value, configuration, current, extbase);
                }
            }
            scalar => return Ok(scalar.clone()),
        };
        let descend_all = match configuration.get(&"_descendAll".into()) {
            Some(Value::Array(all)) => Some(all),
            _ => None,
        };
        let mut result = Array::new();
        for (key, element) in entries {
            let name = text(Some(&key.to_value()));
            let current = Some(current.unwrap_or(&name));
            let element = match descend_all {
                Some(all) => self.transform(&element, all, current, extbase)?,
                None if is_skipped(configuration, &key) => continue,
                None => {
                    let nested = array_of(configuration, &key);
                    self.transform(&element, &nested, current, extbase)?
                }
            };
            result.insert(key, element);
        }
        Ok(result.into())
    }

    /// `transformObject()`.
    fn transform_object(
        &self,
        object: &Value,
        configuration: &Array,
        current: Option<&str>,
        extbase: &Extbase,
    ) -> Result<Value> {
        let Value::Object(php_object) = object else {
            return Err(Error::unsupported("JSON of no object"));
        };
        if php_object.instance_of("DateTimeInterface") {
            let date = php_object
                .as_any()
                .and_then(|o| o.downcast_ref::<PhpDateTime>());
            let date = date.ok_or_else(|| Error::unsupported("JSON of a foreign date object"))?;
            return Ok(date.get().format(b"Y-m-d\\TH:i:sP").into());
        }
        let mut result = Array::new();
        for (name, value) in ObjectAccess::get_gettable_properties(object)?.iter() {
            if is_skipped(configuration, name) {
                continue;
            }
            let descend = array_at(configuration, &["_descend"]);
            if !matches!(value, Value::Array(_) | Value::Object(_)) {
                result.insert(name.clone(), value.clone());
            } else if descend.contains_key(name) {
                let nested = array_of(&descend, name);
                result.insert(
                    name.clone(),
                    self.transform(value, &nested, current, extbase)?,
                );
            } else if listed(configuration, "_recursive", name) == Some(true) {
                let nested = array_of(&self.configuration, &current.unwrap_or_default().into());
                result.insert(
                    name.clone(),
                    self.transform(value, &nested, current, extbase)?,
                );
            }
        }
        let option = |name: &str| configuration.get(&name.into());
        if matches!(option("_exposeObjectIdentifier"), Some(Value::Bool(true))) {
            let key = text(option("_exposedObjectIdentifierKey"));
            let key = if key.is_empty() { "__identity" } else { &key };
            let domain_object = DomainObject::from_value(object)
                .ok_or_else(|| Error::unsupported("the identifier of a foreign object"))?;
            let identifier = extbase
                .persistence_manager()
                .get_identifier_by_object(&domain_object)?;
            result.insert(key, identifier);
        }
        let class = php_object.class_name();
        match option("_exposeClassName") {
            Some(Value::Int(1)) => result.insert("__class", class),
            Some(Value::Int(2)) => {
                result.insert("__class", class.rsplit('\\').next().unwrap_or_default());
            }
            _ => {}
        }
        Ok(result.into())
    }
}
