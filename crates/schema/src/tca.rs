//! `DefaultTcaSchema`: the fields, indexes and MM tables that follow from the TCA.

use indexmap::IndexMap;
use typo3_database::Platform;
use typo3_datahandler::php::{
    self, array_at, bool_at, can_be_interpreted_as_integer, get, int_at, string_at,
};
use typo3_datahandler::schema::{Field, RelationshipType, Schema, SchemaFactory};
use typo3_php::{Array, Value};

use crate::Error;
use crate::table::{Column, Index, Table, Type};

pub type Tables = IndexMap<String, Table>;

/// The fields of `ctrl` that a table has besides `uid` and `pid`.
pub struct SystemFields {
    pub updated_at: Option<String>,
    pub created_at: Option<String>,
    pub deleted: Option<String>,
    pub disabled: Option<String>,
    pub start_time: Option<String>,
    pub end_time: Option<String>,
    pub user_group: Option<String>,
    pub sorting: Option<String>,
    pub description: Option<String>,
    pub edit_lock: Option<String>,
    pub ancestor: Option<String>,
}

impl SystemFields {
    pub fn new(schema: &Schema) -> Result<Self, Error> {
        let enable_column = |key: &str| {
            let Some(field) = php::path(&schema.ctrl, &["enablecolumns", key])
                .filter(|value| !value.is_null())
                .map(php::string)
            else {
                return Ok(None);
            };
            if !schema.has_field(&field) {
                let message = format!(
                    "The field \"{field}\" is not defined for the TCA schema \"{}\".",
                    schema.name
                );
                return Err(Error::new(1661615151, message));
            }
            Ok(Some(field))
        };
        Ok(Self {
            updated_at: schema.updated_at_field(),
            created_at: schema.created_at_field(),
            deleted: schema.soft_delete_field(),
            disabled: enable_column("disabled")?,
            start_time: enable_column("starttime")?,
            end_time: enable_column("endtime")?,
            user_group: enable_column("fe_group")?,
            sorting: schema.sort_by_field(),
            description: Some(string_at(&schema.ctrl, "descriptionColumn"))
                .filter(|field| schema.has_field(field)),
            edit_lock: schema.edit_lock_field(),
            ancestor: schema.ancestor_reference_field(),
        })
    }
}

/// `enrich()`; `tables` has a table for each one of the TCA.
pub fn enrich(
    tables: &mut Tables,
    schemata: &SchemaFactory,
    platform: Platform,
) -> Result<(), Error> {
    for schema in schemata.all() {
        let table = table(tables, &schema.name)?;
        add_system_fields(table, schema)?;
    }
    for schema in schemata.all() {
        for field in schema.fields() {
            add_field(tables, schemata, schema, field, platform)?;
        }
    }
    for schema in schemata.all() {
        for field in schema.fields() {
            add_mm_table(tables, field)?;
        }
    }
    Ok(())
}

fn table<'a>(tables: &'a mut Tables, name: &str) -> Result<&'a mut Table, Error> {
    tables.get_mut(name).ok_or_else(|| {
        let message = format!("Table name {name} does not exist in incoming table list");
        Error::new(1696424993, message)
    })
}

/// A column without default value that allows NULL.
fn nullable(column_type: Type) -> Column {
    let mut column = Column::new("", column_type);
    column.not_null = false;
    column
}

/// A NOT NULL column with default value.
fn required(column_type: Type, default: impl Into<Value>) -> Column {
    let mut column = Column::new("", column_type);
    column.default = default.into();
    column
}

/// The length decides the type on MariaDB and MySQL: `TEXT` or `MEDIUMBLOB`.
fn with_length(mut column: Column, length: i64) -> Column {
    column.length = Some(length);
    column
}

fn unsigned(column_type: Type) -> Column {
    let mut column = required(column_type, 0);
    column.unsigned = true;
    column
}

fn string(length: i64, default: impl Into<Value>) -> Column {
    let mut column = required(Type::String, default);
    column.length = Some(length);
    column
}

/// Adds the column unless the table has it.
fn add(table: &mut Table, name: &str, mut column: Column) -> Result<bool, Error> {
    if table.has_column(name) {
        return Ok(false);
    }
    column.name = name.to_string();
    table.add_column(column)?;
    Ok(true)
}

/// Adds the index unless the table has one of this name.
fn add_index(table: &mut Table, name: &str, columns: &[&str]) -> Result<(), Error> {
    if table.index(name).is_some() {
        return Ok(());
    }
    table.add_index(Index {
        name: name.to_string(),
        columns: columns.iter().map(|column| column.to_string()).collect(),
        unique: false,
        primary: false,
        ..Index::default()
    })
}

fn add_uid(table: &mut Table) -> Result<(), Error> {
    let mut uid = Column::new("", Type::Integer);
    uid.unsigned = true;
    uid.auto_increment = true;
    if add(table, "uid", uid)? {
        table.set_primary_key(&["uid"])?;
    }
    Ok(())
}

/// `enrichSingleTableFieldsFromTcaCtrl()`.
fn add_system_fields(table: &mut Table, schema: &Schema) -> Result<(), Error> {
    let fields = SystemFields::new(schema)?;
    add_uid(table)?;
    let pid_added = add(table, "pid", unsigned(Type::Integer))?;
    for (field, column) in [
        (&fields.updated_at, unsigned(Type::Integer)),
        (&fields.created_at, unsigned(Type::Integer)),
        (&fields.deleted, unsigned(Type::SmallInt)),
        (&fields.disabled, unsigned(Type::SmallInt)),
        (&fields.start_time, unsigned(Type::Integer)),
        (&fields.end_time, unsigned(Type::Integer)),
        (&fields.user_group, string(255, "0")),
        (&fields.sorting, required(Type::Integer, 0)),
    ] {
        if let Some(field) = field {
            add(table, field, column)?;
        }
    }
    if pid_added {
        let mut columns = vec!["pid"];
        columns.extend(fields.deleted.as_deref());
        columns.extend(fields.disabled.as_deref());
        add_index(table, "parent", &columns)?;
    }
    if let Some(field) = &fields.description {
        add(table, field, with_length(nullable(Type::Text), 65535))?;
    }
    if let Some(field) = &fields.edit_lock {
        add(table, field, unsigned(Type::SmallInt))?;
    }
    let language = schema.language();
    if let Some(language) = &language {
        let field = &language.language_field;
        let origin = &language.translation_origin_pointer_field;
        for name in [field, origin] {
            if !schema.has_field(name) {
                let message = format!(
                    "The language field \"{name}\" of the table \"{}\" is not in its TCA.",
                    schema.name
                );
                return Err(Error::new(0, message));
            }
        }
        add(table, field, required(Type::Integer, 0))?;
        add(table, origin, unsigned(Type::Integer))?;
        if let Some(source) = &language.translation_source_field {
            add(table, source, unsigned(Type::Integer))?;
        }
        add_index(table, "language_identifier", &[origin, field])?;
        if let Some(source) = &language.translation_source_field {
            add_index(table, "translation_source", &[source, origin, field])?;
        }
        add(
            table,
            "l10n_state",
            with_length(nullable(Type::Text), 65535),
        )?;
    }
    if let Some(field) = &fields.ancestor {
        add(table, field, unsigned(Type::Integer))?;
    }
    if let Some(field) = language.and_then(|language| language.diff_source_field) {
        add(table, &field, with_length(nullable(Type::Blob), 16777215))?;
    }
    if schema.is_workspace_aware() {
        add(table, "t3ver_oid", unsigned(Type::Integer))?;
        add(table, "t3ver_wsid", unsigned(Type::Integer))?;
        add(table, "t3ver_state", required(Type::SmallInt, 0))?;
        add(table, "t3ver_stage", required(Type::Integer, 0))?;
        add_index(table, "t3ver_oid", &["t3ver_oid", "t3ver_wsid"])?;
    }
    Ok(())
}

/// `enrichSingleTableFieldsFromTcaColumns()` for one field.
fn add_field(
    tables: &mut Tables,
    schemata: &SchemaFactory,
    schema: &Schema,
    field: &Field,
    platform: Platform,
) -> Result<(), Error> {
    if table(tables, &schema.name)?.has_column(&field.name) {
        return Ok(());
    }
    if let Some(column) = field_column(field, platform) {
        add(table(tables, &schema.name)?, &field.name, column)?;
    }
    if field.field_type() == "inline" {
        add_child_fields(tables, schemata, field)?;
    }
    Ok(())
}

/// The column of a field, `None` for types without one.
fn field_column(field: &Field, platform: Platform) -> Option<Column> {
    let config = &field.config;
    let null = field.is_nullable();
    // NULL as default when NULL is allowed, else the value
    let or_null = |mut column: Column| {
        if null {
            column.not_null = false;
            column.default = Value::Null;
        }
        column
    };
    Some(match field.field_type().as_str() {
        "category" if field.relationship_type() == RelationshipType::OneToMany => {
            nullable(Type::Text)
        }
        "group" if field.relationship_type() != RelationshipType::ManyToMany => {
            nullable(Type::Text)
        }
        "category" | "group" | "file" => unsigned(Type::Integer),
        "datetime" => match field.datetime_persistence_type().as_deref() {
            Some(native) => or_null(Column::new(
                "",
                match native {
                    "date" => Type::Date,
                    "time" => Type::Time,
                    _ => Type::DateTime,
                },
            )),
            None => or_null(required(Type::BigInt, 0)),
        },
        "slug" => with_length(nullable(Type::Text), 65535),
        "folder" | "imageManipulation" | "flex" | "text" => nullable(Type::Text),
        "json" => nullable(Type::Json),
        "uuid" => Column::new("", Type::Guid),
        "email" => or_null(string(255, "")),
        "check" => {
            let mut column = unsigned(Type::SmallInt);
            let default = field.default_value();
            if !default.is_null() {
                column.default = default;
            }
            column
        }
        "language" => required(Type::Integer, 0),
        "password" => or_null(required(Type::String, "")),
        "color" => or_null(string(if bool_at(config, "opacity") { 9 } else { 7 }, "")),
        "radio" => radio_column(config),
        "link" => with_length(or_null(required(Type::Text, "")), 65535),
        "input" => match get(config, "max")
            .filter(|max| !max.is_null())
            .map_or(255, php::int)
        {
            256.. => with_length(or_null(required(Type::Text, "")), 65535),
            length => or_null(string(length, "")),
        },
        "inline" => match field.relationship_type() {
            RelationshipType::OneToOne
            | RelationshipType::ManyToMany
            | RelationshipType::OneToMany => unsigned(Type::Integer),
            RelationshipType::ManyToOne if !string_at(config, "foreign_field").is_empty() => {
                unsigned(Type::Integer)
            }
            _ => string(255, ""),
        },
        // Decimal numbers are strings in SQLite, which has no exact type for them
        "number" if string_at(config, "format") == "decimal" && platform == Platform::Sqlite => {
            or_null(string(255, "0.00"))
        }
        "number" if string_at(config, "format") == "decimal" => {
            let mut column = or_null(required(Type::Decimal, 0.0));
            column.unsigned = lower_range_is_positive(config);
            column.precision = Some(10);
            column.scale = 2;
            column
        }
        "number" => {
            let mut column = or_null(required(Type::Integer, 0));
            column.unsigned = lower_range_is_positive(config);
            column
        }
        "select" => select_column(field),
        "country" => {
            let mut column = nullable(Type::String);
            column.length = Some(16);
            column
        }
        _ => return None,
    })
}

fn lower_range_is_positive(config: &Array) -> bool {
    php::path(config, &["range", "lower"])
        .filter(|lower| !lower.is_null())
        .is_some_and(|lower| php::compare(lower, &Value::Int(0)) >= 0)
}

fn item_values(config: &Array) -> Vec<Value> {
    let items = array_at(config, "items");
    items
        .into_iter()
        .flat_map(Array::values)
        .map(|item| php::item(item, "value").cloned().unwrap_or(Value::Null))
        .collect()
}

/// `($config[$key] ?? '') !== ''`, for item processors `($config[$key] ?? []) !== []`.
fn is_set(config: &Array, key: &str) -> bool {
    match get(config, key) {
        None | Some(Value::Null) => false,
        Some(Value::String(value)) => !value.is_empty(),
        Some(Value::Array(value)) => !value.is_empty(),
        Some(_) => true,
    }
}

fn radio_column(config: &Array) -> Column {
    let values = item_values(config);
    if is_set(config, "itemsProcFunc")
        || is_set(config, "itemsProcessors")
        || values.is_empty()
        || !values.iter().all(can_be_interpreted_as_integer)
    {
        return string(255, "");
    }
    let small = values
        .iter()
        .all(|value| (-32768..32768).contains(&php::int(value)));
    required(if small { Type::SmallInt } else { Type::Integer }, 0)
}

fn select_column(field: &Field) -> Column {
    let config = &field.config;
    if is_set(config, "MM") {
        return unsigned(Type::Integer);
    }
    let field_length = int_at(config, "dbFieldLength");
    let default = field.default_value();
    let varchar = || {
        let length = if field_length > 0 { field_length } else { 255 };
        string(length, php::string(&default))
    };
    if !is_set(config, "itemsProcFunc") || is_set(config, "itemsProcessors") {
        let values = item_values(config);
        let has_null = values.iter().any(Value::is_null);
        let only_integers = values
            .iter()
            .all(|value| value.is_null() || can_be_interpreted_as_integer(value));
        let single = string_at(config, "renderType") == "selectSingle"
            || matches!(get(config, "maxitems"), Some(Value::Int(1)));
        if single {
            let integer = array_at(config, "fileFolderConfig").is_none()
                && (!values.is_empty() || is_set(config, "foreign_table"))
                && only_integers;
            let mut column = if integer {
                let mut column = required(Type::Integer, php::int(&default));
                column.unsigned = !values
                    .iter()
                    .any(|value| !value.is_null() && php::int(value) < 0);
                column
            } else {
                varchar()
            };
            if has_null {
                column.not_null = false;
                if default.is_null() {
                    column.default = Value::Null;
                }
            }
            return column;
        }
        if only_integers {
            let mut column = varchar();
            column.not_null = false;
            return column;
        }
    }
    if field_length > 0 {
        varchar()
    } else {
        nullable(Type::Text)
    }
}

/// The fields of the child table that point to the parent of an inline relation.
fn add_child_fields(
    tables: &mut Tables,
    schemata: &SchemaFactory,
    field: &Field,
) -> Result<(), Error> {
    let config = &field.config;
    let foreign_field = string_at(config, "foreign_field");
    if foreign_field.is_empty() {
        return Ok(());
    }
    let child_table = string_at(config, "foreign_table");
    let Some(child) = tables.get_mut(&child_table) else {
        let message = format!("Table {child_table} not found in schema list");
        return Err(Error::new(1527854474, message));
    };
    let Some(schema) = schemata.get(&child_table) else {
        return Ok(());
    };
    for (name, column) in [
        (foreign_field, unsigned(Type::Integer)),
        (string_at(config, "foreign_table_field"), string(255, "")),
        (
            string_at(config, "foreign_sortby"),
            required(Type::Integer, 0),
        ),
    ] {
        // Other fields get the column of their own type
        let defines_no_column = schema
            .field(&name)
            .is_none_or(|field| field.is_type(&["passthrough"]));
        if !name.is_empty() && defines_no_column {
            add(child, &name, column)?;
        }
    }
    Ok(())
}

/// `enrichMmTables()` for one field.
fn add_mm_table(tables: &mut Tables, field: &Field) -> Result<(), Error> {
    let config = &field.config;
    if !field.is_type(&["select", "group", "inline", "category"])
        || bool_at(config, "MM_opposite_field")
    {
        return Ok(());
    }
    let Some(name) = get(config, "MM").and_then(Value::as_str) else {
        return Ok(());
    };
    if name.is_empty() {
        return Err(Error::new(0, "Invalid table name specified \"\"."));
    }
    let table = tables
        .entry(name.to_string())
        .or_insert_with(|| Table::new(name));
    let multiple = bool_at(config, "multiple");
    if multiple {
        add_uid(table)?;
    }
    for name in ["uid_local", "uid_foreign"] {
        add(table, name, unsigned(Type::Integer))?;
        add_index(table, name, &[name])?;
    }
    for name in ["sorting", "sorting_foreign"] {
        add(table, name, unsigned(Type::Integer))?;
    }
    let group = field.is_type(&["group"]);
    let allowed = string_at(config, "allowed");
    let has_field_name = !php::empty(get(config, "MM_oppositeUsage"))
        || (group && (allowed.contains(',') || allowed == "*"));
    if has_field_name || (group && bool_at(config, "prepend_tname")) {
        add(table, "tablenames", string(64, ""))?;
    }
    if has_field_name {
        add(table, "fieldname", string(64, ""))?;
    }
    if !multiple && table.primary_key().is_none() {
        if has_field_name {
            table.set_primary_key(&["uid_local", "uid_foreign", "tablenames", "fieldname"])?;
        } else {
            table.set_primary_key(&["uid_local", "uid_foreign"])?;
        }
    }
    Ok(())
}
