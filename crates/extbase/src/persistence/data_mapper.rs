//! `Generic\Mapper\DataMapper`: creates domain objects from rows and loads their relations.

use std::rc::{Rc, Weak};

use typo3_datahandler::php::{empty, int, int_explode, string};
use typo3_datahandler::relation::parse_order_by_raw;
use typo3_page::{FallbackEntry, LanguageAspect, OverlayType};
use typo3_php::{Array, Value};

use super::dates::{self, date_of};
use super::session::build_identifier;
use super::{
    ColumnMap, Constraint, DataMap, LazyLoadingProxy, OBJECT_STORAGE, ObjectStorage, Operand,
    Query, QueryResult, Relation, RelationLoader, SortDirection, Source, feature,
};
use crate::domain::{COUNTRY, Country};
use crate::domain_object::{DOMAIN_OBJECT_INTERFACE, DomainObject};
use crate::reflection::{Builtin, Property, Visibility, value_name};
use crate::{Error, Extbase, Result, ValueClass};

const NAMESPACE: &str = "TYPO3\\CMS\\Extbase\\Persistence\\Generic\\";

/// Maps rows in the language of a query; the relations of the objects follow that query.
#[derive(Clone)]
pub struct DataMapper {
    extbase: Weak<Extbase>,
    query: Option<Rc<Query>>,
}

/// `fetchRelated()`.
enum Related {
    /// A `LoadingStrategyInterface`.
    Lazy(Value),
    None,
    Empty,
    Result(QueryResult),
}

impl DataMapper {
    pub fn new(extbase: &Rc<Extbase>, query: Option<Rc<Query>>) -> Self {
        Self {
            extbase: Rc::downgrade(extbase),
            query,
        }
    }

    fn extbase(&self) -> Result<Rc<Extbase>> {
        super::upgrade(&self.extbase)
    }

    fn data_map(&self, class: &str) -> Result<Rc<DataMap>> {
        let extbase = self.extbase()?;
        extbase.persistence_manager().data_map(&extbase, class)
    }

    fn column(&self, object: &DomainObject, property: &str) -> Result<ColumnMap> {
        let class = object.schema().class_name();
        let data_map = self.data_map(class)?;
        data_map.column_map(property).cloned().ok_or_else(|| {
            Error::unsupported(format!(
                "the relation {class}::${property} without TCA column"
            ))
        })
    }

    /// `getEffectiveLanguageAspect()`.
    fn language_aspect(&self) -> LanguageAspect {
        self.query
            .as_ref()
            .map(|query| query.settings.language_aspect.clone())
            .unwrap_or_default()
    }

    /// `map()`.
    pub fn map(&self, class: &str, rows: &[Array]) -> Result<Vec<Rc<DomainObject>>> {
        rows.iter()
            .map(|row| self.map_row(&self.target_type(class, row)?, row))
            .collect()
    }

    /// `getTargetType()`: the subclass for the record type of the row.
    pub fn target_type(&self, class: &str, row: &Array) -> Result<String> {
        let data_map = self.data_map(class)?;
        if let Some(column) = &data_map.record_type_column_name {
            let record_type = row
                .get(&column.as_str().into())
                .map(string)
                .unwrap_or_default();
            for subclass in &data_map.subclasses {
                let subtype = self.data_map(subclass)?.record_type.clone();
                if subtype.unwrap_or_default() == record_type {
                    return Ok(subclass.clone());
                }
            }
        }
        Ok(class.to_owned())
    }

    /// `mapSingleRow()`.
    fn map_row(&self, class: &str, row: &Array) -> Result<Rc<DomainObject>> {
        let extbase = self.extbase()?;
        let manager = extbase.persistence_manager();
        let mut identifier = row.get(&"uid".into()).map(string).unwrap_or_default();
        if let Some(localized) = row.get(&"_LOCALIZED_UID".into()).filter(|v| !v.is_null()) {
            identifier.push('_');
            identifier.push_str(&string(localized));
        }
        let identifier = build_identifier(&identifier, &self.language_aspect());
        if let Some(object) = manager.session().borrow().object(&identifier, class) {
            return Ok(object);
        }
        let object = create_empty_object(&extbase, class)?;
        manager.session().borrow_mut().register(&object, identifier);
        self.thaw(&extbase, &object, row)?;
        extbase.dispatch(|| crate::event::AfterObjectThawedEvent {
            object: object.clone(),
            record: row.clone(),
        })?;
        object.memorize_clean_state(None);
        Ok(object)
    }

    /// `thawProperties()`.
    fn thaw(&self, extbase: &Extbase, object: &Rc<DomainObject>, row: &Array) -> Result<()> {
        let field = |name: &str| row.get(&name.into()).filter(|value| !value.is_null());
        let class = object.schema().class_name();
        let data_map = self.data_map(class)?;
        let uid = field("uid").map_or(0, int);
        object.set_property("uid", uid)?;
        object.set_property("pid", field("pid").map_or(0, int))?;
        object.set_property("_localizedUid", uid)?;
        object.set_property("_versionedUid", uid)?;
        if let Some(column) = &data_map.language_id_column_name {
            object.set_property("_languageUid", field(column).map_or(0, int))?;
            if let Some(localized) = field("_LOCALIZED_UID") {
                object.set_property("_localizedUid", int(localized))?;
            }
        }
        let schema = object.schema().clone();
        for property in schema.domain_object_properties() {
            let name = property.name();
            let Some(column) = data_map.column_map(name) else {
                continue;
            };
            let Some(value) = field(&column.column_name) else {
                continue;
            };
            let value = self.thaw_property(extbase, object, property, column, value)?;
            if !value.is_null() || property.is_nullable() {
                object.set_property(name, value)?;
            }
        }
        Ok(())
    }

    fn thaw_property(
        &self,
        extbase: &Extbase,
        parent: &Rc<DomainObject>,
        property: &Property,
        column: &ColumnMap,
        value: &Value,
    ) -> Result<Value> {
        let types = property.non_proxy_types();
        let [property_type] = types.as_slice() else {
            let (reason, advice, code) = if types.is_empty() {
                (
                    "",
                    ". The type of a class property is usually defined via property types or php \
                     doc blocks. Make sure the property has a property type or valid @var tag set \
                     which defines the type.",
                    1579965021,
                )
            } else {
                (
                    " because the property is defined as union or intersection type",
                    ". Make sure to use only a single type.",
                    1660215701,
                )
            };
            return Err(Error::new(
                format!("{NAMESPACE}Mapper\\Exception\\UnknownPropertyTypeException"),
                code,
                format!(
                    "The type of property {}::{} could not be identified{reason}, therefore the \
                     desired value ({}) cannot be mapped onto it{advice}",
                    parent.schema().class_name(),
                    property.name(),
                    var_export(value),
                ),
            ));
        };
        Ok(match (property_type.builtin, &property_type.class_name) {
            (Builtin::Int, _) => int(value).into(),
            (Builtin::Bool, _) => value.to_bool().into(),
            (Builtin::Float, _) => typo3_datahandler::php::float(value).into(),
            (Builtin::String, _) => typo3_datahandler::php::bytes(value).into(),
            (Builtin::Object, Some(class)) => {
                self.thaw_object(extbase, parent, property, column, value, class)?
            }
            _ => Value::Null,
        })
    }

    /// `thawObjectProperty()`.
    fn thaw_object(
        &self,
        extbase: &Extbase,
        parent: &Rc<DomainObject>,
        property: &Property,
        column: &ColumnMap,
        value: &Value,
        class: &str,
    ) -> Result<Value> {
        let registry = extbase.registry();
        if let Some(enumeration) = registry.enumeration(class) {
            return enumeration.case_of(value, property.is_nullable());
        }
        if class == OBJECT_STORAGE {
            let related = self.fetch_related(parent, property.name(), value, true)?;
            return self.property_value(parent, property.name(), related);
        }
        if dates::is_date_class(extbase, class) {
            let consistent = feature(extbase, "extbase.consistentDateTimeHandling");
            let timezone = extbase.services().timezone();
            let date = dates::from_database(value, column, consistent, timezone)?;
            return Ok(date.map_or(Value::Null, |date| dates::create_date(extbase, class, date)));
        }
        if class == COUNTRY {
            return Ok(
                Country::by_alpha2_iso_code(&string(value)).map_or(Value::Null, Value::object)
            );
        }
        if let Some(ValueClass::CoreType(constructor)) = registry.value_class(class) {
            return constructor(value);
        }
        self.map_object(extbase, parent, property.name(), value, class)
    }

    /// `mapObjectToClassProperty()`.
    fn map_object(
        &self,
        extbase: &Extbase,
        parent: &Rc<DomainObject>,
        property: &str,
        value: &Value,
        class: &str,
    ) -> Result<Value> {
        if self
            .column(parent, property)?
            .parent_key_field_name
            .is_none()
        {
            if empty(Some(value)) {
                return Ok(Value::Null);
            }
            let identifier = build_identifier(&string(value), &self.language_aspect());
            let session = extbase.persistence_manager().session();
            if let Some(object) = session.borrow().object(&identifier, class) {
                return Ok(object.to_value());
            }
        }
        let related = self.fetch_related(parent, property, value, true)?;
        self.property_value(parent, property, related)
    }

    /// `fetchRelated()`.
    fn fetch_related(
        &self,
        parent: &Rc<DomainObject>,
        property: &str,
        value: &Value,
        enable_lazy_loading: bool,
    ) -> Result<Related> {
        let definition = parent.schema().get_property(property)?;
        if enable_lazy_loading && definition.is_lazy() {
            let loader = Rc::new(self.clone());
            return Ok(if definition.is_object_storage_type() {
                let storage = ObjectStorage::lazy(parent.clone(), property, value.clone(), loader);
                Related::Lazy(storage.to_value())
            } else if empty(Some(value)) {
                Related::None
            } else {
                let proxy = LazyLoadingProxy::new(parent.clone(), property, value.clone(), loader);
                Related::Lazy(proxy.to_value())
            });
        }
        if value.as_str() == Some("") {
            let to_one = self.column(parent, property)?.type_of_relation == Relation::HasOne;
            return Ok(if to_one {
                Related::None
            } else {
                Related::Empty
            });
        }
        let query = self.prepared_query(parent, property, value)?;
        Ok(Related::Result(query.execute()?))
    }

    /// `mapResultToPropertyValue()`.
    fn property_value(
        &self,
        parent: &DomainObject,
        property: &str,
        related: Related,
    ) -> Result<Value> {
        let definition = parent.schema().get_property(property)?;
        let property_type = definition.primary_type().ok_or_else(|| {
            Error::new(
                "TYPO3\\CMS\\Extbase\\Reflection\\ClassSchema\\Exception\\NoPropertyTypesException",
                1660215701,
                format!("Property {property} has no types"),
            )
        })?;
        let class = property_type.class_name.as_deref().unwrap_or_default();
        let is_storage = class == OBJECT_STORAGE;
        if let Related::Lazy(value) = related {
            return Ok(value);
        }
        if is_storage || property_type.builtin == Builtin::Array {
            let objects = match related {
                Related::Result(result) => result.to_vec()?,
                _ => Vec::new(),
            };
            let objects = objects.iter().map(|object| object.to_value());
            if !is_storage {
                return Ok(objects.collect::<Array>().into());
            }
            let storage = ObjectStorage::new();
            for object in objects {
                storage.attach(&object, Value::Null)?;
            }
            storage.memorize_clean_state();
            return Ok(storage.to_value());
        }
        Ok(match related {
            Related::Result(result) if class.contains(['_', '\\']) => result
                .first()?
                .map_or(Value::Null, |object| object.to_value()),
            _ => Value::Null,
        })
    }

    /// `getPreparedQuery()`: the query for the objects of a relation.
    fn prepared_query(
        &self,
        parent: &Rc<DomainObject>,
        property: &str,
        value: &Value,
    ) -> Result<Query> {
        let extbase = self.extbase()?;
        let data_map = self.data_map(parent.schema().class_name())?;
        let column = self.column(parent, property)?;
        let class = parent.schema().child_type(property)?;
        let mut query = extbase
            .persistence_manager()
            .create_query_for_type(&class)?;
        query.has_parent = self.query.is_some();
        query.settings.respect_storage_page = false;
        query.settings.respect_sys_language = false;
        let mut aspect = query.settings.language_aspect.clone();
        let mut language = aspect.content_id();
        if let Some(parent_query) = &self.query {
            aspect = parent_query.settings.language_aspect.clone();
            language = aspect.content_id();
            if data_map.language_id_column_name.is_some()
                && !parent_query.settings.respect_sys_language
            {
                // A parent outside the requested languages passes on its own one.
                let own = int(&parent.get_property("_languageUid"));
                let in_chain = aspect
                    .fallback_chain
                    .contains(&FallbackEntry::Language(own));
                if own != -1 && own != language && !in_chain {
                    language = own;
                }
            }
        }
        query.settings.language_aspect = LanguageAspect {
            id: language,
            content_id: Some(language),
            // Relations are stored with the uids of the default language.
            overlay_type: match aspect.overlay_type {
                OverlayType::Off => OverlayType::Mixed,
                overlay_type => overlay_type,
            },
            fallback_chain: aspect.fallback_chain,
        };
        match column.type_of_relation {
            Relation::HasMany => {
                if let Some(orderings) = orderings(&column) {
                    query = query.set_orderings(orderings);
                }
            }
            Relation::HasAndBelongsToMany => {
                query = query.set_source(Source::Join {
                    table: column.relation_table_name.clone().unwrap_or_default(),
                    property: column.child_key_field_name.clone().unwrap_or_default(),
                    class,
                    class_table: column.child_table_name.clone().unwrap_or_default(),
                });
                if let Some(field) = &column.child_sort_by_field_name {
                    query = query.set_orderings([(field.as_str(), SortDirection::Ascending)]);
                }
            }
            _ => {}
        }
        let constraint = relation_constraint(&query, parent, &data_map, &column, value)?;
        Ok(query.matching(constraint))
    }

    /// `countRelated()`.
    pub(super) fn count_objects(
        &self,
        parent: &Rc<DomainObject>,
        property: &str,
        value: &Value,
    ) -> Result<usize> {
        self.prepared_query(parent, property, value)?.count()
    }

    /// `getPlainValue()`: an integer or string for the database.
    pub fn plain_value(&self, input: &Value, column: Option<&ColumnMap>) -> Result<Value> {
        let extbase = self.extbase()?;
        let date = date_of(input);
        let is_date_column = column.is_some_and(|column| column.column_type == "datetime");
        if feature(&extbase, "extbase.consistentDateTimeHandling")
            && (date.is_some() || input.is_null() && is_date_column)
        {
            let value = date_value(&extbase, date, column);
            return Ok(if value.is_null() {
                "NULL".into()
            } else {
                value
            });
        }
        let object = match input {
            Value::Null => return Ok("NULL".into()),
            Value::Bool(value) => return Ok(i64::from(*value).into()),
            Value::Int(_) | Value::String(_) => return Ok(input.clone()),
            Value::Float(_) => return Ok(string(input).into()),
            Value::Array(values) => return self.plain_list(values.values(), column),
            Value::Object(object) => object,
        };
        if object.instance_of("BackedEnum") {
            return Ok(object.property("value").unwrap_or(Value::Null));
        }
        if let Some(proxy) = LazyLoadingProxy::from_value(input) {
            return self.plain_value(&proxy.load_real_instance()?, column);
        }
        if let Some(date) = date {
            return Ok(dates::to_legacy_value(date, column));
        }
        let any = object.as_any();
        if let Some(country) = any.and_then(|any| any.downcast_ref::<Country>()) {
            return Ok(country.alpha2_iso_code().into());
        }
        if let Some(object) = DomainObject::from_value(input) {
            return Ok(object.uid().unwrap_or(0).into());
        }
        if let Some(storage) = ObjectStorage::from_value(input) {
            return self.plain_list(storage.to_vec()?.iter(), column);
        }
        if let Some(result) = QueryResult::from_value(input) {
            let objects = result.to_vec()?;
            let values: Vec<Value> = objects.iter().map(|object| object.to_value()).collect();
            return self.plain_list(values.iter(), column);
        }
        if let Some(values) = object.iterate() {
            return self.plain_list(values.iter().map(|(_, value)| value), column);
        }
        object.to_php_string().map(Value::from).ok_or_else(|| {
            Error::new(
                format!("{NAMESPACE}Exception\\UnexpectedTypeException"),
                1274799934,
                format!(
                    "An object of class \"{}\" could not be converted to a plain value.",
                    object.class_name()
                ),
            )
        })
    }

    fn plain_list<'v>(
        &self,
        values: impl Iterator<Item = &'v Value>,
        column: Option<&ColumnMap>,
    ) -> Result<Value> {
        let mut plain = Vec::new();
        for value in values {
            plain.push(string(&self.plain_value(value, column)?));
        }
        Ok(plain.join(",").into())
    }
}

/// `QueryHelper::transformDateTimeToDatabaseValue()` for a column.
pub(super) fn date_value(
    extbase: &Extbase,
    date: Option<typo3_php::datetime::DateTime>,
    column: Option<&ColumnMap>,
) -> Value {
    dates::to_database(
        date,
        column.is_some_and(|column| column.is_nullable),
        column
            .and_then(|column| column.date_time_format.as_deref())
            .unwrap_or("datetime"),
        column.and_then(|column| column.date_time_storage_format.as_deref()),
        extbase.services().timezone(),
    )
}

/// `createEmptyObject()`: without constructor, but with `initializeObject()`.
fn create_empty_object(extbase: &Extbase, class: &str) -> Result<Rc<DomainObject>> {
    if !extbase.class_schema(class)?.is_a(DOMAIN_OBJECT_INTERFACE) {
        return Err(Error::new(
            format!("{NAMESPACE}Exception\\InvalidClassException"),
            1234386924,
            format!(
                "Cannot create empty instance of the class \"{class}\" because it does not \
                 implement the TYPO3\\CMS\\Extbase\\DomainObject\\DomainObjectInterface."
            ),
        ));
    }
    let object = extbase.instantiate(class)?;
    let initialize = object.schema().get_method("initializeObject");
    if initialize.is_ok_and(|method| method.visibility() == Visibility::Public) {
        object.call("initializeObject", Vec::new())?;
    }
    Ok(object)
}

/// `getOrderingsForColumnMap()`.
fn orderings(column: &ColumnMap) -> Option<Vec<(Operand, SortDirection)>> {
    if let Some(field) = &column.child_sort_by_field_name {
        return Some(vec![(field.as_str().into(), SortDirection::Ascending)]);
    }
    let sortings = parse_order_by_raw(column.child_table_default_sortings.as_deref()?);
    let orderings: Vec<_> = sortings
        .into_iter()
        .map(|(field, direction)| {
            let direction = match direction.as_deref() {
                Some("DESC") => SortDirection::Descending,
                _ => SortDirection::Ascending,
            };
            (field.as_str().into(), direction)
        })
        .collect();
    (!orderings.is_empty()).then_some(orderings)
}

/// `getConstraint()` in the live workspace.
fn relation_constraint(
    query: &Query,
    parent: &DomainObject,
    data_map: &DataMap,
    column: &ColumnMap,
    value: &Value,
) -> Result<Constraint> {
    let mut constraints = Vec::new();
    if let Some(key) = &column.parent_key_field_name {
        // Relation tables point to the version of the parent.
        let versioned = match parent.get_property("_versionedUid") {
            Value::Int(uid @ 1..) if Some(uid) != parent.uid() => Some(uid),
            _ => None,
        };
        let operand = versioned
            .filter(|_| column.type_of_relation == Relation::HasAndBelongsToMany)
            .map_or_else(|| parent.to_value(), Value::Int);
        constraints.push(query.equals(key, operand)?);
        if let Some(field) = &column.parent_table_field_name {
            constraints.push(query.equals(field, data_map.table_name.as_str())?);
        }
    } else {
        let uids = int_explode(",", &string(value), false);
        constraints.push(query.is_in("uid", uids.into_iter().map(Value::Int).collect())?);
    }
    for (field, value) in column.relation_table_match_fields.iter() {
        constraints.push(query.equals(&string(&field.to_value()), value.clone())?);
    }
    match constraints.len() {
        1 => Ok(constraints.remove(0)),
        _ => query.logical_and(constraints),
    }
}

/// `var_export()` of a database value.
fn var_export(value: &Value) -> String {
    match value {
        Value::String(_) => {
            let escaped = string(value).replace('\\', "\\\\").replace('\'', "\\'");
            format!("'{escaped}'")
        }
        Value::Null => "NULL".into(),
        Value::Bool(value) => value.to_string(),
        Value::Float(value) => typo3_php::php::float_repr(*value),
        Value::Int(value) => value.to_string(),
        value => value_name(value),
    }
}

impl RelationLoader for DataMapper {
    fn fetch_related(
        &self,
        parent: &Rc<DomainObject>,
        property: &str,
        field_value: &Value,
    ) -> Result<Vec<Value>> {
        match self.fetch_related(parent, property, field_value, false)? {
            Related::Result(result) => Ok(result.to_vec()?.iter().map(|o| o.to_value()).collect()),
            _ => Ok(Vec::new()),
        }
    }

    fn load_property_value(
        &self,
        parent: &Rc<DomainObject>,
        property: &str,
        field_value: &Value,
    ) -> Result<Value> {
        let related = self.fetch_related(parent, property, field_value, false)?;
        self.property_value(parent, property, related)
    }

    fn count_related(
        &self,
        parent: &Rc<DomainObject>,
        property: &str,
        field_value: &Value,
    ) -> Result<Option<usize>> {
        if self.column(parent, property)?.type_of_relation != Relation::HasMany {
            return Ok(None);
        }
        self.count_objects(parent, property, field_value).map(Some)
    }
}
