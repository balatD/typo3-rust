//! `Generic\QueryResult`. Not ported yet.

use std::rc::Rc;

use typo3_php::Value;

use super::Query;
use crate::domain_object::DomainObject;
use crate::{Error, Result};

/// The objects a query finds, fetched when they are needed first. It has to implement
/// `typo3_php::Object` for templates (`Countable`, `Iterator`, `ArrayAccess`).
#[derive(Clone)]
pub struct QueryResult {
    query: Rc<Query>,
}

fn unsupported<T>(method: &str) -> Result<T> {
    Err(Error::unsupported(format!(
        "Extbase query results: {method}()"
    )))
}

impl QueryResult {
    /// `getQuery()`.
    pub fn query(&self) -> &Query {
        &self.query
    }

    /// `getFirst()`.
    pub fn first(&self) -> Result<Option<Rc<DomainObject>>> {
        unsupported("getFirst")
    }

    /// `toArray()`.
    pub fn to_vec(&self) -> Result<Vec<Rc<DomainObject>>> {
        unsupported("toArray")
    }

    /// `count()`.
    pub fn len(&self) -> Result<usize> {
        unsupported("count")
    }

    pub fn is_empty(&self) -> Result<bool> {
        Ok(self.len()? == 0)
    }

    /// The result as template variable.
    pub fn to_value(&self) -> Result<Value> {
        unsupported("render")
    }
}
