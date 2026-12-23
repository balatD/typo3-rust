//! The Record API of `core/Classes/Domain`: `RecordFactory::createResolvedRecordFromDatabaseRow()`,
//! `Record`, `RawRecord` and `ComputedProperties`, as `typo3-php` objects for Fluid. Field
//! values are transformed (`RecordFieldTransformer`) when they are read; file fields resolve to
//! file references, relations (select with a foreign table, group, inline, category) to
//! records of the live workspace; folders, flex forms and countries are not ported and
//! fail when read.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use indexmap::IndexMap;
use typo3_backend_utility::{Field, TcaSchema};
use typo3_fluid_typo3::date::PhpDateTime;
use typo3_fluid_typo3::link::TypolinkParameter;
use typo3_php::{Array, Error as PhpError, Key, Object, Value};

use crate::Error;
use crate::services::Services;

const RECORD_CLASS: &str = "TYPO3\\CMS\\Core\\Domain\\Record";
const PAGE_CLASS: &str = "TYPO3\\CMS\\Core\\Domain\\Page";
const RAW_RECORD_CLASS: &str = "TYPO3\\CMS\\Core\\Domain\\RawRecord";
const RECORD_INTERFACE: &str = "TYPO3\\CMS\\Core\\Domain\\RecordInterface";
const COMPUTED_CLASS: &str = "TYPO3\\CMS\\Core\\Domain\\Record\\ComputedProperties";

/// The schemata of the tables records are created for, cached per request.
#[derive(Default)]
pub(crate) struct Schemata {
    schemata: RefCell<HashMap<String, Option<Rc<TcaSchema>>>>,
    sub_schemata: RefCell<HashMap<String, Option<Rc<TcaSchema>>>>,
}

impl Schemata {
    pub(crate) fn get(&self, services: &Services, table: &str) -> Option<Rc<TcaSchema>> {
        if let Some(schema) = self.schemata.borrow().get(table) {
            return schema.clone();
        }
        let schema = TcaSchema::get(&services.tca, table).map(Rc::new);
        self.schemata
            .borrow_mut()
            .insert(table.to_string(), schema.clone());
        schema
    }

    fn sub_schema(&self, schema: &TcaSchema, record_type: &str) -> Option<Rc<TcaSchema>> {
        let key = format!("{}.{record_type}", schema.table());
        if let Some(sub) = self.sub_schemata.borrow().get(&key) {
            return sub.clone();
        }
        let sub = schema.sub_schema(record_type).map(Rc::new);
        self.sub_schemata.borrow_mut().insert(key, sub.clone());
        sub
    }
}

/// `ComputedProperties`.
#[derive(Debug, Clone)]
pub(crate) struct Computed {
    versioned_uid: Option<i64>,
    localized_uid: Option<i64>,
    requested_overlay_language_id: Option<i64>,
    translation_source: Value,
}

impl Computed {
    fn to_array(&self) -> Array {
        let int = |value: Option<i64>| value.map_or(Value::Null, Value::Int);
        let mut array = Array::new();
        array.insert("versionedUid", int(self.versioned_uid));
        array.insert("localizedUid", int(self.localized_uid));
        array.insert(
            "requestedOverlayLanguageId",
            int(self.requested_overlay_language_id),
        );
        array.insert("translationSource", self.translation_source.clone());
        array
    }
}

impl Object for Computed {
    fn class_name(&self) -> &str {
        COMPUTED_CLASS
    }

    fn has_method(&self, name: &str) -> bool {
        matches!(
            name.to_ascii_lowercase().as_str(),
            "getversioneduid"
                | "getlocalizeduid"
                | "getrequestedoverlaylanguageid"
                | "gettranslationsource"
                | "toarray"
        )
    }

    fn call_method(&self, name: &str, _arguments: Vec<Value>) -> Result<Value, PhpError> {
        let int = |value: Option<i64>| value.map_or(Value::Null, Value::Int);
        Ok(match name.to_ascii_lowercase().as_str() {
            "getversioneduid" => int(self.versioned_uid),
            "getlocalizeduid" => int(self.localized_uid),
            "getrequestedoverlaylanguageid" => int(self.requested_overlay_language_id),
            "gettranslationsource" => self.translation_source.clone(),
            _ => Value::Array(self.to_array()),
        })
    }
}

/// `RawRecord`.
#[derive(Debug, Clone)]
pub(crate) struct RawRecord {
    uid: i64,
    pid: i64,
    properties: Array,
    computed: Rc<Computed>,
    full_type: String,
    main_type: String,
    record_type: Option<String>,
}

impl RawRecord {
    /// `toArray($includeComputedProperties)`.
    pub(crate) fn to_array(&self, include_computed: bool) -> Array {
        let mut array = Array::new();
        array.insert("uid", Value::Int(self.uid));
        array.insert("pid", Value::Int(self.pid));
        for (key, value) in self.properties.iter() {
            if array.get(key).is_none() {
                array.insert(key.clone(), value.clone());
            }
        }
        if include_computed && array.get(&Key::from("_computed")).is_none() {
            array.insert("_computed", Value::Array(self.computed.to_array()));
        }
        array
    }

    fn has(&self, id: &str) -> bool {
        self.properties.get(&Key::from(id)).is_some()
    }

    fn get(&self, id: &str) -> Result<Value, PhpError> {
        match self.properties.get(&Key::from(id)) {
            Some(value) => Ok(value.clone()),
            None => Err(property_not_found(id)),
        }
    }
}

fn property_not_found(id: &str) -> PhpError {
    PhpError::new(
        "TYPO3\\CMS\\Core\\Domain\\Exception\\RecordPropertyNotFoundException",
        format!("Record property \"{id}\" is not available."),
    )
}

impl Object for RawRecord {
    fn class_name(&self) -> &str {
        RAW_RECORD_CLASS
    }

    fn instance_of(&self, class: &str) -> bool {
        class.eq_ignore_ascii_case(RAW_RECORD_CLASS) || class.eq_ignore_ascii_case(RECORD_INTERFACE)
    }

    fn has_method(&self, name: &str) -> bool {
        matches!(
            name.to_ascii_lowercase().as_str(),
            "getuid"
                | "getpid"
                | "getfulltype"
                | "getrecordtype"
                | "getmaintype"
                | "toarray"
                | "has"
                | "get"
                | "getcomputedproperties"
                | "getrawrecord"
        )
    }

    fn call_method(&self, name: &str, arguments: Vec<Value>) -> Result<Value, PhpError> {
        let argument = |index: usize| arguments.get(index).cloned().unwrap_or(Value::Null);
        Ok(match name.to_ascii_lowercase().as_str() {
            "getuid" => Value::Int(self.uid),
            "getpid" => Value::Int(self.pid),
            "getfulltype" => Value::from(self.full_type.as_str()),
            "getrecordtype" => self.record_type.as_deref().map_or(Value::Null, Value::from),
            "getmaintype" => Value::from(self.main_type.as_str()),
            "toarray" => Value::Array(self.to_array(argument(0).to_bool())),
            "has" => Value::Bool(self.has(&string(&argument(0)))),
            "get" => self.get(&string(&argument(0)))?,
            "getcomputedproperties" => Value::Object(self.computed.clone()),
            _ => Value::object(self.clone()),
        })
    }

    fn is_array_access(&self) -> bool {
        false
    }
}

fn string(value: &Value) -> String {
    match value {
        Value::String(s) => String::from_utf8_lossy(s).into_owned(),
        other => crate::bridge::php_string(other),
    }
}

/// A property of a record: a value, or a field whose transformation runs when it is read.
#[derive(Clone)]
enum Property {
    Value(Value),
    Lazy(Rc<Field>),
}

/// `Record` (`Page` for pages).
pub(crate) struct RecordObject {
    raw: Rc<RawRecord>,
    properties: RefCell<IndexMap<String, Property>>,
    language_id: Option<i64>,
    /// FAL of the request, for file fields.
    files: Option<Rc<crate::fal::FrontendFal>>,
    /// The services of the request, for relations.
    services: Rc<Services>,
}

impl RecordObject {
    pub(crate) fn raw(&self) -> &RawRecord {
        &self.raw
    }

    /// `has()`.
    pub(crate) fn has(&self, id: &str) -> bool {
        self.properties.borrow().contains_key(id)
            || id == "uid"
            || id == "pid"
            || (self.raw.record_type.is_none() && self.raw.has(id))
            || self.special_property(id).is_some()
    }

    /// The special properties of `Page`.
    fn special_property(&self, id: &str) -> Option<Value> {
        if self.raw.main_type != "pages" {
            return None;
        }
        let computed = &self.raw.computed;
        match id {
            "_LOCALIZED_UID" => computed.localized_uid.map(Value::Int),
            "_REQUESTED_OVERLAY_LANGUAGE" => computed.requested_overlay_language_id.map(Value::Int),
            "_ORIG_uid" => computed.versioned_uid.map(Value::Int),
            "_TRANSLATION_SOURCE" => {
                Some(computed.translation_source.clone()).filter(|source| !source.is_null())
            }
            "_language"
            | "_MP_PARAM"
            | "_ORIG_pid"
            | "_SHORTCUT_ORIGINAL_PAGE_UID"
            | "_MOUNT_POINT_ORIGINAL_PAGE_PID" => self
                .raw
                .properties
                .get(&Key::from(id))
                .filter(|value| !value.is_null())
                .cloned(),
            _ => None,
        }
    }

    /// `get()`.
    pub(crate) fn get(&self, id: &str) -> Result<Value, PhpError> {
        let property = self.properties.borrow().get(id).cloned();
        if let Some(property) = property {
            return match property {
                Property::Value(value) => Ok(value),
                Property::Lazy(field) => {
                    let value = transform_lazy(&field, &self.raw, self.files.as_ref(), &self.services)
                        .map_err(|error| {
                            if error.class == typo3_fluid_typo3::UNSUPPORTED {
                                return error;
                            }
                            PhpError::new("TYPO3\\CMS\\Core\\Domain\\Exception\\RecordPropertyException", format!(
                                "An exception occurred while instantiating record property \"{id}\": {}",
                                error.message
                            ))
                        })?;
                    self.properties
                        .borrow_mut()
                        .insert(id.to_string(), Property::Value(value.clone()));
                    Ok(value)
                }
            };
        }
        if id == "uid" || id == "pid" {
            return self.raw.get(id);
        }
        if self.raw.record_type.is_none() && self.raw.has(id) {
            return self.raw.get(id);
        }
        self.special_property(id)
            .ok_or_else(|| property_not_found(id))
    }

    /// `toArray()` without system properties.
    fn to_array(&self) -> Result<Array, PhpError> {
        let mut array = Array::new();
        array.insert("uid", Value::Int(self.raw.uid));
        array.insert("pid", Value::Int(self.raw.pid));
        let keys: Vec<String> = self.properties.borrow().keys().cloned().collect();
        for key in keys {
            let value = self.get(&key)?;
            if array.get(&Key::from(key.as_str())).is_none() {
                array.insert(key.as_str(), value);
            }
        }
        Ok(array)
    }
}

/// The transformation of fields whose values are objects: file fields
/// (`LazyFileReferenceCollection`, or a `FileReference` for single files); the others are not
/// ported yet.
fn transform_lazy(
    field: &Field,
    raw: &RawRecord,
    files: Option<&Rc<crate::fal::FrontendFal>>,
    services: &Rc<Services>,
) -> Result<Value, PhpError> {
    let unsupported = || {
        PhpError::new(
            typo3_fluid_typo3::UNSUPPORTED,
            format!(
                "the Record API value of the field \"{}\" (type {})",
                field.name,
                field.kind()
            ),
        )
    };
    let to_php = |error: Error| match error {
        Error::Unsupported(what) => PhpError::new(typo3_fluid_typo3::UNSUPPORTED, what),
        other => PhpError::new("Exception", other.to_string()),
    };
    let uid = match raw.computed.localized_uid {
        Some(localized) if localized > 0 => localized,
        _ => raw.uid,
    };
    let relationship = field.config("relationship").map(string).unwrap_or_default();
    let has_one =
        field.config("MM").is_none() && (relationship == "oneToOne" || relationship == "manyToOne");
    let field_value = raw
        .properties
        .get(&Key::from(field.name.as_str()))
        .cloned()
        .unwrap_or(Value::Null);
    if matches!(
        field.kind().as_str(),
        "group" | "inline" | "category" | "select"
    ) {
        let rows = crate::relation::resolve(services, &raw.main_type, field, uid, &field_value)
            .map_err(to_php)?;
        let mut records = Vec::new();
        for (table, row) in rows {
            let row = crate::fal::from_record(&row);
            let record =
                create_resolved_record(services, &table, row, files.cloned()).map_err(to_php)?;
            records.push(Value::Object(record));
        }
        if has_one {
            return Ok(records.into_iter().next().unwrap_or(Value::Null));
        }
        return Ok(Value::object(LazyRecordCollection {
            field_value,
            items: records.into_iter().collect(),
        }));
    }
    if field.kind() == "link" {
        let nullable = field.config("nullable").is_some_and(Value::to_bool);
        if field_value.is_null() && nullable {
            return Ok(Value::Null);
        }
        return Ok(Value::object(TypolinkParameter::new(
            crate::typolink::decode(&string(&field_value)),
        )));
    }
    if field.kind() == "datetime" {
        return date_time(field, &field_value, services).map_err(to_php);
    }
    if field.kind() != "file" {
        return Err(unsupported());
    }
    let Some(files) = files else {
        return Err(unsupported());
    };
    let references = files
        .resolve_file_references(&raw.main_type, &field.name, &field.configuration, uid)
        .map_err(to_php)?;
    let provider: Rc<dyn typo3_fluid_typo3::resource::FalProvider> = files.clone();
    if has_one {
        let Some(reference) = references.into_iter().next() else {
            return Ok(Value::Null);
        };
        // `new FileReference($fileReference->getProperties())`
        let fal = files.get();
        let properties = reference
            .properties(&fal)
            .map_err(typo3_fluid_typo3::resource::php_error)?;
        let reference = typo3_resource::FileReference::new(&fal, properties)
            .map_err(typo3_fluid_typo3::resource::php_error)?;
        return Ok(typo3_fluid_typo3::resource::value(
            typo3_fluid_typo3::resource::Resource::Reference(Rc::new(reference)),
            provider,
        ));
    }
    let items = references
        .into_iter()
        .map(|reference| {
            typo3_fluid_typo3::resource::value(
                typo3_fluid_typo3::resource::Resource::Reference(reference),
                provider.clone(),
            )
        })
        .collect();
    Ok(Value::object(LazyFileReferenceCollection {
        field_value,
        items,
    }))
}

/// `DateTimeFactory::createFromDatabaseValue()` with the format and nullability of
/// `DateTimeFieldType`.
fn date_time(field: &Field, value: &Value, services: &Services) -> Result<Value, Error> {
    let config = |name: &str| field.config(name).map(string);
    let storage = config("dbType").filter(|t| matches!(t.as_str(), "date" | "datetime" | "time"));
    let format = config("format").unwrap_or_default();
    let format = match (format.as_str(), storage.as_deref()) {
        ("datetime" | "date", Some("time")) => "timesec",
        ("time" | "timesec", Some("date")) => "date",
        ("datetime" | "date" | "time" | "timesec" | "datetimesec", _) => format.as_str(),
        (_, Some("time")) => "timesec",
        (_, Some(storage)) => storage,
        _ => "datetime",
    };
    let nullable = match field.config("nullable") {
        Some(nullable) => nullable.to_bool(),
        None => storage.is_some(),
    };
    let name = services.time_zone();
    let zone = typo3_fluid_typo3::date::timezone(&name)
        .ok_or_else(|| Error::unsupported(format!("time zone {name}")))?;
    let date = typo3_extbase::persistence::create_from_database_value(
        value,
        nullable,
        format,
        storage.as_deref(),
        zone,
    )
    .map_err(|error| crate::fluid::fluid_error(error.into()))?;
    Ok(date.map_or(Value::Null, |date| {
        Value::object(PhpDateTime::new(date.timestamp, date.timezone, true))
    }))
}

/// `LazyRecordCollection`, resolved when the property is read.
struct LazyRecordCollection {
    field_value: Value,
    items: Array,
}

impl Object for LazyRecordCollection {
    fn class_name(&self) -> &str {
        "TYPO3\\CMS\\Core\\Collection\\LazyRecordCollection"
    }

    fn instance_of(&self, class: &str) -> bool {
        [
            self.class_name(),
            "IteratorAggregate",
            "Traversable",
            "ArrayAccess",
            "Countable",
        ]
        .iter()
        .any(|c| c.eq_ignore_ascii_case(class.trim_start_matches('\\')))
    }

    fn to_php_string(&self) -> Option<Vec<u8>> {
        Some(string(&self.field_value).into_bytes())
    }

    fn is_array_access(&self) -> bool {
        true
    }

    fn offset_exists(&self, offset: &Value) -> bool {
        self.items
            .get(&Key::from(string(offset).as_str()))
            .is_some_and(|value| !value.is_null())
    }

    fn offset_get(&self, offset: &Value) -> Result<Value, PhpError> {
        Ok(self
            .items
            .get(&Key::from(string(offset).as_str()))
            .cloned()
            .unwrap_or(Value::Null))
    }

    fn iterate(&self) -> Option<Vec<(Value, Value)>> {
        Some(
            self.items
                .iter()
                .map(|(key, value)| (key.to_value(), value.clone()))
                .collect(),
        )
    }

    fn count(&self) -> Option<i64> {
        Some(self.items.len() as i64)
    }
}

/// `LazyFileReferenceCollection`, resolved when the property is read.
struct LazyFileReferenceCollection {
    field_value: Value,
    items: Array,
}

impl Object for LazyFileReferenceCollection {
    fn class_name(&self) -> &str {
        "TYPO3\\CMS\\Core\\Resource\\Collection\\LazyFileReferenceCollection"
    }

    fn instance_of(&self, class: &str) -> bool {
        [
            self.class_name(),
            "IteratorAggregate",
            "Traversable",
            "ArrayAccess",
            "Countable",
        ]
        .iter()
        .any(|c| c.eq_ignore_ascii_case(class.trim_start_matches('\\')))
    }

    fn to_php_string(&self) -> Option<Vec<u8>> {
        Some(string(&self.field_value).into_bytes())
    }

    fn is_array_access(&self) -> bool {
        true
    }

    fn offset_exists(&self, offset: &Value) -> bool {
        self.items
            .get(&Key::from(string(offset).as_str()))
            .is_some_and(|value| !value.is_null())
    }

    fn offset_get(&self, offset: &Value) -> Result<Value, PhpError> {
        Ok(self
            .items
            .get(&Key::from(string(offset).as_str()))
            .cloned()
            .unwrap_or(Value::Null))
    }

    fn iterate(&self) -> Option<Vec<(Value, Value)>> {
        Some(
            self.items
                .iter()
                .map(|(key, value)| (key.to_value(), value.clone()))
                .collect(),
        )
    }

    fn count(&self) -> Option<i64> {
        Some(self.items.len() as i64)
    }
}

impl Object for RecordObject {
    fn class_name(&self) -> &str {
        if self.raw.main_type == "pages" {
            PAGE_CLASS
        } else {
            RECORD_CLASS
        }
    }

    fn instance_of(&self, class: &str) -> bool {
        class.eq_ignore_ascii_case(self.class_name())
            || class.eq_ignore_ascii_case(RECORD_CLASS)
            || class.eq_ignore_ascii_case(RECORD_INTERFACE)
            || class.eq_ignore_ascii_case("ArrayAccess")
    }

    fn has_method(&self, name: &str) -> bool {
        matches!(
            name.to_ascii_lowercase().as_str(),
            "getuid"
                | "getpid"
                | "getfulltype"
                | "getrecordtype"
                | "getmaintype"
                | "toarray"
                | "has"
                | "get"
                | "getlanguageid"
                | "getcomputedproperties"
                | "getrawrecord"
                | "getoverlaiduid"
        ) || (self.raw.main_type == "pages"
            && matches!(
                name.to_ascii_lowercase().as_str(),
                "getpageid" | "gettranslationsource" | "getrequestedlanguage"
            ))
    }

    fn call_method(&self, name: &str, arguments: Vec<Value>) -> Result<Value, PhpError> {
        let argument = |index: usize| arguments.get(index).cloned().unwrap_or(Value::Null);
        Ok(match name.to_ascii_lowercase().as_str() {
            "getuid" => Value::Int(self.raw.uid),
            "getpid" => Value::Int(self.raw.pid),
            "getfulltype" => Value::from(self.raw.full_type.as_str()),
            "getrecordtype" => self
                .raw
                .record_type
                .as_deref()
                .map_or(Value::Null, Value::from),
            "getmaintype" => Value::from(self.raw.main_type.as_str()),
            "toarray" => {
                if argument(0).to_bool() {
                    return Err(PhpError::new(
                        typo3_fluid_typo3::UNSUPPORTED,
                        "the system properties of records",
                    ));
                }
                Value::Array(self.to_array()?)
            }
            "has" => Value::Bool(self.has(&string(&argument(0)))),
            "get" => self.get(&string(&argument(0)))?,
            "getlanguageid" => self.language_id.map_or(Value::Null, Value::Int),
            "getcomputedproperties" => Value::Object(self.raw.computed.clone()),
            "getrawrecord" => Value::Object(self.raw.clone()),
            "getpageid" => {
                let parent = int(self.raw.properties.get(&Key::from("l10n_parent")));
                Value::Int(if parent > 0 { parent } else { self.raw.uid })
            }
            "gettranslationsource" => self.raw.computed.translation_source.clone(),
            "getrequestedlanguage" => self
                .raw
                .computed
                .requested_overlay_language_id
                .map_or(Value::Null, Value::Int),
            _ => {
                let computed = &self.raw.computed;
                Value::Int(
                    computed
                        .localized_uid
                        .or(computed.versioned_uid)
                        .unwrap_or(self.raw.uid),
                )
            }
        })
    }

    fn is_array_access(&self) -> bool {
        true
    }

    fn offset_exists(&self, offset: &Value) -> bool {
        self.has(&string(offset))
    }

    fn offset_get(&self, offset: &Value) -> Result<Value, PhpError> {
        self.get(&string(offset))
    }
}

/// `(int)` of a record value.
fn int(value: Option<&Value>) -> i64 {
    value.map_or(0, crate::bridge::php_int)
}

/// `RecordFactory::createRawRecord()`.
fn create_raw_record(
    services: &Rc<Services>,
    schema: &TcaSchema,
    table: &str,
    mut record: Array,
) -> Result<RawRecord, Error> {
    let mut full_type = table.to_string();
    if schema.supports_sub_schema() {
        if schema.type_is_foreign_pointer() {
            return Err(Error::unsupported(
                "record types of a foreign record (RecordTypeResolver)",
            ));
        }
        let field = schema.type_field().unwrap_or_default();
        match record.get(&Key::from(field.as_str())) {
            None | Some(Value::Null) => {
                return Err(Error::exception(
                    1715267513,
                    format!(
                        "Missing typeField \"{field}\" in record of requested table \"{table}\"."
                    ),
                ));
            }
            Some(value) => full_type = format!("{table}.{}", string(value)),
        }
    }
    let take = |record: &mut Array, key: &str| record.remove(&Key::from(key));
    let computed = match take(&mut record, "_computed") {
        Some(Value::Array(computed)) => Computed {
            versioned_uid: computed
                .get(&Key::from("versionedUid"))
                .filter(|v| !v.is_null())
                .map(crate::bridge::php_int),
            localized_uid: computed
                .get(&Key::from("localizedUid"))
                .filter(|v| !v.is_null())
                .map(crate::bridge::php_int),
            requested_overlay_language_id: computed
                .get(&Key::from("requestedOverlayLanguageId"))
                .filter(|v| !v.is_null())
                .map(crate::bridge::php_int),
            translation_source: computed
                .get(&Key::from("translationSource"))
                .cloned()
                .unwrap_or(Value::Null),
        },
        _ => {
            let int_or_null = |value: Option<Value>| {
                value
                    .filter(|v| !v.is_null())
                    .map(|v| crate::bridge::php_int(&v))
            };
            Computed {
                versioned_uid: int_or_null(take(&mut record, "_ORIG_uid")),
                localized_uid: int_or_null(take(&mut record, "_LOCALIZED_UID")),
                requested_overlay_language_id: int_or_null(take(
                    &mut record,
                    "_REQUESTED_OVERLAY_LANGUAGE",
                )),
                translation_source: match take(&mut record, "_TRANSLATION_SOURCE") {
                    Some(Value::Array(page)) => Value::object(page_from_array(services, page)),
                    _ => Value::Null,
                },
            }
        }
    };
    let parts: Vec<&str> = full_type
        .splitn(2, '.')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();
    Ok(RawRecord {
        uid: int(record.get(&Key::from("uid"))),
        pid: int(record.get(&Key::from("pid"))),
        main_type: parts.first().map(|p| (*p).to_string()).unwrap_or_default(),
        record_type: parts.get(1).map(|p| (*p).to_string()),
        properties: record,
        computed: Rc::new(computed),
        full_type,
    })
}

/// `RecordFieldTransformer::transformField()` for the field types whose value is no object.
fn transform_field(field: &Field, value: Value) -> Property {
    let kind = field.kind();
    match kind.as_str() {
        "file" | "group" | "inline" | "category" | "folder" | "flex" | "json" | "datetime"
        | "link" | "country" => Property::Lazy(Rc::new(field.clone())),
        "select" => {
            if field.config("foreign_table").is_some() {
                return Property::Lazy(Rc::new(field.clone()));
            }
            let single = field
                .config("renderType")
                .is_some_and(|render| string(render) == "selectSingle");
            if single {
                Property::Value(value)
            } else {
                Property::Value(Value::Array(
                    typo3_core::php::trim_explode(",", &string(&value), true)
                        .into_iter()
                        .map(Value::from)
                        .collect(),
                ))
            }
        }
        "number" => match value {
            Value::String(_) => {
                let decimal = field
                    .config("format")
                    .is_some_and(|format| string(format) == "decimal");
                Property::Value(if decimal {
                    Value::Float(crate::bridge::php_float(&value))
                } else {
                    Value::Int(crate::bridge::php_int(&value))
                })
            }
            other => Property::Value(other),
        },
        _ => Property::Value(value),
    }
}

/// `new Page($array)`: the values of the row as they are. Pages overlaid by `PageRepository`
/// have no special properties of their own.
fn page_from_array(services: &Rc<Services>, row: Array) -> RecordObject {
    let record_type = row
        .get(&Key::from("doktype"))
        .filter(|value| !value.is_null())
        .map(string);
    let language_id = int(row.get(&Key::from("sys_language_uid")));
    let properties = row
        .iter()
        .map(|(key, value)| {
            (
                crate::instance::key_string(key),
                Property::Value(value.clone()),
            )
        })
        .collect();
    RecordObject {
        raw: Rc::new(RawRecord {
            uid: int(row.get(&Key::from("uid"))),
            pid: int(row.get(&Key::from("pid"))),
            properties: row,
            computed: Rc::new(Computed {
                versioned_uid: None,
                localized_uid: None,
                requested_overlay_language_id: None,
                translation_source: Value::Null,
            }),
            full_type: match &record_type {
                Some(record_type) => format!("pages.{record_type}"),
                None => "pages".to_string(),
            },
            main_type: "pages".to_string(),
            record_type,
        }),
        properties: RefCell::new(properties),
        language_id: Some(language_id),
        files: None,
        services: services.clone(),
    }
}

/// `RecordFactory::createResolvedRecordFromDatabaseRow()`.
pub(crate) fn create_resolved_record(
    services: &Rc<Services>,
    table: &str,
    record: Array,
    files: Option<Rc<crate::fal::FrontendFal>>,
) -> Result<Rc<RecordObject>, Error> {
    let Some(schema) = services.schemata.get(services, table) else {
        return Err(Error::exception(
            1715266929,
            format!("Unable to create Record from non-TCA table \"{table}\"."),
        ));
    };
    let raw = create_raw_record(services, &schema, table, record.clone())?;
    let sub_schema = raw
        .record_type
        .as_deref()
        .filter(|record_type| schema.has_sub_schema(record_type))
        .and_then(|record_type| services.schemata.sub_schema(&schema, record_type));
    let used = sub_schema.as_ref().unwrap_or(&schema);
    let mut properties: IndexMap<String, Property> = IndexMap::new();
    for (key, value) in raw.properties.iter() {
        let name = crate::instance::key_string(key);
        let Some(field) = used.field(&name) else {
            continue;
        };
        properties.insert(name, transform_field(field, value.clone()));
    }
    // extractSystemInformation(): system fields are no properties.
    let mut language_id = None;
    if schema.is_language_aware() {
        let language_field = schema.language_field().unwrap_or_default();
        let pointer_field = schema
            .translation_origin_pointer_field()
            .unwrap_or_default();
        if !raw.has(&language_field) || !raw.has(&pointer_field) {
            return Err(Error::exception(
                1726046917,
                format!(
                    "Table \"{table}\" is defined as language aware but the record misses necessary fields"
                ),
            ));
        }
        language_id = Some(
            raw.get(&language_field)
                .map(|v| crate::bridge::php_int(&v))
                .unwrap_or(0),
        );
        properties.shift_remove(&language_field);
        properties.shift_remove(&pointer_field);
        if let Some(source) = schema.translation_source_field() {
            properties.shift_remove(&source);
        }
        if let Some(diff) = schema.ctrl("transOrigDiffSourceField").map(string) {
            properties.shift_remove(&diff);
        }
        properties.shift_remove("l10n_state");
    }
    if schema.is_workspace_aware() {
        for field in ["t3ver_wsid", "t3ver_oid", "t3ver_state", "t3ver_stage"] {
            if !raw.has(field) {
                return Err(Error::exception(
                    1726046918,
                    format!(
                        "Table \"{table}\" is defined as workspace aware but the record misses necessary fields"
                    ),
                ));
            }
            properties.shift_remove(field);
        }
    }
    let system_fields = [
        schema.created_at_field(),
        schema.updated_at_field(),
        schema.start_time_field(),
        schema.end_time_field(),
        schema.soft_delete_field(),
        schema.edit_lock_field(),
        schema.disabled_field(),
        schema.description_field(),
        schema.sort_by_field(),
        schema.user_group_field(),
    ];
    for field in system_fields.into_iter().flatten() {
        if !raw.has(&field) {
            return Err(Error::exception(
                1726046919,
                format!(
                    "Table \"{table}\" has a system capability set but the record misses the corresponding field \"{field}\""
                ),
            ));
        }
        properties.shift_remove(&field);
    }
    Ok(Rc::new(RecordObject {
        raw: Rc::new(raw),
        properties: RefCell::new(properties),
        language_id,
        files,
        services: services.clone(),
    }))
}
