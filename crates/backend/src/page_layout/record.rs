//! The Record API as the page layout reads it: `RecordFactory::createResolvedRecordFromDatabaseRow()`
//! with the properties of the record type (`RecordFieldTransformer`), the system properties it
//! removes from them, `RawRecord` and the `RecordIdentityMap`.

use indexmap::IndexMap;
use typo3_backend_utility::TcaSchema;
use typo3_backend_utility::php::{get, get_int, get_string};
use typo3_php::{Array, Key, Object, Value};

use super::context::Runtime;
use crate::Error;
use crate::php::to_string;

/// A transformed property of a record.
#[derive(Debug, Clone)]
pub(crate) enum Property {
    /// A scalar or a list of a static select.
    Value(Value),
    /// A relation (`LazyRecordCollection` or a single record) with the field configuration.
    Relation(Array),
    /// File references (`LazyFileReferenceCollection`).
    Files,
    /// A value the port does not resolve (dates, flex forms, links, ...), by class.
    Unresolved(&'static str),
}

/// `Record` (resolved) with its `RawRecord`.
#[derive(Debug, Clone)]
pub(crate) struct Record {
    pub table: String,
    /// `getRawRecord()->toArray()`: the database row.
    pub row: Array,
    /// `getRecordType()`: the type part of the full type, also for types without sub schema.
    pub record_type: Option<String>,
    pub properties: IndexMap<String, Property>,
    /// `getLanguageId()`.
    pub language_id: Option<i64>,
}

impl Record {
    /// `RecordFactory::createResolvedRecordFromDatabaseRow()`; the record is added to the
    /// identity map.
    pub fn resolve(
        schema: &TcaSchema,
        runtime: &Runtime,
        table: &str,
        row: &Array,
    ) -> Result<Self, Error> {
        let mut record_type = None;
        if schema.supports_sub_schema() {
            if schema.type_is_foreign_pointer() {
                return Err(Error::unsupported("records with types of foreign records"));
            }
            let field = schema.type_field().unwrap_or_default();
            match row
                .get(&Key::from_bytes(field.as_bytes()))
                .filter(|value| !value.is_null())
            {
                Some(value) => record_type = Some(to_string(value)),
                None => {
                    return Err(Error::exception(
                        "InvalidArgumentException",
                        1715267513,
                        format!(
                            "Missing typeField \"{field}\" in record of requested table \"{table}\"."
                        ),
                    ));
                }
            }
        }
        let fields_schema = match record_type
            .as_deref()
            .and_then(|record_type| schema.sub_schema(record_type))
        {
            Some(sub_schema) => sub_schema,
            None => schema.clone(),
        };
        let mut properties = IndexMap::new();
        for (name, value) in row.iter() {
            let name = match name {
                Key::String(s) => String::from_utf8_lossy(s).into_owned(),
                Key::Int(i) => i.to_string(),
            };
            let Some(field) = fields_schema.field(&name) else {
                continue;
            };
            let configuration = &field.configuration;
            let property = match field.kind().as_str() {
                "file" => Property::Files,
                "group" | "inline" | "category" => Property::Relation(configuration.clone()),
                "select" if get(configuration, "foreign_table").is_some_and(Value::to_bool) => {
                    Property::Relation(configuration.clone())
                }
                "select" => {
                    if get_string(configuration, "renderType") == "selectSingle" {
                        Property::Value(value.clone())
                    } else {
                        Property::Value(Value::Array(
                            typo3_backend_utility::php::trim_explode(",", &to_string(value), true)
                                .into_iter()
                                .map(Value::from)
                                .collect(),
                        ))
                    }
                }
                "folder" => Property::Unresolved(
                    "TYPO3\\CMS\\Core\\Resource\\Collection\\LazyFolderCollection",
                ),
                "flex" => Property::Unresolved("TYPO3\\CMS\\Core\\Domain\\FlexFormFieldValues"),
                "json" => Property::Unresolved("json"),
                "datetime" => Property::Unresolved("DateTimeImmutable"),
                "link" => Property::Unresolved("TYPO3\\CMS\\Core\\LinkHandling\\TypolinkParameter"),
                "country" => Property::Unresolved("TYPO3\\CMS\\Core\\Country\\Country"),
                "number" => match value {
                    Value::String(_) if get_string(configuration, "format") == "decimal" => {
                        Property::Value(Value::Float(
                            to_string(value).trim().parse().unwrap_or(0.0),
                        ))
                    }
                    Value::String(_) => Property::Value(Value::Int(crate::php::to_int(value))),
                    other => Property::Value(other.clone()),
                },
                _ => Property::Value(value.clone()),
            };
            properties.insert(name, property);
        }
        let mut language_id = None;
        if let (Some(language_field), Some(pointer_field)) = (
            schema.language_field(),
            schema.translation_origin_pointer_field(),
        ) {
            if row
                .get(&Key::from_bytes(language_field.as_bytes()))
                .is_none()
                || row
                    .get(&Key::from_bytes(pointer_field.as_bytes()))
                    .is_none()
            {
                return Err(Error::exception(
                    "TYPO3\\CMS\\Core\\Domain\\Exception\\IncompleteRecordException",
                    1726046917,
                    format!(
                        "Table \"{table}\" is defined as language aware but the record misses necessary fields"
                    ),
                ));
            }
            language_id = Some(get_int(row, &language_field));
            properties.shift_remove(&language_field);
            properties.shift_remove(&pointer_field);
            let source = schema.ctrl_string("translationSource");
            if !source.is_empty() {
                properties.shift_remove(&source);
            }
            let diff = schema.ctrl_string("transOrigDiffSourceField");
            if !diff.is_empty() && schema.has_field(&diff) {
                properties.shift_remove(&diff);
            }
            properties.shift_remove("l10n_state");
        }
        if schema.is_workspace_aware() {
            for field in ["t3ver_wsid", "t3ver_oid", "t3ver_state", "t3ver_stage"] {
                properties.shift_remove(field);
            }
        }
        let system_fields = [
            schema.soft_delete_field(),
            schema.created_at_field(),
            schema.updated_at_field(),
            schema.sort_by_field(),
            schema.edit_lock_field(),
            schema.description_field(),
            schema.disabled_field(),
            schema.start_time_field(),
            schema.end_time_field(),
            schema.user_group_field(),
        ];
        for field in system_fields.into_iter().flatten() {
            properties.shift_remove(&field);
        }
        runtime.add_identifier(table, get_int(row, "uid"));
        Ok(Self {
            table: table.to_string(),
            row: row.clone(),
            record_type,
            properties,
            language_id,
        })
    }

    pub fn uid(&self) -> i64 {
        get_int(&self.row, "uid")
    }

    pub fn pid(&self) -> i64 {
        get_int(&self.row, "pid")
    }

    /// `getFullType()`.
    pub fn full_type(&self) -> String {
        match &self.record_type {
            Some(record_type) => format!("{}.{record_type}", self.table),
            None => self.table.clone(),
        }
    }

    /// `has($name)`.
    pub fn has(&self, name: &str) -> bool {
        self.properties.contains_key(name)
            || name == "uid"
            || name == "pid"
            || (self.record_type.is_none()
                && self.row.get(&Key::from_bytes(name.as_bytes())).is_some())
    }

    /// `get($name)` of a scalar property; `None` for missing properties.
    pub fn get(&self, name: &str) -> Option<&Property> {
        self.properties.get(name)
    }

    /// The record as Fluid reads it (`ArrayAccess` on the properties, then getters).
    pub fn to_fluid(&self) -> Value {
        let mut array = Array::new();
        for (name, property) in &self.properties {
            let value = match property {
                Property::Value(value) => value.clone(),
                Property::Relation(_) => Value::object(Unresolved(
                    "TYPO3\\CMS\\Core\\Domain\\Record\\LazyRecordCollection",
                )),
                Property::Files => Value::object(Unresolved(
                    "TYPO3\\CMS\\Core\\Resource\\Collection\\LazyFileReferenceCollection",
                )),
                Property::Unresolved(class) => Value::object(Unresolved(class)),
            };
            array.insert(Key::from_bytes(name.as_bytes()), value);
        }
        for name in ["uid", "pid"] {
            if array.get(&Key::from(name)).is_none() {
                array.insert(
                    name,
                    self.row
                        .get(&Key::from(name))
                        .cloned()
                        .unwrap_or(Value::Null),
                );
            }
        }
        if self.record_type.is_none() {
            for (name, value) in self.row.iter() {
                if array.get(name).is_none() {
                    array.insert(name.clone(), value.clone());
                }
            }
        }
        if array.get(&Key::from("languageId")).is_none() {
            array.insert(
                "languageId",
                self.language_id.map_or(Value::Null, Value::Int),
            );
        }
        if array.get(&Key::from("recordType")).is_none() {
            array.insert(
                "recordType",
                self.record_type.clone().map_or(Value::Null, Value::from),
            );
        }
        if array.get(&Key::from("mainType")).is_none() {
            array.insert("mainType", self.table.as_str());
        }
        if array.get(&Key::from("fullType")).is_none() {
            array.insert("fullType", self.full_type());
        }
        Value::Array(array)
    }
}

/// A property value the port does not resolve; using it as string fails.
#[derive(Debug)]
pub(crate) struct Unresolved(pub &'static str);

impl Object for Unresolved {
    fn class_name(&self) -> &str {
        self.0
    }
}
