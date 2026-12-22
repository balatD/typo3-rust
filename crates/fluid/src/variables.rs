//! Template variables: `StandardVariableProvider` with Fluid's accessor rules and the
//! `ScopedVariableProvider` that loops and aliases put on top of it.

use std::any::Any;
use std::cell::RefCell;
use std::rc::Rc;

use typo3_php::{Array, Key, Value, pcre, string};

use crate::error::{Exception, INVALID_VARIABLE_IDENTIFIER_EXCEPTION, Result};
use crate::php;

/// `VariableProviderInterface`. Providers are shared handles with interior mutability, like
/// the PHP objects they port.
pub trait VariableProvider {
    /// `getScopeCopy()`: a new provider of the same kind with these variables (and `settings`).
    fn get_scope_copy(&self, variables: Value) -> Rc<dyn VariableProvider>;
    fn set_source(&self, source: Value);
    fn get_source(&self) -> Value;
    /// All variables, normally an array.
    fn get_all(&self) -> Value;
    fn add(&self, identifier: &[u8], value: Value) -> Result<()>;
    fn get(&self, identifier: &[u8]) -> Result<Value>;
    /// Resolves a dotted path such as `user.address.city`, `{sub}` references included.
    fn get_by_path(&self, path: &[u8]) -> Result<Value>;
    fn remove(&self, identifier: &[u8]);
    fn get_all_identifiers(&self) -> Vec<Value>;
    fn exists(&self, identifier: &[u8]) -> bool;
    fn as_any(&self) -> &dyn Any;
}

/// `StandardVariableProvider`.
pub struct StandardVariableProvider {
    variables: RefCell<Value>,
}

impl Default for StandardVariableProvider {
    fn default() -> Self {
        Self::new(Value::Array(Array::new()))
    }
}

const DISALLOWED: [&[u8]; 4] = [b"null", b"true", b"false", b"_all"];

impl StandardVariableProvider {
    pub fn new(variables: Value) -> Self {
        Self {
            variables: RefCell::new(variables),
        }
    }

    pub fn from_array(variables: Array) -> Rc<dyn VariableProvider> {
        Rc::new(Self::new(Value::Array(variables)))
    }
}

/// `array_key_exists($key, $array)` with PHP's key normalization.
pub(crate) fn key_exists(array: &Array, key: &[u8]) -> bool {
    array.get(&Key::from_bytes(key)).is_some()
}

/// The accessor loop of `StandardVariableProvider::getByPath()` from a starting subject.
pub fn get_by_path_from(subject: Value, path: &[u8]) -> Result<Value> {
    let mut subject = subject;
    for segment in path.split(|&c| c == b'.') {
        if let Value::Array(array) = &subject
            && let Some(value) = array.get(&Key::from_bytes(segment))
        {
            subject = value.clone();
            continue;
        }
        if let Value::Object(object) = &subject {
            let offset = Value::String(segment.to_vec());
            if object.is_array_access() && object.offset_exists(&offset) {
                subject = object.offset_get(&offset)?;
                continue;
            }
            if object.instance_of("Psr\\Container\\ContainerInterface")
                && object.call_method("has", vec![offset.clone()])?.to_bool()
            {
                subject = object.call_method("get", vec![offset])?;
                continue;
            }
            let name = String::from_utf8_lossy(segment);
            let upper = String::from_utf8_lossy(&string::ucfirst(segment)).into_owned();
            let mut resolved = None;
            for prefix in ["get", "is", "has"] {
                let method = format!("{prefix}{upper}");
                if object.has_method(&method) {
                    resolved = Some(object.call_method(&method, Vec::new())?);
                    break;
                }
            }
            if let Some(value) = resolved {
                subject = value;
                continue;
            }
            if let Some(value) = object.read_property(&name)? {
                subject = value;
                continue;
            }
        }
        return Ok(Value::Null);
    }
    Ok(subject)
}

/// `resolveSubVariableReferences()`: replaces `{path}` parts by their (string) values.
pub(crate) fn resolve_sub_variable_references(
    provider: &dyn VariableProvider,
    path: &[u8],
) -> Result<Vec<u8>> {
    let mut path = path.to_vec();
    if !path.contains(&b'{') {
        return Ok(path);
    }
    let matches = pcre::preg_match_all(br"/{[^}{]*+(?:(?R)[^}{]*)*+}/", &path).unwrap_or_default();
    for found in matches {
        let whole = found.get(0).unwrap_or_default().to_vec();
        let sub = &whole[1..whole.len() - 1];
        let value = provider.get_by_path(sub)?;
        if !value.is_null() {
            let replacement = php::to_string(&value)?;
            path = string::replace_all(&path, &whole, &replacement);
        }
    }
    Ok(path)
}

impl VariableProvider for StandardVariableProvider {
    fn get_scope_copy(&self, variables: Value) -> Rc<dyn VariableProvider> {
        let mut variables = variables;
        if let Value::Array(array) = &mut variables
            && !key_exists(array, b"settings")
            && let Value::Array(own) = &*self.variables.borrow()
            && let Some(settings) = own.get(&Key::from("settings"))
        {
            array.insert("settings", settings.clone());
        }
        Rc::new(StandardVariableProvider::new(variables))
    }

    fn set_source(&self, source: Value) {
        *self.variables.borrow_mut() = source;
    }

    fn get_source(&self) -> Value {
        self.variables.borrow().clone()
    }

    fn get_all(&self) -> Value {
        self.variables.borrow().clone()
    }

    fn add(&self, identifier: &[u8], value: Value) -> Result<()> {
        if DISALLOWED.contains(&identifier.to_ascii_lowercase().as_slice()) {
            return Err(Exception::new(
                INVALID_VARIABLE_IDENTIFIER_EXCEPTION,
                format!(
                    "Invalid variable identifier: {}",
                    String::from_utf8_lossy(identifier)
                ),
                1723131119,
            ));
        }
        if identifier.starts_with(b"_") {
            return Err(Exception::new(
                INVALID_VARIABLE_IDENTIFIER_EXCEPTION,
                format!(
                    "Variable identifiers cannot start with a \"_\": {}",
                    String::from_utf8_lossy(identifier)
                ),
                1756622558,
            ));
        }
        let mut variables = self.variables.borrow_mut();
        if !matches!(&*variables, Value::Array(_)) {
            *variables = Value::Array(Array::new());
        }
        if let Value::Array(array) = &mut *variables {
            array.insert(Key::from_bytes(identifier), value);
        }
        Ok(())
    }

    fn get(&self, identifier: &[u8]) -> Result<Value> {
        self.get_by_path(identifier)
    }

    fn get_by_path(&self, path: &[u8]) -> Result<Value> {
        let path = resolve_sub_variable_references(self, path)?;
        let subject = self.variables.borrow().clone();
        get_by_path_from(subject, &path)
    }

    fn remove(&self, identifier: &[u8]) {
        if let Value::Array(array) = &mut *self.variables.borrow_mut() {
            array.remove(&Key::from_bytes(identifier));
        }
    }

    fn get_all_identifiers(&self) -> Vec<Value> {
        match &*self.variables.borrow() {
            Value::Array(array) => array.iter().map(|(k, _)| k.to_value()).collect(),
            _ => Vec::new(),
        }
    }

    fn exists(&self, identifier: &[u8]) -> bool {
        match &*self.variables.borrow() {
            Value::Array(array) => key_exists(array, identifier),
            _ => false,
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// `array_merge()` of two arrays: integer keys are renumbered, string keys overwrite.
pub(crate) fn array_merge(a: &Array, b: &Array) -> Array {
    let mut merged = Array::new();
    for source in [a, b] {
        for (key, value) in source.iter() {
            match key {
                Key::Int(_) => merged.push(value.clone()),
                Key::String(_) => merged.insert(key.clone(), value.clone()),
            }
        }
    }
    merged
}

fn as_array(value: Value) -> Array {
    match value {
        Value::Array(array) => array,
        _ => Array::new(),
    }
}

/// `ScopedVariableProvider`: local variables shadow global ones, writes go to both.
pub struct ScopedVariableProvider {
    global: Rc<dyn VariableProvider>,
    local: Rc<dyn VariableProvider>,
}

impl ScopedVariableProvider {
    pub fn new(global: Rc<dyn VariableProvider>, local: Rc<dyn VariableProvider>) -> Self {
        Self { global, local }
    }

    pub fn global_variable_provider(&self) -> Rc<dyn VariableProvider> {
        self.global.clone()
    }

    pub fn local_variable_provider(&self) -> Rc<dyn VariableProvider> {
        self.local.clone()
    }
}

impl VariableProvider for ScopedVariableProvider {
    fn get_scope_copy(&self, variables: Value) -> Rc<dyn VariableProvider> {
        self.global.get_scope_copy(variables)
    }

    fn set_source(&self, source: Value) {
        self.global.set_source(source);
    }

    fn get_source(&self) -> Value {
        self.get_all()
    }

    fn get_all(&self) -> Value {
        Value::Array(array_merge(
            &as_array(self.global.get_all()),
            &as_array(self.local.get_all()),
        ))
    }

    fn add(&self, identifier: &[u8], value: Value) -> Result<()> {
        self.global.add(identifier, value.clone())?;
        self.local.add(identifier, value)
    }

    fn get(&self, identifier: &[u8]) -> Result<Value> {
        let local = self.local.get(identifier)?;
        if !local.is_null() {
            return Ok(local);
        }
        self.global.get(identifier)
    }

    fn get_by_path(&self, path: &[u8]) -> Result<Value> {
        let path = resolve_sub_variable_references(self, path)?;
        let identifier = path.split(|&c| c == b'.').next().unwrap_or_default();
        if self.local.exists(identifier) {
            self.local.get_by_path(&path)
        } else {
            self.global.get_by_path(&path)
        }
    }

    fn remove(&self, identifier: &[u8]) {
        self.global.remove(identifier);
        self.local.remove(identifier);
    }

    fn get_all_identifiers(&self) -> Vec<Value> {
        let mut identifiers = self.global.get_all_identifiers();
        for identifier in self.local.get_all_identifiers() {
            if !identifiers
                .iter()
                .any(|existing| php::loose_equals(existing, &identifier))
            {
                identifiers.push(identifier);
            }
        }
        identifiers
    }

    fn exists(&self, identifier: &[u8]) -> bool {
        self.local.exists(identifier) || self.global.exists(identifier)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
