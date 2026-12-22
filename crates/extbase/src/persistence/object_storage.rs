//! `ObjectStorage` and `Generic\LazyObjectStorage`.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use indexmap::IndexMap;
use typo3_php::{Array, Object, Value};

use super::lazy::{LAZY_OBJECT_STORAGE, Relation, RelationLoader};
use crate::domain_object::DomainObject;
use crate::reflection::value_name;
use crate::{Error, Result};

pub const OBJECT_STORAGE: &str = "TYPO3\\CMS\\Extbase\\Persistence\\ObjectStorage";

#[derive(Clone, Default)]
struct State {
    /// `spl_object_id()` to the object and its information.
    storage: IndexMap<usize, (Rc<dyn Object>, Value)>,
    added_positions: HashMap<usize, i64>,
    removed_positions: HashMap<usize, Option<i64>>,
    position_counter: i64,
}

/// A set of objects, each with optional information. A lazy one loads its objects when they are
/// needed first. The iterator methods with their position (`current()`, `next()`, `getInfo()`)
/// are replaced by [`ObjectStorage::entries`].
pub struct ObjectStorage {
    this: Weak<ObjectStorage>,
    state: RefCell<State>,
    modified: Cell<bool>,
    lazy: Option<Relation>,
    initialized: Cell<bool>,
}

/// `spl_object_id()`: the address, unique while the object lives.
fn object_id(object: &Rc<dyn Object>) -> usize {
    Rc::as_ptr(object).cast::<()>() as usize
}

fn expect_object(value: &Value) -> Result<&Rc<dyn Object>> {
    match value {
        Value::Object(object) => Ok(object),
        _ => Err(Error::new(
            typo3_php::Error::TYPE_ERROR,
            0,
            format!(
                "spl_object_id(): Argument #1 ($object) must be of type object, {} given",
                value_name(value)
            ),
        )),
    }
}

/// The offset if `MathUtility::canBeInterpretedAsInteger()` holds.
fn integer(value: &Value) -> Option<i64> {
    match value {
        Value::Int(int) => Some(*int),
        Value::Bool(true) => Some(1),
        Value::Float(float) if *float == float.trunc() && float.abs() < 1e15 => Some(*float as i64),
        Value::String(_) => {
            let text = value.as_str()?;
            let int: i64 = text.parse().ok()?;
            (int.to_string() == text).then_some(int)
        }
        _ => None,
    }
}

impl ObjectStorage {
    fn create(state: State, modified: bool, lazy: Option<Relation>, initialized: bool) -> Rc<Self> {
        Rc::new_cyclic(|this| Self {
            this: this.clone(),
            state: RefCell::new(state),
            modified: Cell::new(modified),
            lazy,
            initialized: Cell::new(initialized),
        })
    }

    #[allow(clippy::new_ret_no_self)]
    pub fn new() -> Rc<Self> {
        Self::create(State::default(), false, None, true)
    }

    /// `new LazyObjectStorage($parent, $property, $fieldValue)`.
    pub fn lazy(
        parent: Rc<DomainObject>,
        property: &str,
        field_value: Value,
        loader: Rc<dyn RelationLoader>,
    ) -> Rc<Self> {
        let relation = Relation {
            parent,
            property: property.to_owned(),
            field_value,
            loader,
        };
        Self::create(State::default(), false, Some(relation), false)
    }

    pub fn from_value(value: &Value) -> Option<Rc<Self>> {
        match value {
            Value::Object(object) => object.as_any()?.downcast_ref::<Self>()?.this.upgrade(),
            _ => None,
        }
    }

    /// The storage a value has to hold, for the methods of models.
    pub fn expect(value: &Value) -> Result<Rc<Self>> {
        Self::from_value(value).ok_or_else(|| {
            Error::new(
                typo3_php::Error::TYPE_ERROR,
                0,
                format!("{} is no {OBJECT_STORAGE}", value_name(value)),
            )
        })
    }

    pub fn to_value(self: &Rc<Self>) -> Value {
        Value::Object(self.clone())
    }

    /// `LazyObjectStorage::isInitialized()`; other storages always are.
    pub fn is_initialized(&self) -> bool {
        self.initialized.get()
    }

    /// `LazyObjectStorage::initialize()`.
    fn initialize(&self) -> Result<()> {
        let Some(relation) = self.lazy.as_ref().filter(|_| !self.initialized.get()) else {
            return Ok(());
        };
        self.initialized.set(true);
        let objects = relation.loader.fetch_related(
            &relation.parent,
            &relation.property,
            &relation.field_value,
        )?;
        for object in &objects {
            self.attach(object, Value::Null)?;
        }
        self.memorize_clean_state();
        let clean = relation.parent.clean_property(&relation.property);
        let memorized = matches!(&clean, Value::Object(object)
            if std::ptr::addr_eq(Rc::as_ptr(object), std::ptr::from_ref(self)));
        if !memorized {
            relation
                .parent
                .memorize_clean_state(Some(&relation.property));
        }
        Ok(())
    }

    /// `attach()`: adds the object or replaces its information.
    pub fn attach(&self, object: &Value, information: Value) -> Result<()> {
        self.initialize()?;
        let object = expect_object(object)?;
        self.modified.set(true);
        let mut state = self.state.borrow_mut();
        let id = object_id(object);
        state.storage.insert(id, (object.clone(), information));
        state.position_counter += 1;
        let position = state.position_counter;
        state.added_positions.insert(id, position);
        Ok(())
    }

    /// `detach()`.
    pub fn detach(&self, object: &Value) -> Result<()> {
        self.initialize()?;
        self.modified.set(true);
        let id = object_id(expect_object(object)?);
        let mut state = self.state.borrow_mut();
        let _removed = state.storage.shift_remove(&id);
        if state.storage.is_empty() {
            state.position_counter = 0;
        }
        let position = state.added_positions.remove(&id);
        state.removed_positions.insert(id, position);
        Ok(())
    }

    /// `contains()`.
    pub fn contains(&self, object: &Value) -> Result<bool> {
        self.initialize()?;
        let id = object_id(expect_object(object)?);
        Ok(self.state.borrow().storage.contains_key(&id))
    }

    /// `addAll()`: with the information of the objects.
    pub fn add_all(&self, storage: &ObjectStorage) -> Result<()> {
        self.initialize()?;
        for (object, information) in storage.entries()? {
            self.attach(&object, information)?;
        }
        Ok(())
    }

    /// `removeAll()`.
    pub fn remove_all(&self, storage: &ObjectStorage) -> Result<()> {
        self.initialize()?;
        for object in storage.to_vec()? {
            self.detach(&object)?;
        }
        Ok(())
    }

    /// The objects with their information.
    pub fn entries(&self) -> Result<Vec<(Value, Value)>> {
        self.initialize()?;
        Ok(self
            .state
            .borrow()
            .storage
            .values()
            .map(|(object, information)| (Value::Object(object.clone()), information.clone()))
            .collect())
    }

    /// `toArray()`.
    pub fn to_vec(&self) -> Result<Vec<Value>> {
        Ok(self.entries()?.into_iter().map(|(o, _)| o).collect())
    }

    /// `count()`; a lazy storage may count without loading its objects.
    pub fn len(&self) -> Result<usize> {
        if let Some(relation) = self.lazy.as_ref().filter(|_| !self.initialized.get())
            && let Some(count) = relation.loader.count_related(
                &relation.parent,
                &relation.property,
                &relation.field_value,
            )?
        {
            return Ok(count);
        }
        self.initialize()?;
        Ok(self.state.borrow().storage.len())
    }

    pub fn is_empty(&self) -> Result<bool> {
        Ok(self.len()? == 0)
    }

    /// `offsetGet()` of an integer: the object at the index, or null.
    pub fn get(&self, index: usize) -> Result<Value> {
        self.initialize()?;
        let state = self.state.borrow();
        let entry = state.storage.get_index(index);
        Ok(entry.map_or(Value::Null, |(_, (object, _))| {
            Value::Object(object.clone())
        }))
    }

    /// `offsetGet()` of an object: its information, or null.
    pub fn information(&self, object: &Value) -> Result<Value> {
        self.initialize()?;
        let id = object_id(expect_object(object)?);
        let state = self.state.borrow();
        Ok(state
            .storage
            .get(&id)
            .map_or(Value::Null, |(_, information)| information.clone()))
    }

    /// `getPosition()`.
    pub fn position(&self, object: &Value) -> Result<Option<i64>> {
        self.initialize()?;
        let id = object_id(expect_object(object)?);
        Ok(self.state.borrow().added_positions.get(&id).copied())
    }

    /// `isRelationDirty()`: whether the object was removed and added again elsewhere.
    pub fn is_relation_dirty(&self, object: &Value) -> Result<bool> {
        let id = object_id(expect_object(object)?);
        let state = self.state.borrow();
        let added = state.added_positions.get(&id).copied();
        let removed = state.removed_positions.get(&id).copied().flatten();
        Ok(added.is_some() && removed.is_some() && added != removed)
    }

    /// `_memorizeCleanState()`.
    pub fn memorize_clean_state(&self) {
        self.modified.set(false);
    }

    /// `_isDirty()`.
    pub fn is_dirty(&self) -> bool {
        self.modified.get()
    }

    /// `clone $storage`: the same objects in a storage of its own.
    pub fn duplicate(&self) -> Rc<Self> {
        Self::create(
            self.state.borrow().clone(),
            self.modified.get(),
            self.lazy.clone(),
            self.initialized.get(),
        )
    }

    fn report<T>(&self, result: Result<T>) -> Option<T> {
        result
            .map_err(|error| {
                if let Some(Ok(extbase)) = self.lazy.as_ref().map(|r| r.parent.extbase()) {
                    extbase.report_error(error);
                }
            })
            .ok()
    }

    fn get_offset(&self, offset: &Value) -> Result<Value> {
        self.initialize()?;
        match integer(offset) {
            Some(index) => usize::try_from(index).map_or(Ok(Value::Null), |index| self.get(index)),
            None => self.information(offset),
        }
    }

    fn has_offset(&self, offset: &Value) -> Result<bool> {
        self.initialize()?;
        if matches!(offset, Value::Object(_)) {
            return self.contains(offset);
        }
        Ok(integer(offset)
            .and_then(|index| usize::try_from(index).ok())
            .is_some_and(|index| index < self.state.borrow().storage.len()))
    }

    fn call(&self, name: &str, arguments: &[Value]) -> Result<Value> {
        let argument = || {
            arguments.first().ok_or_else(|| {
                Error::new(
                    typo3_php::Error::ARGUMENT_COUNT_ERROR,
                    0,
                    format!(
                        "Too few arguments to function {}::{name}(), 0 passed and exactly 1 expected",
                        self.class_name()
                    ),
                )
            })
        };
        let information = || arguments.get(1).cloned().unwrap_or(Value::Null);
        Ok(match name.to_ascii_lowercase().as_str() {
            "attach" | "offsetset" => {
                self.attach(argument()?, information())?;
                Value::Null
            }
            "detach" => {
                self.detach(argument()?)?;
                Value::Null
            }
            "offsetunset" => {
                let offset = argument()?;
                let object = match integer(offset) {
                    Some(_) => self.get_offset(offset)?,
                    None => offset.clone(),
                };
                self.detach(&object)?;
                Value::Null
            }
            "contains" => self.contains(argument()?)?.into(),
            "offsetexists" => self.has_offset(argument()?)?.into(),
            "offsetget" => self.get_offset(argument()?)?,
            "addall" => {
                self.add_all(&*Self::expect(argument()?)?)?;
                Value::Null
            }
            "removeall" => {
                self.remove_all(&*Self::expect(argument()?)?)?;
                Value::Null
            }
            "toarray" | "getarray" => self.to_vec()?.into_iter().collect::<Array>().into(),
            "count" => Value::Int(self.len()? as i64),
            "getposition" => self.position(argument()?)?.into(),
            "isrelationdirty" => self.is_relation_dirty(argument()?)?.into(),
            "_isdirty" => self.is_dirty().into(),
            "_memorizecleanstate" => {
                self.memorize_clean_state();
                Value::Null
            }
            "isinitialized" if self.lazy.is_some() => self.is_initialized().into(),
            _ if self.has_method(name) => {
                return Err(Error::unsupported(format!("{OBJECT_STORAGE}::{name}()")));
            }
            _ => {
                return Err(Error::new(
                    typo3_php::Error::ERROR,
                    0,
                    format!("Call to undefined method {}::{name}()", self.class_name()),
                ));
            }
        })
    }
}

impl Object for ObjectStorage {
    fn class_name(&self) -> &str {
        if self.lazy.is_some() {
            LAZY_OBJECT_STORAGE
        } else {
            OBJECT_STORAGE
        }
    }

    fn properties(&self) -> Array {
        let state = self.state.borrow();
        let ids = |positions: &HashMap<usize, i64>| -> Array {
            let mut sorted: Vec<_> = positions.iter().collect();
            sorted.sort_by_key(|&(_, position)| *position);
            sorted
                .into_iter()
                .map(|(id, position)| (*id as i64, *position))
                .collect()
        };
        let storage: Array = state
            .storage
            .iter()
            .map(|(id, (object, information))| {
                let entry: Array = [
                    ("obj", Value::Object(object.clone())),
                    ("inf", information.clone()),
                ]
                .into_iter()
                .collect();
                (*id as i64, entry)
            })
            .collect();
        let removed: Array = state
            .removed_positions
            .iter()
            .map(|(id, position)| (*id as i64, Value::from(*position)))
            .collect();
        let mut properties: Array = [
            ("storage", storage.into()),
            ("isModified", Value::Bool(self.modified.get())),
            ("addedObjectsPositions", ids(&state.added_positions).into()),
            ("removedObjectsPositions", removed.into()),
            ("positionCounter", Value::Int(state.position_counter)),
        ]
        .into_iter()
        .collect();
        if let Some(relation) = &self.lazy {
            properties.insert("parentObject", relation.parent.to_value());
            properties.insert("propertyName", relation.property.as_str());
            properties.insert("fieldValue", relation.field_value.clone());
            properties.insert("isInitialized", self.initialized.get());
        }
        properties
    }

    fn public_properties(&self) -> Array {
        Array::new()
    }

    fn has_method(&self, name: &str) -> bool {
        const METHODS: [&str; 26] = [
            "rewind",
            "valid",
            "key",
            "current",
            "next",
            "count",
            "offsetSet",
            "offsetExists",
            "offsetUnset",
            "offsetGet",
            "contains",
            "attach",
            "detach",
            "getInfo",
            "setInfo",
            "addAll",
            "removeAll",
            "toArray",
            "getArray",
            "_memorizeCleanState",
            "_isDirty",
            "isRelationDirty",
            "getPosition",
            "__serialize",
            "__unserialize",
            "isInitialized",
        ];
        let known = if self.lazy.is_some() {
            &METHODS[..]
        } else {
            &METHODS[..23]
        };
        known.iter().any(|m| m.eq_ignore_ascii_case(name))
    }

    fn call_method(&self, name: &str, arguments: Vec<Value>) -> Result<Value, typo3_php::Error> {
        Ok(self.call(name, &arguments)?)
    }

    fn instance_of(&self, class: &str) -> bool {
        let is = |names: &[&str]| names.iter().any(|name| name.eq_ignore_ascii_case(class));
        is(&[
            OBJECT_STORAGE,
            "Countable",
            "Iterator",
            "Traversable",
            "ArrayAccess",
            "TYPO3\\CMS\\Extbase\\Persistence\\ObjectMonitoringInterface",
        ]) || self.lazy.is_some()
            && is(&[
                LAZY_OBJECT_STORAGE,
                "TYPO3\\CMS\\Extbase\\Persistence\\Generic\\LoadingStrategyInterface",
            ])
    }

    fn is_array_access(&self) -> bool {
        true
    }

    fn offset_exists(&self, offset: &Value) -> bool {
        self.report(self.has_offset(offset)).unwrap_or(false)
    }

    fn offset_get(&self, offset: &Value) -> Result<Value, typo3_php::Error> {
        Ok(self.get_offset(offset)?)
    }

    fn iterate(&self) -> Option<Vec<(Value, Value)>> {
        let entries = self.report(self.entries())?;
        Some(
            entries
                .into_iter()
                .map(|(object, _)| {
                    let key = match &object {
                        Value::Object(object) => object_id(object).to_string(),
                        _ => String::new(),
                    };
                    (key.into(), object)
                })
                .collect(),
        )
    }

    fn count(&self) -> Option<i64> {
        self.report(self.len()).map(|count| count as i64)
    }

    fn php_clone(&self) -> Option<Value> {
        Some(self.duplicate().to_value())
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }
}
