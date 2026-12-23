//! `AbstractDomainObject` and the models derived from it.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use indexmap::IndexMap;
use typo3_php::{Array, Object, Value, Warnings, compare};

use super::string;
use crate::persistence::{LazyLoadingProxy, ObjectStorage, date_of};
use crate::reflection::{ClassSchema, Visibility};
use crate::{Error, Extbase, Result};

const CONTROLLER_INTERFACE: &str = "TYPO3\\CMS\\Extbase\\Mvc\\Controller\\ControllerInterface";

/// An object of a declared model class.
///
/// `read()`, `write()` and `call()` are what the methods of the class do with `$this`; the other
/// methods are those of `AbstractDomainObject`, named without the leading underscore and `get`.
/// Templates and other PHP values see it through [`Object`], with the visibility PHP enforces.
pub struct DomainObject {
    this: Weak<DomainObject>,
    extbase: Weak<Extbase>,
    schema: Rc<ClassSchema>,
    /// By property slot, `None` while uninitialized.
    values: RefCell<Vec<Option<Value>>>,
    clean: RefCell<IndexMap<String, Value>>,
    clone: Cell<bool>,
}

impl DomainObject {
    pub(crate) fn instantiate(schema: Rc<ClassSchema>, extbase: Weak<Extbase>) -> Result<Rc<Self>> {
        if schema.is_a(CONTROLLER_INTERFACE) {
            return Err(Error::unsupported(format!(
                "objects of the class {}",
                schema.class_name()
            )));
        }
        let values = schema.slots().map(|(_, p)| p.initial_value()).collect();
        Ok(Rc::new_cyclic(|this| Self {
            this: this.clone(),
            extbase,
            schema,
            values: RefCell::new(values),
            clean: RefCell::new(IndexMap::new()),
            clone: Cell::new(false),
        }))
    }

    /// The domain object a value holds.
    pub fn from_value(value: &Value) -> Option<Rc<Self>> {
        match value {
            Value::Object(object) => object.as_any()?.downcast_ref::<Self>()?.this.upgrade(),
            _ => None,
        }
    }

    pub fn to_value(&self) -> Value {
        Value::Object(self.rc())
    }

    fn rc(&self) -> Rc<Self> {
        self.this
            .upgrade()
            .expect("a domain object lives in the Rc it is created in")
    }

    pub fn schema(&self) -> &Rc<ClassSchema> {
        &self.schema
    }

    /// The container of the request, for methods that need services.
    pub fn extbase(&self) -> Result<Rc<Extbase>> {
        self.extbase
            .upgrade()
            .ok_or_else(|| Error::unsupported("domain objects that outlive their request"))
    }

    // $this->property and $this->method()

    /// `$this->name`; uninitialized properties throw an `Error`.
    pub fn read(&self, name: &str) -> Result<Value> {
        let (slot, property) = self.slot(name)?;
        self.values.borrow()[slot]
            .clone()
            .ok_or_else(|| property.uninitialized())
    }

    /// `$this->name = $value`; a value of the wrong type throws a `TypeError`.
    pub fn write(&self, name: &str, value: impl Into<Value>) -> Result<()> {
        let (slot, property) = self.slot(name)?;
        let value = property.assign(value.into())?;
        // The old value is dropped after the borrow ends.
        let _old = self.values.borrow_mut()[slot].replace(value);
        Ok(())
    }

    fn slot(&self, name: &str) -> Result<(usize, &crate::reflection::Property)> {
        self.schema.slot(name).ok_or_else(|| {
            Error::unsupported(format!(
                "the undeclared property {}::${name}",
                self.schema.class_name()
            ))
        })
    }

    /// `$this->name(...$arguments)`, whatever the visibility.
    pub fn call(&self, name: &str, arguments: Vec<Value>) -> Result<Value> {
        self.schema
            .callable(name)
            .ok_or_else(|| undefined_method(self.schema.class_name(), name))?
            .invoke(self, arguments)
    }

    // AbstractDomainObject

    fn int(&self, name: &str) -> Option<i64> {
        match self.get_property(name) {
            Value::Int(value) => Some(value),
            _ => None,
        }
    }

    /// `getUid()`.
    pub fn uid(&self) -> Option<i64> {
        self.int("uid")
    }

    /// `getPid()`.
    pub fn pid(&self) -> Option<i64> {
        self.int("pid")
    }

    /// `setPid()`.
    pub fn set_pid(&self, pid: i64) -> Result<()> {
        self.write("pid", pid)
    }

    /// `_setProperty()`: whether the class has the property. Private properties are out of reach
    /// for `AbstractDomainObject` and throw an `Error`.
    pub fn set_property(&self, name: &str, value: impl Into<Value>) -> Result<bool> {
        if !self.schema.has_property(name) {
            return Ok(false);
        }
        if self.is_private(name) {
            return Err(self.inaccessible(name, Visibility::Private));
        }
        self.write(name, value)?;
        Ok(true)
    }

    /// `_getProperty()`: null for unknown, private and uninitialized properties.
    pub fn get_property(&self, name: &str) -> Value {
        match self.schema.slot(name) {
            Some((slot, _)) if !self.is_private(name) => {
                self.values.borrow()[slot].clone().unwrap_or(Value::Null)
            }
            _ => Value::Null,
        }
    }

    /// `_getProperties()`: the initialized properties not starting with an underscore.
    pub fn get_properties(&self) -> Array {
        let values = self.values.borrow();
        self.schema
            .slots()
            .zip(values.iter())
            .filter(|((name, property), _)| {
                !name.starts_with('_') && property.visibility() != Visibility::Private
            })
            .filter_map(|((name, _), value)| Some((name, value.clone()?)))
            .collect()
    }

    fn is_private(&self, name: &str) -> bool {
        self.schema
            .slot(name)
            .is_none_or(|(_, property)| property.visibility() == Visibility::Private)
    }

    /// `_isNew()`.
    pub fn is_new(&self) -> bool {
        self.uid().is_none()
    }

    /// `_memorizeCleanState()`: of one or of all properties.
    pub fn memorize_clean_state(&self, name: Option<&str>) {
        if let Some(name) = name {
            let clean = clean_value(self.get_property(name));
            self.clean.borrow_mut().insert(name.to_owned(), clean);
            return;
        }
        let clean = self
            .get_properties()
            .iter()
            .map(|(key, value)| {
                let name = string(&key.to_value()).unwrap_or_default();
                (
                    String::from_utf8_lossy(&name).into_owned(),
                    clean_value(value.clone()),
                )
            })
            .collect();
        *self.clean.borrow_mut() = clean;
    }

    /// What `unserialize()` finds for `$_cleanProperties`.
    pub(super) fn set_clean_properties(&self, properties: &Value) {
        let Value::Array(properties) = properties else {
            return;
        };
        let text = |name: &typo3_php::Key| match name {
            typo3_php::Key::Int(number) => number.to_string(),
            typo3_php::Key::String(name) => String::from_utf8_lossy(name).into_owned(),
        };
        *self.clean.borrow_mut() = properties
            .iter()
            .map(|(name, value)| (text(name), value.clone()))
            .collect();
    }

    /// `_getCleanProperties()`.
    pub fn clean_properties(&self) -> Array {
        self.clean
            .borrow()
            .iter()
            .map(|(name, value)| (name.as_str(), value.clone()))
            .collect()
    }

    /// `_getCleanProperty()`.
    pub fn clean_property(&self, name: &str) -> Value {
        self.clean
            .borrow()
            .get(name)
            .cloned()
            .unwrap_or(Value::Null)
    }

    /// `_isDirty()` of one property or any memorized one.
    pub fn is_dirty(&self, name: Option<&str>) -> Result<bool> {
        if let (Some(uid), Value::Int(clean)) = (self.uid(), self.clean_property("uid"))
            && uid != clean
        {
            return Err(Error::new(
                "TYPO3\\CMS\\Extbase\\Persistence\\Generic\\Exception\\TooDirtyException",
                1222871239,
                format!("The uid \"{uid}\" has been modified, that is simply too much."),
            ));
        }
        let names: Vec<String> = match name {
            Some(name) => vec![name.to_owned()],
            None => self.clean.borrow().keys().cloned().collect(),
        };
        for name in names {
            if is_property_dirty(&self.clean_property(&name), &self.get_property(&name))? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// `_isClone()`.
    pub fn is_clone(&self) -> bool {
        self.clone.get()
    }

    /// `_setClone()`.
    pub fn set_clone(&self, clone: bool) {
        self.clone.set(clone);
    }

    /// `clone $object`.
    pub fn duplicate(&self) -> Rc<Self> {
        Rc::new_cyclic(|this| Self {
            this: this.clone(),
            extbase: self.extbase.clone(),
            schema: self.schema.clone(),
            values: self.values.clone(),
            clean: self.clean.clone(),
            clone: Cell::new(true),
        })
    }

    /// Drops the values and the clean state. Models that refer to each other form cycles PHP's
    /// garbage collector would find; whoever ends the persistence session has to call this for
    /// its objects.
    pub fn release(&self) {
        let values = std::mem::take(&mut *self.values.borrow_mut());
        *self.values.borrow_mut() = vec![None; values.len()];
        let clean = std::mem::take(&mut *self.clean.borrow_mut());
        drop((values, clean));
    }

    fn inaccessible(&self, name: &str, visibility: Visibility) -> Error {
        Error::new(
            typo3_php::Error::ERROR,
            0,
            format!(
                "Cannot access {} property {}::${name}",
                visibility.as_str(),
                self.schema.class_name()
            ),
        )
    }
}

fn undefined_method(class: &str, name: &str) -> Error {
    Error::new(
        typo3_php::Error::ERROR,
        0,
        format!("Call to undefined method {class}::{name}()"),
    )
}

/// The value `_memorizePropertyCleanState()` keeps: a clone of objects that can change.
fn clean_value(value: Value) -> Value {
    let Value::Object(object) = &value else {
        return value;
    };
    let Some(clone) = object.php_clone() else {
        return value;
    };
    if let Some(clone) = DomainObject::from_value(&clone) {
        clone.set_clone(false);
    }
    clone
}

/// What `isPropertyDirty()` compares of relations to one object.
fn type_and_uid(value: &Value) -> Result<Option<String>> {
    if let Some(proxy) = LazyLoadingProxy::from_value(value) {
        return proxy.type_and_uid_string().map(Some);
    }
    Ok(DomainObject::from_value(value).map(|object| {
        let uid = object.uid().map(|uid| uid.to_string()).unwrap_or_default();
        format!("{}:{uid}", object.schema.class_name())
    }))
}

/// `isPropertyDirty()`.
fn is_property_dirty(previous: &Value, current: &Value) -> Result<bool> {
    let Value::Object(object) = current else {
        return Ok(!compare::identical(previous, current));
    };
    if let Some(current) = type_and_uid(current)? {
        return Ok(Some(current) != type_and_uid(previous)?);
    }
    if let Some(storage) = ObjectStorage::from_value(current) {
        let same_class =
            matches!(previous, Value::Object(p) if p.class_name() == object.class_name());
        return Ok(!same_class || storage.is_dirty());
    }
    if let (Some(previous), Some(current)) = (date_of(previous), date_of(current)) {
        return Ok(previous.timestamp != current.timestamp);
    }
    Ok(!compare::equals(
        previous,
        current,
        &mut Warnings(&mut Vec::new()),
    ))
}

impl Object for DomainObject {
    fn class_name(&self) -> &str {
        self.schema.class_name()
    }

    fn property(&self, name: &str) -> Option<Value> {
        self.read_property(name).ok().flatten()
    }

    fn read_property(&self, name: &str) -> Result<Option<Value>, typo3_php::Error> {
        let Ok(property) = self.schema.get_property(name) else {
            return Ok(None);
        };
        match property.visibility() {
            Visibility::Public => Ok(Some(self.read(name)?)),
            visibility => Err(self.inaccessible(name, visibility).into()),
        }
    }

    /// All slots; the private properties of `AbstractDomainObject` follow its other ones.
    fn properties(&self) -> Array {
        let values = self.values.borrow();
        let mut properties = Array::new();
        for ((name, _), value) in self.schema.slots().zip(values.iter()) {
            if let Some(value) = value {
                properties.insert(name, value.clone());
            }
            if name == "pid" {
                properties.insert("_isClone", self.clone.get());
                properties.insert("_cleanProperties", self.clean_properties());
            }
        }
        properties
    }

    fn public_properties(&self) -> Array {
        let values = self.values.borrow();
        self.schema
            .slots()
            .zip(values.iter())
            .filter(|((_, property), _)| property.visibility() == Visibility::Public)
            .filter_map(|((name, _), value)| Some((name, value.clone()?)))
            .collect()
    }

    /// `method_exists()`: also protected and private methods, calling them fails.
    fn has_method(&self, name: &str) -> bool {
        self.schema.callable(name).is_some()
    }

    fn call_method(&self, name: &str, arguments: Vec<Value>) -> Result<Value, typo3_php::Error> {
        let method = self
            .schema
            .callable(name)
            .ok_or_else(|| undefined_method(self.schema.class_name(), name))?;
        if method.visibility() != Visibility::Public {
            return Err(typo3_php::Error::new(
                typo3_php::Error::ERROR,
                format!(
                    "Call to {} method {}::{}() from global scope",
                    method.visibility().as_str(),
                    method.declaring_class(),
                    method.name()
                ),
            ));
        }
        Ok(method.invoke(self, arguments)?)
    }

    fn to_php_string(&self) -> Option<Vec<u8>> {
        let result = self
            .call("__toString", Vec::new())
            .and_then(|value| string(&value));
        result
            .map_err(|error| {
                if let Some(extbase) = self.extbase.upgrade() {
                    extbase.report_error(error);
                }
            })
            .ok()
    }

    fn instance_of(&self, class: &str) -> bool {
        self.schema.is_a(class)
    }

    fn php_clone(&self) -> Option<Value> {
        Some(self.duplicate().to_value())
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }
}
