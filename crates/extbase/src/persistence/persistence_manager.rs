//! `Generic\PersistenceManager` with what `Backend`, `QueryFactory` and `DataMapFactory` keep.

use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use indexmap::IndexMap;
use typo3_datahandler::php::int_explode;
use typo3_datahandler::schema::SchemaFactory;
use typo3_page::OverlayType;
use typo3_php::{Array, Value};

use super::backend::Backend;
use super::session::{Session, base_identifier, build_identifier, object_id};
use super::{
    DataMap, LazyLoadingProxy, Query, QuerySettings, Repository, data_map, storage, storage_pages,
    upgrade,
};
use crate::configuration::ConfigurationType;
use crate::domain_object::DomainObject;
use crate::{Error, Extbase, Result};

/// Objects by `spl_object_id()`.
type Objects = IndexMap<usize, Rc<DomainObject>>;

/// The unit of work and identity map of a request.
pub struct PersistenceManager {
    extbase: Weak<Extbase>,
    session: RefCell<Session>,
    added: RefCell<Objects>,
    changed: RefCell<Objects>,
    removed: RefCell<Objects>,
    data_maps: RefCell<HashMap<String, Rc<DataMap>>>,
    classes: OnceCell<Array>,
    schema: OnceCell<Rc<SchemaFactory>>,
    /// `$defaultQuerySettings` of the repositories with an `initializeObject()`.
    default_query_settings: RefCell<HashMap<String, QuerySettings>>,
    configuration: RefCell<Option<Array>>,
    correlation_scope: RefCell<Option<String>>,
    changed_records: RefCell<Vec<(String, i64)>>,
}

impl PersistenceManager {
    pub(crate) fn new(extbase: Weak<Extbase>) -> Self {
        Self {
            extbase,
            session: RefCell::default(),
            added: RefCell::default(),
            changed: RefCell::default(),
            removed: RefCell::default(),
            data_maps: RefCell::default(),
            classes: OnceCell::new(),
            schema: OnceCell::new(),
            default_query_settings: RefCell::default(),
            configuration: RefCell::default(),
            correlation_scope: RefCell::default(),
            changed_records: RefCell::default(),
        }
    }

    pub(super) fn session(&self) -> &RefCell<Session> {
        &self.session
    }

    pub(super) fn schema_factory(&self, extbase: &Extbase) -> &Rc<SchemaFactory> {
        self.schema
            .get_or_init(|| Rc::new(SchemaFactory::new(&extbase.services().tca())))
    }

    pub(super) fn classes_configuration(&self, extbase: &Extbase) -> &Array {
        self.classes
            .get_or_init(|| data_map::classes_configuration(extbase))
    }

    pub(super) fn data_map(&self, extbase: &Extbase, class: &str) -> Result<Rc<DataMap>> {
        let class = class.trim_start_matches('\\');
        if let Some(data_map) = self.data_maps.borrow().get(class) {
            return Ok(data_map.clone());
        }
        let data_map = Rc::new(data_map::build(extbase, self, class)?);
        self.data_maps
            .borrow_mut()
            .insert(class.to_owned(), data_map.clone());
        Ok(data_map)
    }

    /// `DataMapFactory::buildDataMap()`.
    pub fn build_data_map(&self, class: &str) -> Result<Rc<DataMap>> {
        self.data_map(&*upgrade(&self.extbase)?, class)
    }

    /// Uses the given framework configuration instead of the one of the current plugin, for code
    /// that runs without a plugin. Upstream falls back to an empty one without a request.
    pub fn use_framework_configuration(&self, configuration: Array) {
        *self.configuration.borrow_mut() = Some(configuration);
    }

    pub(super) fn framework_configuration(&self, extbase: &Extbase) -> Result<Array> {
        if let Some(configuration) = &*self.configuration.borrow() {
            return Ok(configuration.clone());
        }
        extbase
            .configuration_manager()
            .get_configuration(ConfigurationType::Framework, None, None)
    }

    /// The scope of the history entries of one `persistAll()`.
    pub(super) fn correlation_scope(&self) -> String {
        self.correlation_scope
            .borrow_mut()
            .get_or_insert_with(typo3_datahandler::random_scope)
            .clone()
    }

    pub(super) fn record_changed(&self, table: &str, uid: i64) {
        self.changed_records
            .borrow_mut()
            .push((table.to_owned(), uid));
    }

    /// The records written since the last call, which `CacheService` registers to clear the
    /// caches of their pages at the end of a plugin.
    pub fn take_changed_records(&self) -> Vec<(String, i64)> {
        self.changed_records.take()
    }

    /// The repository of a declared class.
    pub fn repository(&self, class: &str) -> Result<Repository> {
        let extbase = upgrade(&self.extbase)?;
        let definition = extbase.registry().repository(class)?;
        let class = definition.class_name();
        if let Some(initialize) = definition.default_query_settings()
            && !self.default_query_settings.borrow().contains_key(class)
        {
            let mut settings = self
                .create_query_for_type(definition.object_type())?
                .settings;
            initialize(&mut settings);
            self.default_query_settings
                .borrow_mut()
                .insert(class.to_owned(), settings);
        }
        let settings = self.default_query_settings.borrow().get(class).cloned();
        Ok(Repository::new(
            self.extbase.clone(),
            definition.clone(),
            settings,
        ))
    }

    pub fn add(&self, object: &Rc<DomainObject>) -> Result<()> {
        let id = object_id(object);
        self.added.borrow_mut().insert(id, object.clone());
        self.removed.borrow_mut().shift_remove(&id);
        Ok(())
    }

    pub fn remove(&self, object: &Rc<DomainObject>) -> Result<()> {
        let id = object_id(object);
        if self.added.borrow_mut().shift_remove(&id).is_none() {
            self.removed.borrow_mut().insert(id, object.clone());
        }
        Ok(())
    }

    pub fn update(&self, object: &Rc<DomainObject>) -> Result<()> {
        if self.is_new_object(object)? {
            return Err(Error::new(
                "TYPO3\\CMS\\Extbase\\Persistence\\Exception\\UnknownObjectException",
                1249479819,
                format!(
                    "The object of type \"{}\" given to update must be persisted already, but is new.",
                    object.schema().class_name()
                ),
            ));
        }
        self.changed
            .borrow_mut()
            .insert(object_id(object), object.clone());
        Ok(())
    }

    /// `persistAll()`. The `Event\Persistence` events are not dispatched; their listener
    /// `ExtbaseHistoryTracker` is part of the port.
    pub fn persist_all(&self) -> Result<()> {
        let extbase = upgrade(&self.extbase)?;
        if [&self.added, &self.changed, &self.removed]
            .iter()
            .all(|objects| objects.borrow().is_empty())
        {
            return Ok(());
        }
        storage::require_live_workspace(&extbase)?;
        self.correlation_scope.take();
        let objects = |registered: &RefCell<Objects>| -> Vec<Rc<DomainObject>> {
            registered.borrow().values().cloned().collect()
        };
        Backend::new(&extbase, self).commit(
            &objects(&self.added),
            &objects(&self.changed),
            &objects(&self.removed),
        )?;
        for registered in [&self.added, &self.changed, &self.removed] {
            registered.take();
        }
        Ok(())
    }

    /// `clearState()`: forgets all objects. They stay usable until the end of the request.
    pub fn clear_state(&self) -> Result<()> {
        self.added.borrow_mut().clear();
        self.changed.borrow_mut().clear();
        self.removed.borrow_mut().clear();
        self.session.borrow_mut().destroy();
        Ok(())
    }

    /// `isNewObject()`.
    pub fn is_new_object(&self, object: &Rc<DomainObject>) -> Result<bool> {
        Ok(!self.session.borrow().has_object(object))
    }

    /// `getIdentifierByObject()`.
    pub fn get_identifier_by_object(&self, object: &Rc<DomainObject>) -> Result<Option<String>> {
        let session = self.session.borrow();
        Ok(session
            .identifier(object)
            .map(|identifier| base_identifier(identifier).to_owned()))
    }

    /// `getIdentifierByObject()` of a value that may be a lazy proxy; null for other values.
    pub fn get_identifier_by_value(&self, value: &Value) -> Result<Option<String>> {
        match DomainObject::from_value(&LazyLoadingProxy::resolve(value.clone())?) {
            Some(object) => self.get_identifier_by_object(&object),
            None => Ok(None),
        }
    }

    /// `getObjectByIdentifier()`.
    pub fn get_object_by_identifier(
        &self,
        identifier: &str,
        object_type: &str,
    ) -> Result<Option<Rc<DomainObject>>> {
        let mut query = self.create_query_for_type(object_type)?;
        // Overlays are needed to find an object by the uid of its translation.
        let aspect = &mut query.settings.language_aspect;
        if aspect.overlay_type == OverlayType::Off {
            aspect.overlay_type = OverlayType::Mixed;
        }
        let session_identifier = build_identifier(identifier, aspect);
        let object = self
            .session
            .borrow()
            .object(&session_identifier, object_type);
        if object.is_some() {
            return Ok(object);
        }
        query.settings.respect_storage_page = false;
        query.settings.respect_sys_language = false;
        let constraint = query.equals("uid", identifier)?;
        query.matching(constraint).execute()?.first()
    }

    /// `createQueryForType()`.
    pub fn create_query_for_type(&self, object_type: &str) -> Result<Query> {
        let extbase = upgrade(&self.extbase)?;
        let data_map = self.data_map(&extbase, object_type)?;
        let mut settings = QuerySettings::new(&extbase);
        settings.respect_storage_page = !data_map.root_level;
        let pages = storage_pages(&self.framework_configuration(&extbase)?);
        settings.storage_page_ids = int_explode(",", &pages, false);
        Ok(Query::new(
            self.extbase.clone(),
            &data_map.class_name,
            &data_map.table_name,
            settings,
        ))
    }
}

impl Drop for PersistenceManager {
    /// Models refer to each other, which would keep them in memory.
    fn drop(&mut self) {
        let mut objects = self.session.get_mut().take_objects();
        for registered in [&self.added, &self.changed, &self.removed] {
            objects.extend(registered.take().into_values());
        }
        for object in &objects {
            object.release();
        }
    }
}
