//! `Persistence\Repository`. Not ported yet.

use std::rc::{Rc, Weak};

use typo3_php::Value;

use super::{Query, QueryResult, QuerySettings, SortDirection};
use crate::domain_object::DomainObject;
use crate::{Error, Extbase, Result};

type Initialize = Rc<dyn Fn(&mut QuerySettings)>;

/// A repository class. Its own find methods are Rust functions of the extension that take the
/// [`Repository`].
#[derive(Clone)]
pub struct RepositoryDefinition {
    class_name: String,
    object_type: String,
    default_orderings: Vec<(String, SortDirection)>,
    default_query_settings: Option<Initialize>,
}

impl RepositoryDefinition {
    /// A repository of the model `ClassNamingUtility::translateRepositoryNameToModelName()`
    /// derives from the class name.
    pub fn new(class_name: &str) -> Self {
        let class_name = class_name.trim_start_matches('\\');
        let model = class_name.replace("\\Domain\\Repository", "\\Domain\\Model");
        Self {
            class_name: class_name.to_owned(),
            object_type: model
                .strip_suffix("Repository")
                .unwrap_or(&model)
                .to_owned(),
            default_orderings: Vec::new(),
            default_query_settings: None,
        }
    }

    /// An entry of `$defaultOrderings`.
    pub fn order_by(mut self, property: &str, direction: SortDirection) -> Self {
        self.default_orderings
            .push((property.to_owned(), direction));
        self
    }

    /// `initializeObject()` with `setDefaultQuerySettings()`: changes the settings of new queries.
    pub fn query_settings(mut self, initialize: impl Fn(&mut QuerySettings) + 'static) -> Self {
        self.default_query_settings = Some(Rc::new(initialize));
        self
    }

    pub fn class_name(&self) -> &str {
        &self.class_name
    }

    pub fn object_type(&self) -> &str {
        &self.object_type
    }

    pub fn default_orderings(&self) -> &[(String, SortDirection)] {
        &self.default_orderings
    }

    pub fn default_query_settings(&self) -> Option<&dyn Fn(&mut QuerySettings)> {
        self.default_query_settings.as_deref()
    }
}

/// A repository of the current request, see
/// [`PersistenceManager::repository`](super::PersistenceManager::repository).
pub struct Repository {
    #[allow(dead_code)]
    extbase: Weak<Extbase>,
    definition: Rc<RepositoryDefinition>,
}

fn unsupported<T>(method: &str) -> Result<T> {
    Err(Error::unsupported(format!(
        "Extbase repositories: {method}()"
    )))
}

impl Repository {
    pub(crate) fn new(extbase: Weak<Extbase>, definition: Rc<RepositoryDefinition>) -> Self {
        Self {
            extbase,
            definition,
        }
    }

    pub fn definition(&self) -> &RepositoryDefinition {
        &self.definition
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

    pub fn find_all(&self) -> Result<QueryResult> {
        unsupported("findAll")
    }

    /// `findByUid()`.
    pub fn find_by_uid(&self, uid: i64) -> Result<Option<Rc<DomainObject>>> {
        let _ = uid;
        unsupported("findByUid")
    }

    /// `findBy()`; empty orderings stand for the default ones.
    pub fn find_by(
        &self,
        criteria: &[(&str, Value)],
        order_by: &[(&str, SortDirection)],
        limit: Option<u64>,
        offset: Option<u64>,
    ) -> Result<QueryResult> {
        let _ = (criteria, order_by, limit, offset);
        unsupported("findBy")
    }

    /// `findOneBy()`.
    pub fn find_one_by(
        &self,
        criteria: &[(&str, Value)],
        order_by: &[(&str, SortDirection)],
    ) -> Result<Option<Rc<DomainObject>>> {
        let _ = (criteria, order_by);
        unsupported("findOneBy")
    }

    /// `count()`.
    pub fn count(&self, criteria: &[(&str, Value)]) -> Result<usize> {
        let _ = criteria;
        unsupported("count")
    }

    pub fn create_query(&self) -> Result<Query> {
        unsupported("createQuery")
    }
}
