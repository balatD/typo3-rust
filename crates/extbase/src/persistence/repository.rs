//! `Persistence\Repository`.

use std::rc::{Rc, Weak};

use typo3_php::Value;

use super::{Query, QueryResult, QuerySettings, SortDirection, feature, upgrade};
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
    extbase: Weak<Extbase>,
    definition: Rc<RepositoryDefinition>,
    default_query_settings: Option<QuerySettings>,
}

impl Repository {
    pub(super) fn new(
        extbase: Weak<Extbase>,
        definition: Rc<RepositoryDefinition>,
        default_query_settings: Option<QuerySettings>,
    ) -> Self {
        Self {
            extbase,
            definition,
            default_query_settings,
        }
    }

    pub fn definition(&self) -> &RepositoryDefinition {
        &self.definition
    }

    fn check_type(&self, object: &DomainObject, given: &str, code: i64) -> Result<()> {
        let object_type = self.definition.object_type();
        if object.schema().is_a(object_type) {
            return Ok(());
        }
        Err(Error::new(
            "TYPO3\\CMS\\Extbase\\Persistence\\Exception\\IllegalObjectTypeException",
            code,
            format!("The {given} was not of the type ({object_type}) this repository manages."),
        ))
    }

    pub fn add(&self, object: &Rc<DomainObject>) -> Result<()> {
        self.check_type(object, "object given to add()", 1248363335)?;
        upgrade(&self.extbase)?.persistence_manager().add(object)
    }

    pub fn remove(&self, object: &Rc<DomainObject>) -> Result<()> {
        self.check_type(object, "object given to remove()", 1248363336)?;
        upgrade(&self.extbase)?.persistence_manager().remove(object)
    }

    pub fn update(&self, object: &Rc<DomainObject>) -> Result<()> {
        self.check_type(object, "modified object given to update()", 1249479625)?;
        upgrade(&self.extbase)?.persistence_manager().update(object)
    }

    pub fn find_all(&self) -> Result<QueryResult> {
        let query = self.create_query()?;
        if query.settings.storage_page_ids.is_empty() || !query.settings.respect_storage_page {
            let extbase = upgrade(&self.extbase)?;
            if feature(&extbase, "frontend.cache.autoTagging") {
                let table = query.source().object_table();
                extbase.services().add_cache_tag(table, None)?;
            }
        } else {
            self.add_storage_cache_tags(&query)?;
        }
        query.execute()
    }

    /// `countAll()`.
    pub fn count_all(&self) -> Result<usize> {
        self.find_all()?.len()
    }

    /// `removeAll()`.
    pub fn remove_all(&self) -> Result<()> {
        for object in self.find_all()?.to_vec()? {
            self.remove(&object)?;
        }
        Ok(())
    }

    /// `findByUid()`.
    pub fn find_by_uid(&self, uid: i64) -> Result<Option<Rc<DomainObject>>> {
        upgrade(&self.extbase)?
            .persistence_manager()
            .get_object_by_identifier(&uid.to_string(), self.definition.object_type())
    }

    /// `findBy()`; empty orderings stand for the default ones.
    pub fn find_by(
        &self,
        criteria: &[(&str, Value)],
        order_by: &[(&str, SortDirection)],
        limit: Option<u64>,
        offset: Option<u64>,
    ) -> Result<QueryResult> {
        let mut query = self.create_query()?;
        let mut constraints = Vec::new();
        for (property, value) in criteria {
            constraints.push(query.equals(property, value.clone())?);
        }
        if constraints.len() == 1 {
            query = query.matching(constraints.remove(0));
        } else if !constraints.is_empty() {
            let constraint = query.logical_and(constraints)?;
            query = query.matching(constraint);
        }
        if !order_by.is_empty() {
            query = query.set_orderings(order_by.iter().copied());
        }
        query.limit = limit;
        query.offset = offset;
        self.add_storage_cache_tags(&query)?;
        query.execute()
    }

    /// `findOneBy()`.
    pub fn find_one_by(
        &self,
        criteria: &[(&str, Value)],
        order_by: &[(&str, SortDirection)],
    ) -> Result<Option<Rc<DomainObject>>> {
        self.find_by(criteria, order_by, Some(1), None)?.first()
    }

    /// `count()`.
    pub fn count(&self, criteria: &[(&str, Value)]) -> Result<usize> {
        self.find_by(criteria, &[], None, None)?.len()
    }

    pub fn create_query(&self) -> Result<Query> {
        let query = upgrade(&self.extbase)?
            .persistence_manager()
            .create_query_for_type(self.definition.object_type())?;
        let orderings = self.definition.default_orderings();
        let mut query = query.set_orderings(
            orderings
                .iter()
                .map(|(property, direction)| (property.as_str(), *direction)),
        );
        if let Some(settings) = &self.default_query_settings {
            query.settings = settings.clone();
        }
        Ok(query)
    }

    /// `addStorageCacheTags()`.
    fn add_storage_cache_tags(&self, query: &Query) -> Result<()> {
        let extbase = upgrade(&self.extbase)?;
        if feature(&extbase, "frontend.cache.autoTagging") {
            let table = query.source().object_table();
            for page in &query.settings.storage_page_ids {
                let tag = format!("{table}_pid_{page}");
                extbase.services().add_cache_tag(&tag, None)?;
            }
        }
        Ok(())
    }
}
