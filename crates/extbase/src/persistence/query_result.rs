//! `Generic\QueryResult`.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use typo3_php::{Array, Object, Value};

use super::{DataMapper, Query, storage};
use crate::domain_object::DomainObject;
use crate::{Error, Result};

pub const QUERY_RESULT: &str = "TYPO3\\CMS\\Extbase\\Persistence\\Generic\\QueryResult";

struct State {
    this: Weak<State>,
    query: Rc<Query>,
    objects: RefCell<Option<Vec<Rc<DomainObject>>>>,
    count: Cell<Option<usize>>,
}

/// The objects a query finds, fetched when they are needed first. Clones are the same PHP object.
#[derive(Clone)]
pub struct QueryResult(Rc<State>);

impl QueryResult {
    pub(super) fn new(query: Query) -> Self {
        Self(Rc::new_cyclic(|this| State {
            this: this.clone(),
            query: Rc::new(query),
            objects: RefCell::new(None),
            count: Cell::new(None),
        }))
    }

    pub fn from_value(value: &Value) -> Option<Self> {
        match value {
            Value::Object(object) => {
                let state = object.as_any()?.downcast_ref::<State>()?;
                state.this.upgrade().map(Self)
            }
            _ => None,
        }
    }

    /// `getQuery()`.
    pub fn query(&self) -> &Query {
        &self.0.query
    }

    /// `getFirst()`.
    pub fn first(&self) -> Result<Option<Rc<DomainObject>>> {
        if let Some(objects) = &*self.0.objects.borrow() {
            return Ok(objects.first().cloned());
        }
        let mut query = Query::clone(&self.0.query);
        query.limit = Some(1);
        Ok(self.0.fetch(&query)?.into_iter().next())
    }

    /// `toArray()`.
    pub fn to_vec(&self) -> Result<Vec<Rc<DomainObject>>> {
        self.0.objects()
    }

    /// `count()`.
    pub fn len(&self) -> Result<usize> {
        self.0.len()
    }

    pub fn is_empty(&self) -> Result<bool> {
        Ok(self.len()? == 0)
    }

    /// The result as template variable.
    pub fn to_value(&self) -> Result<Value> {
        Ok(Value::Object(self.0.clone()))
    }
}

impl State {
    fn fetch(&self, query: &Query) -> Result<Vec<Rc<DomainObject>>> {
        let extbase = query.extbase()?;
        let rows = storage::object_data(&extbase, query)?;
        DataMapper::new(&extbase, Some(self.query.clone())).map(query.object_type(), &rows)
    }

    /// `initialize()`.
    fn objects(&self) -> Result<Vec<Rc<DomainObject>>> {
        if let Some(objects) = &*self.objects.borrow() {
            return Ok(objects.clone());
        }
        let objects = self.fetch(&self.query)?;
        *self.objects.borrow_mut() = Some(objects.clone());
        Ok(objects)
    }

    fn len(&self) -> Result<usize> {
        if let Some(count) = self.count.get() {
            return Ok(count);
        }
        let loaded = self.objects.borrow().as_ref().map(Vec::len);
        let count = match loaded {
            Some(count) => count,
            None => self.query.count()?,
        };
        self.count.set(Some(count));
        Ok(count)
    }

    fn report<T>(&self, result: Result<T>) -> Option<T> {
        result
            .map_err(|error| {
                if let Ok(extbase) = self.query.extbase() {
                    extbase.report_error(error);
                }
            })
            .ok()
    }

    fn at(&self, offset: &Value) -> Result<Option<Rc<DomainObject>>> {
        let index = match offset {
            Value::Int(index) => Some(*index),
            Value::String(text) => match typo3_php::Key::from_bytes(text) {
                typo3_php::Key::Int(index) => Some(index),
                typo3_php::Key::String(_) => None,
            },
            _ => None,
        };
        let objects = self.objects()?;
        Ok(index
            .and_then(|index| usize::try_from(index).ok())
            .and_then(|index| objects.get(index).cloned()))
    }
}

impl Object for State {
    fn class_name(&self) -> &str {
        QUERY_RESULT
    }

    fn public_properties(&self) -> Array {
        Array::new()
    }

    fn has_method(&self, name: &str) -> bool {
        [
            "getQuery",
            "getFirst",
            "count",
            "toArray",
            "offsetExists",
            "offsetGet",
            "offsetSet",
            "offsetUnset",
            "current",
            "key",
            "next",
            "rewind",
            "valid",
        ]
        .iter()
        .any(|method| method.eq_ignore_ascii_case(name))
    }

    fn call_method(&self, name: &str, arguments: Vec<Value>) -> Result<Value, typo3_php::Error> {
        let object = |object: Option<Rc<DomainObject>>| {
            object.map_or(Value::Null, |object| object.to_value())
        };
        let offset = arguments.first().unwrap_or(&Value::Null);
        Ok(match name.to_ascii_lowercase().as_str() {
            "getfirst" => match self.this.upgrade() {
                Some(state) => object(QueryResult(state).first()?),
                None => Value::Null,
            },
            "count" => (self.len()? as i64).into(),
            "toarray" => self
                .objects()?
                .iter()
                .map(|object| object.to_value())
                .collect::<Array>()
                .into(),
            "offsetexists" => self.at(offset)?.is_some().into(),
            "offsetget" => object(self.at(offset)?),
            _ if self.has_method(name) => {
                return Err(Error::unsupported(format!("{QUERY_RESULT}::{name}()")).into());
            }
            _ => {
                return Err(typo3_php::Error::new(
                    typo3_php::Error::ERROR,
                    format!("Call to undefined method {QUERY_RESULT}::{name}()"),
                ));
            }
        })
    }

    fn instance_of(&self, class: &str) -> bool {
        [
            QUERY_RESULT,
            "TYPO3\\CMS\\Extbase\\Persistence\\QueryResultInterface",
            "Countable",
            "Iterator",
            "Traversable",
            "ArrayAccess",
        ]
        .iter()
        .any(|name| name.eq_ignore_ascii_case(class))
    }

    fn is_array_access(&self) -> bool {
        true
    }

    fn offset_exists(&self, offset: &Value) -> bool {
        self.report(self.at(offset)).flatten().is_some()
    }

    fn offset_get(&self, offset: &Value) -> Result<Value, typo3_php::Error> {
        Ok(self
            .at(offset)?
            .map_or(Value::Null, |object| object.to_value()))
    }

    fn iterate(&self) -> Option<Vec<(Value, Value)>> {
        let objects = self.report(self.objects())?;
        Some(
            objects
                .iter()
                .enumerate()
                .map(|(index, object)| ((index as i64).into(), object.to_value()))
                .collect(),
        )
    }

    fn count(&self) -> Option<i64> {
        self.report(self.len()).map(|count| count as i64)
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }
}
