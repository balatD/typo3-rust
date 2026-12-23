//! `Generic\Backend`: writes new, changed and removed objects with their relations.

use std::collections::HashSet;
use std::rc::Rc;

use typo3_datahandler::php::{array_merge, array_path, int_explode, string_at};
use typo3_php::{Array, Value};

use super::data_mapper::date_value;
use super::history::{self, Action};
use super::session::{build_identifier, object_id};
use super::{
    ColumnMap, DataMap, DataMapper, LazyLoadingProxy, ObjectStorage, PersistenceManager, Relation,
    dates, feature, reference_index, storage,
};
use crate::domain_object::{DOMAIN_OBJECT_INTERFACE, DomainObject};
use crate::event::{
    EntityAddedToPersistenceEvent, EntityFinalizedAfterPersistenceEvent, EntityPersistedEvent,
    EntityRemovedFromPersistenceEvent, EntityUpdatedInPersistenceEvent,
};
use crate::reflection::Property;
use crate::{Error, Extbase, Result};

const ABSTRACT_VALUE_OBJECT: &str = "TYPO3\\CMS\\Extbase\\DomainObject\\AbstractValueObject";

pub(super) struct Backend<'a> {
    extbase: &'a Rc<Extbase>,
    manager: &'a PersistenceManager,
    /// `$visitedDuringPersistence` by `spl_object_id()`.
    visited: HashSet<usize>,
}

/// The parent of a new object: the object, its property for a relation to one.
type Parent<'p> = (&'p Rc<DomainObject>, Option<&'p str>);

/// `propertyValueIsLazyLoaded()`.
fn is_not_loaded(value: &Value) -> bool {
    LazyLoadingProxy::from_value(value).is_some()
        || ObjectStorage::from_value(value).is_some_and(|storage| !storage.is_initialized())
}

fn domain_object(value: &Value) -> Result<Rc<DomainObject>> {
    DomainObject::from_value(value).ok_or_else(|| {
        Error::unsupported("persisting an ObjectStorage with other objects than domain objects")
    })
}

/// The uid of the translation if the object is one.
fn localized_uid(object: &DomainObject) -> Option<i64> {
    match object.get_property("_localizedUid") {
        Value::Int(uid) => Some(uid),
        _ => None,
    }
}

impl<'a> Backend<'a> {
    pub fn new(extbase: &'a Rc<Extbase>, manager: &'a PersistenceManager) -> Self {
        Self {
            extbase,
            manager,
            visited: HashSet::new(),
        }
    }

    /// `commit()`.
    pub fn commit(
        &mut self,
        added: &[Rc<DomainObject>],
        changed: &[Rc<DomainObject>],
        removed: &[Rc<DomainObject>],
    ) -> Result<()> {
        for object in added {
            if object.is_new() {
                self.insert(object, None)?;
            }
            self.persist(object)?;
        }
        for object in changed {
            self.persist(object)?;
        }
        for object in removed {
            if self.manager.session().borrow().has_object(object) {
                self.remove(object)?;
                self.manager.session().borrow_mut().unregister(object);
            }
        }
        Ok(())
    }

    fn data_map(&self, object: &DomainObject) -> Result<Rc<DataMap>> {
        self.manager
            .data_map(self.extbase, object.schema().class_name())
    }

    fn update_references(&self, table: &str, uid: i64) -> Result<()> {
        let schema = self.manager.schema_factory(self.extbase).clone();
        reference_index::update(self.extbase, schema, table, uid)
    }

    /// `persistObject()`.
    fn persist(&mut self, object: &Rc<DomainObject>) -> Result<()> {
        if self.visited.contains(&object_id(object)) {
            return Ok(());
        }
        let mut row = Array::new();
        let mut queue = Vec::new();
        let data_map = self.data_map(object)?;
        let schema = object.schema().clone();
        for property in schema.domain_object_properties() {
            let name = property.name();
            let Some(column) = data_map.column_map(name) else {
                continue;
            };
            let value = object.get_property(name);
            if is_not_loaded(&value) {
                continue;
            }
            if let Some(storage) = ObjectStorage::from_value(&value) {
                let was_emptied = storage.is_empty()?
                    && match ObjectStorage::from_value(&object.clean_property(name)) {
                        Some(clean) => !clean.is_empty()?,
                        None => false,
                    };
                if object.is_new() || storage.is_dirty() || was_emptied {
                    self.persist_storage(&storage, object, property, column, &mut row)?;
                    storage.memorize_clean_state();
                }
                queue.extend(
                    storage
                        .to_vec()?
                        .iter()
                        .filter_map(DomainObject::from_value),
                );
            } else if let Some(related) = DomainObject::from_value(&value) {
                if object.is_dirty(Some(name))? {
                    if related.is_new() {
                        self.insert(&related, Some((object, Some(name))))?;
                    }
                    let plain = self.plain_value(&value, None, property)?;
                    row.insert(column.column_name.as_str(), plain);
                }
                queue.push(related);
            } else if object.is_new() || object.is_dirty(Some(name))? {
                let plain = self.plain_value(&value, Some(column), property)?;
                row.insert(column.column_name.as_str(), plain);
            }
        }
        if !row.is_empty() {
            self.update(object, row)?;
            object.memorize_clean_state(None);
        }
        self.visited.insert(object_id(object));
        for related in queue {
            self.persist(&related)?;
        }
        self.extbase.dispatch(|| EntityPersistedEvent {
            object: object.clone(),
        })?;
        Ok(())
    }

    /// `persistObjectStorage()`.
    fn persist_storage(
        &mut self,
        storage: &ObjectStorage,
        parent: &Rc<DomainObject>,
        property: &Property,
        column: &ColumnMap,
        row: &mut Array,
    ) -> Result<()> {
        let name = property.name();
        let clean = ObjectStorage::from_value(&parent.clean_property(name));
        if let Some(clean) = &clean {
            for removed in clean.to_vec()? {
                if storage.contains(&removed)? {
                    continue;
                }
                let removed = domain_object(&removed)?;
                self.detach(&removed, parent, column)?;
                if column.type_of_relation == Relation::HasMany
                    && property.cascade() == Some("remove")
                {
                    self.remove(&removed)?;
                }
            }
        }
        let mut uids: Vec<String> = Vec::new();
        let mut sorting = 1;
        let mut following_changed = false;
        for value in storage.to_vec()? {
            let object = domain_object(&value)?;
            sorting = if uids.is_empty() { 1 } else { sorting + 1 };
            let clean_position = match &clean {
                Some(clean) => clean.position(&value)?,
                None => None,
            };
            let position = storage.position(&value)?;
            if object.is_new() {
                self.insert(&object, Some((parent, None)))?;
                self.attach(&object, parent, column, sorting, false)?;
                following_changed = true;
            } else if clean_position.is_none() {
                self.attach(&object, parent, column, sorting, false)?;
                following_changed = true;
            } else if storage.is_relation_dirty(&value)? || clean_position != position {
                self.attach(&object, parent, column, sorting, true)?;
                following_changed = true;
            } else if following_changed {
                let position = position.unwrap_or(0);
                if sorting > position {
                    self.attach(&object, parent, column, sorting, true)?;
                } else {
                    sorting = position;
                }
            }
            uids.push(object.uid().map(|uid| uid.to_string()).unwrap_or_default());
        }
        let value = if column.parent_key_field_name.is_none() {
            uids.join(",").into()
        } else {
            let mapper = DataMapper::new(self.extbase, None);
            Value::Int(mapper.count_objects(parent, name, &"".into())? as i64)
        };
        row.insert(column.column_name.as_str(), value);
        Ok(())
    }

    /// `attachObjectToParentObject()`, or `updateRelationOfObjectToParentObject()` where the
    /// relation exists.
    fn attach(
        &mut self,
        object: &Rc<DomainObject>,
        parent: &Rc<DomainObject>,
        column: &ColumnMap,
        sorting: i64,
        exists: bool,
    ) -> Result<()> {
        match column.type_of_relation {
            Relation::HasMany => {
                let mut row = Array::new();
                if let Some(key) = &column.parent_key_field_name {
                    let uid = localized_uid(parent)
                        .filter(|uid| *uid != 0)
                        .or_else(|| parent.uid());
                    row.insert(key.as_str(), uid);
                    if let Some(field) = &column.parent_table_field_name {
                        row.insert(field.as_str(), self.data_map(parent)?.table_name.as_str());
                    }
                    row = array_merge(&column.relation_table_match_fields, &row);
                }
                if let Some(field) = &column.child_sort_by_field_name {
                    row.insert(field.as_str(), sorting);
                }
                if row.is_empty() {
                    return Ok(());
                }
                self.update(object, row)
            }
            Relation::HasAndBelongsToMany => {
                let parent_uid = localized_uid(parent).filter(|_| !exists);
                let mut row = self.relation_row(object, parent, column);
                if let (Some(key), Some(uid)) = (&column.parent_key_field_name, parent_uid) {
                    row.insert(key.as_str(), uid);
                }
                if let Some(field) = &column.child_sort_by_field_name {
                    row.insert(field.as_str(), sorting);
                }
                let table = column.relation_table_name.as_deref().unwrap_or_default();
                if exists {
                    return storage::update_relation_row(self.extbase, table, row);
                }
                if self.extbase.services().tca().has(table)
                    && !column
                        .relation_table_match_fields
                        .contains_key(&"pid".into())
                {
                    row.insert("pid", self.storage_page(None)?);
                }
                storage::add_row(self.extbase, table, row, true).map(|_| ())
            }
            _ => Ok(()),
        }
    }

    /// The fields that identify a row of the relation table.
    fn relation_row(
        &self,
        object: &DomainObject,
        parent: &DomainObject,
        column: &ColumnMap,
    ) -> Array {
        let mut row = column.relation_table_match_fields.clone();
        if let Some(key) = &column.parent_key_field_name {
            row.insert(key.as_str(), parent.uid().unwrap_or(0));
        }
        if let Some(key) = &column.child_key_field_name {
            row.insert(key.as_str(), object.uid().unwrap_or(0));
        }
        row
    }

    /// `detachObjectFromParentObject()`.
    fn detach(
        &mut self,
        object: &Rc<DomainObject>,
        parent: &Rc<DomainObject>,
        column: &ColumnMap,
    ) -> Result<()> {
        match column.type_of_relation {
            Relation::HasMany => {
                let mut row = Array::new();
                if let Some(key) = &column.parent_key_field_name {
                    for field in column.relation_table_match_fields.keys() {
                        row.insert(field.clone(), "");
                    }
                    row.insert(key.as_str(), 0);
                    if let Some(field) = &column.parent_table_field_name {
                        row.insert(field.as_str(), "");
                    }
                }
                if let Some(field) = &column.child_sort_by_field_name {
                    row.insert(field.as_str(), 0);
                }
                if row.is_empty() {
                    return Ok(());
                }
                self.update(object, row)
            }
            Relation::HasAndBelongsToMany => {
                let table = column.relation_table_name.as_deref().unwrap_or_default();
                let row = self.relation_row(object, parent, column);
                storage::remove_row(self.extbase, table, &row)
            }
            _ => Ok(()),
        }
    }

    /// `insertObject()`.
    fn insert(&mut self, object: &Rc<DomainObject>, parent: Option<Parent>) -> Result<()> {
        if object.schema().is_a(ABSTRACT_VALUE_OBJECT)
            && let Some(uid) = storage::uid_of_value_object(self.extbase, object)?
        {
            object.set_property("uid", uid)?;
            return Ok(());
        }
        let data_map = self.data_map(object)?;
        let mut row = Array::new();
        let schema = object.schema().clone();
        for property in schema.domain_object_properties() {
            let Some(column) = data_map.column_map(property.name()) else {
                continue;
            };
            let value = object.get_property(property.name());
            if is_not_loaded(&value) {
                continue;
            }
            // Relations follow when the object has a uid.
            let value = match column.type_of_relation {
                Relation::HasOne => 0.into(),
                Relation::None if value.is_null() => continue,
                Relation::None => self.plain_value(&value, Some(column), property)?,
                _ if column.parent_key_field_name.is_none() => "".into(),
                _ => 0.into(),
            };
            row.insert(column.column_name.as_str(), value);
        }
        self.add_common_fields(object, &data_map, &mut row)?;
        if let Some(column) = &data_map.language_id_column_name
            && object.get_property("_languageUid").is_null()
        {
            row.insert(column.as_str(), 0);
            object.set_property("_languageUid", 0)?;
        }
        if let Some(column) = &data_map.translation_origin_column_name {
            row.insert(column.as_str(), 0);
        }
        if let Some(column) = &data_map.translation_origin_diff_source_name {
            row.insert(column.as_str(), "");
        }
        if let Some((parent, property)) = parent {
            let parent_map = self.data_map(parent)?;
            if let Some(column) = property.and_then(|property| parent_map.column_map(property)) {
                row = array_merge(&column.relation_table_match_fields, &row);
                if let Some(key) = &column.parent_key_field_name {
                    row.insert(key.as_str(), parent.uid().unwrap_or(0));
                }
            }
            let page = match self.storage_page(Some(object))? {
                0 => parent.pid().unwrap_or(0),
                page => page,
            };
            row.insert("pid", page);
        }
        let page = row
            .get(&"pid".into())
            .map_or(0, typo3_datahandler::php::int);
        let table = &data_map.table_name;
        let uid = storage::add_row(self.extbase, table, row, false)?;
        let mut identifier = uid.to_string();
        if let Some(localized) = localized_uid(object) {
            identifier = format!("{identifier}_{localized}");
        }
        object.set_property("uid", uid)?;
        object.set_pid(page)?;
        history::track(self.extbase, object, Action::Add)?;
        self.extbase.dispatch(|| EntityAddedToPersistenceEvent {
            object: object.clone(),
        })?;
        self.update_references(table, uid)?;
        let identifier = build_identifier(&identifier, &Default::default());
        let session = self.manager.session();
        session.borrow_mut().register(object, identifier);
        self.extbase
            .dispatch(|| EntityFinalizedAfterPersistenceEvent {
                object: object.clone(),
            })?;
        Ok(())
    }

    /// `updateObject()`.
    fn update(&mut self, object: &Rc<DomainObject>, mut row: Array) -> Result<()> {
        let data_map = self.data_map(object)?;
        self.add_common_fields(object, &data_map, &mut row)?;
        let mut uid = object.uid().unwrap_or(0);
        if let Some(column) = &data_map.language_id_column_name {
            let language = typo3_datahandler::php::int(&object.get_property("_languageUid"));
            row.insert(column.as_str(), language);
            uid = localized_uid(object).unwrap_or(uid);
        }
        storage::update_row(self.extbase, &data_map.table_name, uid, &row)?;
        history::track(self.extbase, object, Action::Modify)?;
        self.extbase.dispatch(|| EntityUpdatedInPersistenceEvent {
            object: object.clone(),
        })?;
        self.update_references(&data_map.table_name, uid)
    }

    /// `addCommonFieldsToRow()`.
    fn add_common_fields(
        &self,
        object: &DomainObject,
        data_map: &DataMap,
        row: &mut Array,
    ) -> Result<()> {
        self.add_dates(object, data_map, row);
        if let (Some(column), Some(record_type)) =
            (&data_map.record_type_column_name, &data_map.record_type)
        {
            row.insert(column.as_str(), record_type.as_str());
        }
        if object.is_new() && row.get(&"pid".into()).is_none_or(Value::is_null) {
            row.insert("pid", self.storage_page(Some(object))?);
        }
        Ok(())
    }

    /// `addCommonDateFieldsToRow()`.
    fn add_dates(&self, object: &DomainObject, data_map: &DataMap, row: &mut Array) {
        let now = self.extbase.services().exec_time();
        if let Some(column) = &data_map.creation_date_column_name
            && object.is_new()
        {
            row.insert(column.as_str(), now);
        }
        if let Some(column) = &data_map.modification_date_column_name {
            row.insert(column.as_str(), now);
        }
    }

    /// `removeEntity()` with the objects of its cascading relations.
    fn remove(&mut self, object: &Rc<DomainObject>) -> Result<()> {
        let data_map = self.data_map(object)?;
        let table = &data_map.table_name;
        let uid = object.uid().unwrap_or(0);
        if let Some(column) = &data_map.deleted_flag_column_name {
            let mut row = Array::new();
            row.insert(column.as_str(), 1);
            self.add_dates(object, &data_map, &mut row);
            storage::update_row(self.extbase, table, uid, &row)?;
        } else {
            let identifiers = [("uid", uid)].into_iter().collect();
            storage::remove_row(self.extbase, table, &identifiers)?;
        }
        history::track(self.extbase, object, Action::Delete)?;
        self.extbase
            .dispatch(|| EntityRemovedFromPersistenceEvent {
                object: object.clone(),
            })?;
        self.remove_related(object, &data_map)?;
        self.update_references(table, uid)
    }

    /// `removeRelatedObjects()`.
    fn remove_related(&mut self, object: &Rc<DomainObject>, data_map: &DataMap) -> Result<()> {
        let schema = object.schema().clone();
        for property in schema.domain_object_properties() {
            let Some(column) = data_map.column_map(property.name()) else {
                continue;
            };
            let value = object.get_property(property.name());
            if property.cascade() == Some("remove") {
                if column.type_of_relation == Relation::HasMany {
                    let Some(storage) = ObjectStorage::from_value(&value) else {
                        continue;
                    };
                    for related in storage.to_vec()? {
                        self.remove(&domain_object(&related)?)?;
                    }
                } else if let Some(related) = DomainObject::from_value(&value) {
                    self.remove(&related)?;
                }
            } else if data_map.deleted_flag_column_name.is_none()
                && column.type_of_relation == Relation::HasAndBelongsToMany
            {
                let mut identifiers = column.relation_table_match_fields.clone();
                if let Some(key) = &column.parent_key_field_name {
                    identifiers.insert(key.as_str(), object.uid().unwrap_or(0));
                }
                let table = column.relation_table_name.as_deref().unwrap_or_default();
                storage::remove_row(self.extbase, table, &identifiers)?;
            }
        }
        Ok(())
    }

    /// `determineStoragePageIdForNewRecord()`.
    fn storage_page(&self, object: Option<&DomainObject>) -> Result<i64> {
        let configuration = self.manager.framework_configuration(self.extbase)?;
        if let Some(object) = object {
            if let Some(pid) = object.pid() {
                return Ok(pid);
            }
            let class = object.schema().class_name();
            let page = array_path(&configuration, &["persistence", "classes", class])
                .map(|class| string_at(class, "newRecordStoragePid"))
                .filter(|page| !page.is_empty() && page != "0");
            if let Some(page) = page {
                return Ok(typo3_datahandler::php::int(&page.into()));
            }
        }
        let pages = super::storage_pages(&configuration);
        Ok(int_explode(",", &pages, false)
            .first()
            .copied()
            .unwrap_or(0))
    }

    /// `getPlainValue()` with the values of null for relations and dates.
    fn plain_value(
        &self,
        value: &Value,
        column: Option<&ColumnMap>,
        property: &Property,
    ) -> Result<Value> {
        if !value.is_null() {
            return DataMapper::new(self.extbase, None).plain_value(value, column);
        }
        let is_date = column.is_some_and(|column| column.column_type == "datetime");
        if is_date && feature(self.extbase, "extbase.consistentDateTimeHandling") {
            return Ok(date_value(self.extbase, None, column));
        }
        let class = property
            .primary_type()
            .and_then(|t| t.class_name.as_deref());
        let Some(class) = class else {
            return Ok(Value::Null);
        };
        if dates::is_date_class(self.extbase, class)
            && let Some(column) = column
        {
            if column.is_nullable && property.is_nullable() {
                return Ok(Value::Null);
            }
            let empty = dates::empty_format(column.date_time_storage_format.as_deref());
            return Ok(empty.map_or(Value::Int(0), Value::from));
        }
        let schema = self.extbase.class_schema(class);
        if schema.is_ok_and(|schema| schema.is_a(DOMAIN_OBJECT_INTERFACE)) {
            return Ok(0.into());
        }
        Ok(Value::Null)
    }
}
