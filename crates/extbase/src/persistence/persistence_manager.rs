//! `Generic\PersistenceManager` with `Backend` and `Session`. Not ported yet.

use std::rc::{Rc, Weak};

use super::{Query, Repository};
use crate::domain_object::DomainObject;
use crate::{Error, Extbase, Result};

/// The unit of work and identity map of a request.
pub struct PersistenceManager {
    extbase: Weak<Extbase>,
}

fn unsupported<T>(method: &str) -> Result<T> {
    Err(Error::unsupported(format!(
        "Extbase persistence: {method}()"
    )))
}

impl PersistenceManager {
    pub(crate) fn new(extbase: Weak<Extbase>) -> Self {
        Self { extbase }
    }

    /// The repository of a declared class.
    pub fn repository(&self, class: &str) -> Result<Repository> {
        let extbase = self
            .extbase
            .upgrade()
            .ok_or_else(|| Error::unsupported("persistence after the end of the request"))?;
        Ok(Repository::new(
            self.extbase.clone(),
            extbase.registry().repository(class)?,
        ))
    }

    pub fn add(&self, object: &Rc<DomainObject>) -> Result<()> {
        let _ = object;
        unsupported("add")
    }

    pub fn remove(&self, object: &Rc<DomainObject>) -> Result<()> {
        let _ = object;
        unsupported("remove")
    }

    pub fn update(&self, object: &Rc<DomainObject>) -> Result<()> {
        let _ = object;
        unsupported("update")
    }

    pub fn persist_all(&self) -> Result<()> {
        unsupported("persistAll")
    }

    /// `clearState()`: forgets all objects, releasing them with [`DomainObject::release`].
    pub fn clear_state(&self) -> Result<()> {
        unsupported("clearState")
    }

    /// `isNewObject()`.
    pub fn is_new_object(&self, object: &Rc<DomainObject>) -> Result<bool> {
        let _ = object;
        unsupported("isNewObject")
    }

    /// `getIdentifierByObject()`.
    pub fn get_identifier_by_object(&self, object: &Rc<DomainObject>) -> Result<Option<String>> {
        let _ = object;
        unsupported("getIdentifierByObject")
    }

    /// `getObjectByIdentifier()`.
    pub fn get_object_by_identifier(
        &self,
        identifier: &str,
        object_type: &str,
    ) -> Result<Option<Rc<DomainObject>>> {
        let _ = (identifier, object_type);
        unsupported("getObjectByIdentifier")
    }

    /// `createQueryForType()`.
    pub fn create_query_for_type(&self, object_type: &str) -> Result<Query> {
        let _ = object_type;
        unsupported("createQueryForType")
    }
}
