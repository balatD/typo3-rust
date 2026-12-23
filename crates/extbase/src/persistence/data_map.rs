//! `Generic\Mapper\{DataMapFactory, DataMap, ColumnMapFactory, ColumnMap}` and
//! `ClassesConfiguration`: how the classes map to tables.

use indexmap::IndexMap;
use typo3_datahandler::datetime::format_from_config;
use typo3_datahandler::php::{
    array_at, array_path, array_replace_recursive, get, int_at, isset, string, string_at,
};
use typo3_datahandler::schema::{Field, RelationshipType, Schema};
use typo3_php::{Array, Key, Value};

use super::dates;
use crate::domain::COUNTRY;
use crate::domain_object::DOMAIN_OBJECT_INTERFACE;
use crate::persistence::PersistenceManager;
use crate::{Error, Extbase, Result};

/// `ColumnMap\Relation`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Relation {
    None,
    HasOne,
    HasMany,
    HasAndBelongsToMany,
}

/// `ColumnMap`.
#[derive(Debug, Clone)]
pub struct ColumnMap {
    pub column_name: String,
    /// The TCA type.
    pub column_type: String,
    pub date_time_format: Option<String>,
    pub date_time_storage_format: Option<String>,
    pub type_of_relation: Relation,
    pub child_table_name: Option<String>,
    pub relation_table_name: Option<String>,
    pub relation_table_match_fields: Array,
    pub parent_key_field_name: Option<String>,
    pub parent_table_field_name: Option<String>,
    pub child_key_field_name: Option<String>,
    pub child_sort_by_field_name: Option<String>,
    pub child_table_default_sortings: Option<String>,
    pub is_nullable: bool,
}

/// `DataMap`.
#[derive(Debug, Clone)]
pub struct DataMap {
    pub class_name: String,
    pub table_name: String,
    pub record_type: Option<String>,
    pub subclasses: Vec<String>,
    /// By property.
    pub column_maps: IndexMap<String, ColumnMap>,
    pub language_id_column_name: Option<String>,
    pub translation_origin_column_name: Option<String>,
    pub translation_origin_diff_source_name: Option<String>,
    pub modification_date_column_name: Option<String>,
    pub creation_date_column_name: Option<String>,
    pub deleted_flag_column_name: Option<String>,
    pub disabled_flag_column_name: Option<String>,
    pub start_time_column_name: Option<String>,
    pub end_time_column_name: Option<String>,
    pub frontend_user_group_column_name: Option<String>,
    pub record_type_column_name: Option<String>,
    pub root_level: bool,
}

impl DataMap {
    /// `getColumnMap()`, also `isPersistableProperty()`.
    pub fn column_map(&self, property: &str) -> Option<&ColumnMap> {
        self.column_maps.get(property)
    }
}

/// `GeneralUtility::camelCaseToLowerCaseUnderscored()`.
pub(super) fn camel_case_to_underscored(name: &str) -> String {
    let mut result = String::new();
    for c in name.chars() {
        let after_word = result.ends_with(|last: char| last.is_ascii_alphanumeric() || last == '_');
        if c.is_ascii_uppercase() && after_word {
            result.push('_');
        }
        result.push(c);
    }
    String::from_utf8_lossy(&typo3_php::string::mb_strtolower(result.as_bytes())).into_owned()
}

/// `GeneralUtility::underscoredToLowerCamelCase()`.
fn underscored_to_lower_camel_case(name: &str) -> String {
    let mut result = String::new();
    for word in name.to_lowercase().split('_') {
        let mut chars = word.chars();
        if let Some(first) = chars.next() {
            if result.is_empty() {
                result.push(first);
            } else {
                result.push(first.to_ascii_uppercase());
            }
            result.push_str(chars.as_str());
        }
    }
    result
}

/// `ClassesConfigurationFactory::inheritPropertiesFromParentClasses()`.
pub(super) fn classes_configuration(extbase: &Extbase) -> Array {
    let mut classes = extbase.services().persistence_classes();
    let names: Vec<Key> = classes.keys().cloned().collect();
    for name in names {
        let mut class = match classes.get(&name) {
            Some(Value::Array(class)) => class.clone(),
            _ => Array::new(),
        };
        let mut properties = array_at(&class, "properties").cloned().unwrap_or_default();
        if let Ok(schema) = extbase.class_schema(&string(&name.to_value())) {
            let parents = schema.ancestors().iter().rev().take_while(|parent| {
                !parent.ends_with("\\DomainObject\\AbstractEntity")
                    && !parent.ends_with("\\DomainObject\\AbstractValueObject")
            });
            for parent in parents {
                if let Some(inherited) = array_path(&classes, &[parent, "properties"]) {
                    properties = array_replace_recursive(inherited, &properties);
                }
            }
        }
        class.insert("properties", properties);
        classes.insert(name, class);
    }
    classes
}

/// `ClassesConfiguration::getSubClasses()`.
fn subclasses(classes: &Array, class: &str, found: &mut Vec<String>) {
    let subclasses = array_path(classes, &[class, "subclasses"]);
    for subclass in subclasses.iter().flat_map(|list| list.values()) {
        let subclass = string(subclass);
        if !found.contains(&subclass) {
            found.push(subclass.clone());
            self::subclasses(classes, &subclass, found);
        }
    }
}

/// `resolveTableName()`.
fn default_table_name(class: &str) -> String {
    let skip = if class.starts_with("TYPO3\\CMS\\") {
        2
    } else {
        1
    };
    let parts: Vec<&str> = class.split('\\').skip(skip).collect();
    format!("tx_{}", parts.join("_").to_ascii_lowercase())
}

/// `buildDataMapInternal()`.
pub(super) fn build(
    extbase: &Extbase,
    manager: &PersistenceManager,
    class: &str,
) -> Result<DataMap> {
    // A class that is not declared may exist in PHP, so this is no InvalidClassException.
    extbase.class_schema(class)?;
    let classes = manager.classes_configuration(extbase);
    let settings = array_at(classes, class);
    let setting = |name: &str| {
        settings
            .map(|settings| string_at(settings, name))
            .filter(|value| !value.is_empty())
    };
    let table_name = setting("tableName").unwrap_or_else(|| default_table_name(class));
    let mut property_names: IndexMap<String, String> = IndexMap::new();
    let properties = settings.and_then(|settings| array_at(settings, "properties"));
    for (property, definition) in properties.iter().flat_map(|properties| properties.iter()) {
        if let Value::Array(definition) = definition {
            let property = string(&property.to_value());
            property_names.insert(string_at(definition, "fieldName"), property);
        }
    }
    let mut subclasses = Vec::new();
    self::subclasses(classes, class, &mut subclasses);

    let schema = manager.schema_factory(extbase).get(&table_name).cloned();
    let schema = schema.as_deref();
    let mut column_maps = IndexMap::new();
    for field in schema.iter().flat_map(|schema| schema.fields()) {
        let property = property_names
            .get(&field.name)
            .cloned()
            .unwrap_or_else(|| underscored_to_lower_camel_case(&field.name));
        let column_map = column_map(extbase, field, &property, class)?;
        column_maps.insert(property, column_map);
    }
    let language = schema.and_then(Schema::language);
    let tca = extbase.services().tca();
    let table = schema.map(|_| table_name.as_str()).unwrap_or_default();
    Ok(DataMap {
        class_name: class.to_owned(),
        record_type: setting("recordType"),
        subclasses,
        column_maps,
        translation_origin_diff_source_name: language
            .as_ref()
            .and_then(|language| language.diff_source_field.clone()),
        translation_origin_column_name: language
            .as_ref()
            .map(|language| language.translation_origin_pointer_field.clone()),
        language_id_column_name: language.map(|language| language.language_field),
        modification_date_column_name: schema.and_then(Schema::updated_at_field),
        creation_date_column_name: schema.and_then(Schema::created_at_field),
        deleted_flag_column_name: schema.and_then(Schema::soft_delete_field),
        disabled_flag_column_name: tca.disabled_field(table),
        start_time_column_name: tca.start_time_field(table),
        end_time_column_name: tca.end_time_field(table),
        frontend_user_group_column_name: tca.user_group_field(table),
        record_type_column_name: schema
            .and_then(Schema::type_information)
            .filter(|information| !information.is_pointer_to_foreign_field_in_foreign_schema())
            .map(|information| information.field_name),
        root_level: schema.is_some_and(|schema| schema.root_level().root_level_type != 0),
        table_name,
    })
}

/// `is_subclass_of($class, DomainObjectInterface::class)`.
fn is_domain_object(extbase: &Extbase, class: &str) -> Result<bool> {
    let registry = extbase.registry();
    let is_value = !class.contains('\\')
        || class == COUNTRY
        || registry.enumeration(class).is_some()
        || registry.value_class(class).is_some()
        || dates::is_date_class(extbase, class);
    Ok(!is_value && extbase.class_schema(class)?.is_a(DOMAIN_OBJECT_INTERFACE))
}

/// `ColumnMapFactory::create()`.
fn column_map(
    extbase: &Extbase,
    field: &Field,
    property_name: &str,
    class: &str,
) -> Result<ColumnMap> {
    let schema = extbase.class_schema(class)?;
    let property_type = schema
        .get_property(property_name)
        .ok()
        .and_then(|property| property.non_proxy_types().first().copied());
    let has_collection_value = property_type
        .and_then(|property_type| property_type.collection.as_ref())
        .is_some_and(|collection| !collection.values.is_empty());

    let config = &field.config;
    let text = |name: &str| get(config, name).filter(|v| !v.is_null()).map(string);
    let match_fields = |name: &str| array_at(config, name).cloned().unwrap_or_default();
    let column_type = field.field_type();
    let relational = field.is_relational();
    let child_table_name = match column_type.as_str() {
        "group" => field
            .allowed_schema_names()
            .into_iter()
            .next()
            .or_else(|| text("foreign_table")),
        _ if relational => text("foreign_table"),
        _ => None,
    };
    let map = ColumnMap {
        column_name: field.name.clone(),
        column_type: column_type.clone(),
        date_time_format: None,
        date_time_storage_format: None,
        type_of_relation: Relation::None,
        child_table_name: None,
        relation_table_name: None,
        relation_table_match_fields: Array::new(),
        parent_key_field_name: None,
        parent_table_field_name: None,
        child_key_field_name: None,
        child_sort_by_field_name: None,
        child_table_default_sortings: None,
        is_nullable: field.is_nullable(),
    };

    if column_type == "datetime" {
        return Ok(ColumnMap {
            date_time_format: Some(format_from_config(config)),
            date_time_storage_format: field.datetime_persistence_type(),
            ..map
        });
    }
    let relationship = field.relationship_type();
    if relational && relationship == RelationshipType::ManyToMany {
        let Some(relation_table) = text("MM") else {
            return Err(Error::new(
                "LogicException",
                1733560101,
                format!(
                    "TCA schema of column {} is \"ManytoMany\", but TCA config has no MM property set",
                    field.name
                ),
            ));
        };
        let opposite = get(config, "MM_opposite_field").is_some_and(Value::to_bool);
        let (parent, child, sorting) = if opposite {
            ("uid_foreign", "uid_local", "sorting_foreign")
        } else {
            ("uid_local", "uid_foreign", "sorting")
        };
        return Ok(ColumnMap {
            type_of_relation: Relation::HasAndBelongsToMany,
            child_table_name,
            relation_table_name: Some(relation_table),
            relation_table_match_fields: match_fields("MM_match_fields"),
            parent_key_field_name: Some(parent.into()),
            child_key_field_name: Some(child.into()),
            child_sort_by_field_name: Some(sorting.into()),
            ..map
        });
    }
    // The model overrules the TCA: collections are to-many, domain objects to-one relations.
    let is_to_one = match property_type.and_then(|t| t.class_name.as_deref()) {
        Some(class) if !has_collection_value => is_domain_object(extbase, class)?,
        _ => false,
    };
    if has_collection_value || is_to_one {
        return Ok(ColumnMap {
            type_of_relation: if is_to_one {
                Relation::HasOne
            } else {
                Relation::HasMany
            },
            child_table_name,
            relation_table_match_fields: match_fields("foreign_match_fields"),
            parent_key_field_name: text("foreign_field"),
            parent_table_field_name: text("foreign_table_field"),
            child_sort_by_field_name: text("foreign_sortby"),
            child_table_default_sortings: text("foreign_default_sortby").filter(|_| !is_to_one),
            ..map
        });
    }
    let max_items = get(config, "maxitems").filter(|value| isset(Some(value)));
    let max_items_above_one = int_at(config, "maxitems") > 1;
    let type_of_relation = match column_type.as_str() {
        "folder" => {
            let to_one = matches!(
                text("relationship").as_deref(),
                Some("oneToOne" | "manyToOne")
            );
            if !to_one && (max_items.is_none() || max_items_above_one) {
                Relation::HasMany
            } else {
                Relation::HasOne
            }
        }
        "country" => Relation::HasOne,
        kind => {
            let has_many = matches!(
                relationship,
                RelationshipType::OneToMany | RelationshipType::ManyToMany | RelationshipType::List
            );
            let many = if relational {
                has_many
                    && match kind {
                        "group" => max_items.is_none() || max_items_above_one,
                        "select" => {
                            text("renderType").as_deref() != Some("selectSingle")
                                || max_items_above_one
                        }
                        _ => true,
                    }
            } else {
                kind == "select" && max_items_above_one
            };
            if many {
                Relation::HasMany
            } else {
                Relation::None
            }
        }
    };
    Ok(ColumnMap {
        type_of_relation,
        ..map
    })
}
