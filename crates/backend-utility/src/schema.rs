//! `TcaSchema`, `TcaSchemaBuilder` and `RecordTypeResolver` as far as the backend modules read
//! them: the table configuration (`ctrl` merged with the first type of tables without type
//! field), fields with their configuration, sub schemata of record types with `columnsOverrides`
//! and label overrides from `showitem`, and the capabilities.

use std::rc::Rc;

use typo3_core::Tca;
use typo3_php::{Array, Key, Value};

use crate::php::{json_to_php, to_int, to_string, trim_explode};

/// `LanguageMarker::DEFAULT_LANGUAGE`.
pub const DEFAULT_LANGUAGE: i64 = 0;
/// `LanguageMarker::ALL_LANGUAGES`.
pub const ALL_LANGUAGES: i64 = -1;

/// A field of a schema: its name, label and `config`.
#[derive(Debug, Clone)]
pub struct Field {
    pub name: String,
    /// The `label` of the column (or the label override of the record type).
    pub label: String,
    /// The `config` array.
    pub configuration: Array,
    /// The whole column definition (`exclude`, `l10n_mode`, ...).
    pub definition: Array,
}

impl Field {
    /// `getType()`: `config.type`.
    pub fn kind(&self) -> String {
        self.configuration
            .get(&Key::from("type"))
            .map(to_string)
            .unwrap_or_default()
    }

    /// `isType()`.
    pub fn is_type(&self, kind: &str) -> bool {
        self.kind() == kind
    }

    /// `supportsAccessControl()`: the column is an `exclude` field.
    pub fn supports_access_control(&self) -> bool {
        self.definition
            .get(&Key::from("exclude"))
            .is_some_and(Value::to_bool)
    }

    /// `isSearchable()`.
    pub fn is_searchable(&self) -> bool {
        let searchable = || self.config("searchable").is_none_or(Value::to_bool);
        match self.kind().as_str() {
            "input" | "email" | "color" | "flex" | "json" | "link" | "slug" | "text" | "uuid" => {
                searchable()
            }
            "datetime" => {
                !self
                    .config("dbType")
                    .is_some_and(|kind| matches!(to_string(kind).as_str(), "date" | "datetime" | "time"))
                    && searchable()
            }
            "number" => self
                .config("format")
                .is_some_and(|format| to_string(format) == "integer"),
            _ => false,
        }
    }

    /// A value of `config`.
    pub fn config(&self, name: &str) -> Option<&Value> {
        self.configuration
            .get(&Key::from(name))
            .filter(|value| !value.is_null())
    }
}

/// A table (or record type) of `$GLOBALS['TCA']` (`TcaSchema`).
#[derive(Debug, Clone)]
pub struct TcaSchema {
    name: String,
    /// The main table name (`getName()` without the type).
    table: String,
    /// `getRawConfiguration()`.
    configuration: Array,
    fields: Vec<Field>,
    /// The record type of a sub schema.
    sub_schema: Option<String>,
    /// The whole TCA of the table.
    definition: Rc<Array>,
}

impl TcaSchema {
    /// `TcaSchemaFactory::get()`, `None` for tables without TCA.
    pub fn get(tca: &Tca, table: &str) -> Option<TcaSchema> {
        let definition = json_to_php(tca.table(table)?);
        let Value::Array(definition) = definition else {
            return None;
        };
        let mut configuration = match definition.get(&Key::from("ctrl")) {
            Some(Value::Array(ctrl)) => ctrl.clone(),
            _ => Array::new(),
        };
        if let Some(Value::Array(palettes)) = definition.get(&Key::from("palettes")) {
            configuration.insert("palettes", Value::Array(palettes.clone()));
        }
        let types = match definition.get(&Key::from("types")) {
            Some(Value::Array(types)) => types.clone(),
            _ => Array::new(),
        };
        if configuration.get(&Key::from("type")).is_none()
            && let Some((_, Value::Array(first))) = types.iter().next()
        {
            configuration = typo3_php::standard::array_replace_recursive(&configuration, first);
        }
        let mut fields = Vec::new();
        if let Some(Value::Array(columns)) = definition.get(&Key::from("columns")) {
            for (name, column) in columns.iter() {
                if let Value::Array(column) = column
                    && let Some(field) = field_of(&key_to_string(name), column, None)
                {
                    fields.push(field);
                }
            }
        }
        Some(TcaSchema {
            name: table.to_string(),
            table: table.to_string(),
            configuration,
            fields,
            sub_schema: None,
            definition: Rc::new(definition),
        })
    }

    /// `getName()`: the table, `table.type` for sub schemata.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The table name of the schema (also of sub schemata).
    pub fn table(&self) -> &str {
        &self.table
    }

    /// The record type of a sub schema.
    pub fn record_type(&self) -> Option<&str> {
        self.sub_schema.as_deref()
    }

    /// `getRawConfiguration()`.
    pub fn raw_configuration(&self) -> &Array {
        &self.configuration
    }

    /// A value of the raw configuration (`ctrl`), `None` for missing and null values.
    pub fn ctrl(&self, name: &str) -> Option<&Value> {
        self.configuration
            .get(&Key::from(name))
            .filter(|value| !value.is_null())
    }

    /// A value of the raw configuration as string, empty when missing.
    pub fn ctrl_string(&self, name: &str) -> String {
        self.ctrl(name).map(to_string).unwrap_or_default()
    }

    fn ctrl_path(&self, path: &[&str]) -> Option<&Value> {
        let mut value = self.ctrl(path[0])?;
        for key in &path[1..] {
            match value {
                Value::Array(array) => value = array.get(&Key::from(*key))?,
                _ => return None,
            }
        }
        (!value.is_null()).then_some(value)
    }

    /// `getTitle()`: the raw `title`.
    pub fn title(&self) -> String {
        self.ctrl_string("title")
    }

    /// `getFields()` in column order.
    pub fn fields(&self) -> &[Field] {
        &self.fields
    }

    pub fn has_field(&self, name: &str) -> bool {
        self.fields.iter().any(|field| field.name == name)
    }

    /// `getField()`.
    pub fn field(&self, name: &str) -> Option<&Field> {
        self.fields.iter().find(|field| field.name == name)
    }

    /// `getFieldsOfType()`.
    pub fn fields_of_type<'s>(&'s self, kind: &'s str) -> impl Iterator<Item = &'s Field> + 's {
        self.fields.iter().filter(move |field| field.is_type(kind))
    }

    /// `isLanguageAware()`.
    pub fn is_language_aware(&self) -> bool {
        self.configuration
            .get(&Key::from("languageField"))
            .is_some()
            && self
                .configuration
                .get(&Key::from("transOrigPointerField"))
                .is_some()
    }

    /// `isWorkspaceAware()`.
    pub fn is_workspace_aware(&self) -> bool {
        self.ctrl("versioningWS").is_some_and(Value::to_bool)
    }

    /// The language field of a language aware schema.
    pub fn language_field(&self) -> Option<String> {
        self.is_language_aware()
            .then(|| self.ctrl_string("languageField"))
    }

    /// The translation parent field (`transOrigPointerField`) of a language aware schema.
    pub fn translation_origin_pointer_field(&self) -> Option<String> {
        self.is_language_aware()
            .then(|| self.ctrl_string("transOrigPointerField"))
    }

    /// The `translationSource` field of a language aware schema, if it is a field.
    pub fn translation_source_field(&self) -> Option<String> {
        let name = self.ctrl_string("translationSource");
        (self.is_language_aware() && self.has_field(&name)).then_some(name)
    }

    /// The `diffSourceField` of a language aware schema, if it is a field.
    pub fn translation_diff_source_field(&self) -> Option<String> {
        let name = self.ctrl_string("transOrigDiffSourceField");
        (self.is_language_aware() && self.has_field(&name)).then_some(name)
    }

    /// `TcaSchemaCapability::AncestorReferenceField`.
    pub fn ancestor_reference_field(&self) -> Option<String> {
        self.ctrl("origUid")
            .filter(|value| value.to_bool())
            .map(to_string)
    }

    /// `TcaSchemaCapability::SoftDelete`.
    pub fn soft_delete_field(&self) -> Option<String> {
        self.ctrl("delete")
            .filter(|value| value.to_bool())
            .map(to_string)
    }

    /// `TcaSchemaCapability::CreatedAt`.
    pub fn created_at_field(&self) -> Option<String> {
        self.ctrl("crdate")
            .filter(|value| value.to_bool())
            .map(to_string)
    }

    /// `TcaSchemaCapability::UpdatedAt`.
    pub fn updated_at_field(&self) -> Option<String> {
        self.ctrl("tstamp")
            .filter(|value| value.to_bool())
            .map(to_string)
    }

    /// `TcaSchemaCapability::SortByField`.
    pub fn sort_by_field(&self) -> Option<String> {
        self.ctrl("sortby")
            .filter(|value| value.to_bool())
            .map(to_string)
    }

    /// `TcaSchemaCapability::DefaultSorting`.
    pub fn default_sorting(&self) -> Option<String> {
        self.ctrl("default_sortby")
            .filter(|value| value.to_bool())
            .map(to_string)
    }

    /// `TcaSchemaCapability::EditLock`: `ctrl.editlock` naming a field.
    pub fn edit_lock_field(&self) -> Option<String> {
        let name = self.ctrl("editlock").map(to_string)?;
        self.has_field(&name).then_some(name)
    }

    /// `TcaSchemaCapability::InternalDescription`.
    pub fn description_field(&self) -> Option<String> {
        let name = self.ctrl("descriptionColumn").map(to_string)?;
        self.has_field(&name).then_some(name)
    }

    fn enable_column(&self, name: &str) -> Option<String> {
        self.ctrl_path(&["enablecolumns", name]).map(to_string)
    }

    /// `TcaSchemaCapability::RestrictionDisabledField`.
    pub fn disabled_field(&self) -> Option<String> {
        self.enable_column("disabled")
    }

    /// `TcaSchemaCapability::RestrictionStartTime`.
    pub fn start_time_field(&self) -> Option<String> {
        self.enable_column("starttime")
    }

    /// `TcaSchemaCapability::RestrictionEndTime`.
    pub fn end_time_field(&self) -> Option<String> {
        self.enable_column("endtime")
    }

    /// `TcaSchemaCapability::RestrictionUserGroup`.
    pub fn user_group_field(&self) -> Option<String> {
        self.enable_column("fe_group")
    }

    /// `TcaSchemaCapability::AccessAdminOnly`.
    pub fn is_admin_only(&self) -> bool {
        self.ctrl("adminOnly").is_some_and(Value::to_bool)
    }

    /// `TcaSchemaCapability::AccessReadOnly`.
    pub fn is_read_only(&self) -> bool {
        self.ctrl("readOnly").is_some_and(Value::to_bool)
    }

    /// `TcaSchemaCapability::HideInUi`.
    pub fn is_hidden_in_ui(&self) -> bool {
        self.ctrl("hideTable").is_some_and(Value::to_bool)
    }

    /// `RootLevelCapability::getRootLevelType()`.
    pub fn root_level(&self) -> i64 {
        self.ctrl("rootLevel").map(to_int).unwrap_or(0)
    }

    /// `RootLevelCapability::canExistOnPages()`.
    pub fn can_exist_on_pages(&self) -> bool {
        self.root_level() != 1
    }

    /// `RootLevelCapability::canExistOnRootLevel()`.
    pub fn can_exist_on_root_level(&self) -> bool {
        self.root_level() != 0
    }

    /// `RootLevelCapability::shallIgnoreRootLevelRestriction()`.
    pub fn ignores_root_level_restriction(&self) -> bool {
        self.ctrl_path(&["security", "ignoreRootLevelRestriction"])
            .is_some_and(Value::to_bool)
    }

    /// `TcaSchemaCapability::RestrictionWebMount`.
    pub fn ignores_web_mount_restriction(&self) -> bool {
        self.ctrl_path(&["security", "ignoreWebMountRestriction"])
            .is_some_and(Value::to_bool)
    }

    /// `TcaSchemaCapability::Label`.
    pub fn has_label(&self) -> bool {
        self.ctrl("label").is_some_and(Value::to_bool)
    }

    /// `LabelCapability::getPrimaryFieldName()`.
    pub fn label_field(&self) -> Option<String> {
        self.ctrl("label").map(to_string)
    }

    /// `LabelCapability::getAdditionalFieldNames()`.
    pub fn label_additional_fields(&self) -> Vec<String> {
        let primary = self.label_field().unwrap_or_default();
        let mut fields: Vec<String> = Vec::new();
        for name in trim_explode(",", &self.ctrl_string("label_alt"), true) {
            if !fields.contains(&name) && name != primary {
                fields.push(name);
            }
        }
        fields
    }

    /// `LabelCapability::alwaysRenderAdditionalFields()`.
    pub fn label_always_renders_additional_fields(&self) -> bool {
        self.ctrl("label_alt_force").is_some_and(Value::to_bool)
    }

    /// `LabelCapability::getAllLabelFieldNames()`.
    pub fn all_label_field_names(&self) -> Vec<String> {
        let mut names = Vec::new();
        if let Some(primary) = self
            .label_field()
            .filter(|name| !name.is_empty() && name != "0")
        {
            names.push(primary);
        }
        for name in self.label_additional_fields() {
            if !names.contains(&name) && !name.is_empty() && name != "0" {
                names.push(name);
            }
        }
        names
    }

    /// The `label_userFunc` of the label capability.
    pub fn label_generator(&self) -> Option<String> {
        self.ctrl("label_userFunc").map(to_string)
    }

    /// `supportsSubSchema()`.
    pub fn supports_sub_schema(&self) -> bool {
        self.sub_schema.is_none() && self.configuration.get(&Key::from("type")).is_some()
    }

    /// The `type` field of the schema, `None` for tables without types and for types from a
    /// foreign record (`field:foreignField`).
    pub fn type_field(&self) -> Option<String> {
        let kind = self.ctrl("type").map(to_string)?;
        (!kind.contains(':')).then_some(kind)
    }

    /// `SchemaTypeInformation::isPointerToForeignFieldInForeignSchema()`.
    pub fn type_is_foreign_pointer(&self) -> bool {
        self.ctrl("type")
            .map(to_string)
            .is_some_and(|kind| kind.contains(':'))
    }

    fn definition_array(&self, name: &str) -> Array {
        match self.definition.get(&Key::from(name)) {
            Some(Value::Array(array)) => array.clone(),
            _ => Array::new(),
        }
    }

    /// `hasSubSchema()`.
    pub fn has_sub_schema(&self, record_type: &str) -> bool {
        self.configuration.get(&Key::from("type")).is_some()
            && matches!(
                self.definition.get(&Key::from("types")),
                Some(Value::Array(types)) if types.get(&Key::from_bytes(record_type.as_bytes())).is_some()
            )
    }

    /// `getSubSchema()`: the fields of the record type (from `showitem` and its palettes) with
    /// `columnsOverrides` and label overrides, the type configuration merged over `ctrl`.
    pub fn sub_schema(&self, record_type: &str) -> Option<TcaSchema> {
        if !self.has_sub_schema(record_type) {
            return None;
        }
        let columns = self.definition_array("columns");
        let palettes = self.definition_array("palettes");
        let types = self.definition_array("types");
        let type_configuration = match types.get(&Key::from_bytes(record_type.as_bytes())) {
            Some(Value::Array(configuration)) => configuration.clone(),
            _ => Array::new(),
        };
        let overrides = match type_configuration.get(&Key::from("columnsOverrides")) {
            Some(Value::Array(overrides)) => Some(overrides.clone()),
            _ => None,
        };
        let mut fields: Vec<Field> = Vec::new();
        let mut add = |name: &str, label: &str| {
            let Some(Value::Array(column)) = columns.get(&Key::from_bytes(name.as_bytes())) else {
                return;
            };
            let mut column = column.clone();
            if let Some(Value::Array(column_override)) = overrides
                .as_ref()
                .and_then(|overrides| overrides.get(&Key::from_bytes(name.as_bytes())))
            {
                column = typo3_php::standard::array_replace_recursive(&column, column_override);
            }
            if !label.is_empty() && label != "0" {
                column.insert("label", label);
            }
            if let Some(field) = field_of(name, &column, None) {
                match fields.iter_mut().find(|existing| existing.name == name) {
                    Some(existing) => *existing = field,
                    None => fields.push(field),
                }
            }
        };
        let show_item = type_configuration
            .get(&Key::from("showitem"))
            .map(to_string)
            .unwrap_or_default();
        for item in trim_explode(",", &show_item, true) {
            let parts = trim_explode(";", &format!("{item};;;"), false);
            let (name, label, palette) = (&parts[0], &parts[1], &parts[2]);
            if name == "--div--" {
                continue;
            }
            if name == "--palette--" && !palette.is_empty() && palette != "0" {
                let Some(Value::Array(palette)) =
                    palettes.get(&Key::from_bytes(palette.as_bytes()))
                else {
                    continue;
                };
                let Some(palette_items) = palette.get(&Key::from("showitem")).map(to_string) else {
                    continue;
                };
                for palette_item in trim_explode(",", &palette_items, false) {
                    let parts = trim_explode(";", &format!("{palette_item};;"), false);
                    add(&parts[0], &parts[1]);
                }
            } else {
                add(name, label);
            }
        }
        Some(TcaSchema {
            name: format!("{}.{record_type}", self.table),
            table: self.table.clone(),
            configuration: typo3_php::standard::array_replace_recursive(
                &self.configuration,
                &type_configuration,
            ),
            fields,
            sub_schema: Some(record_type.to_string()),
            definition: self.definition.clone(),
        })
    }

    /// `RecordTypeResolver::getTypeValue()` for local type fields; foreign type pointers are
    /// not resolved.
    pub fn type_value(&self, row: &Array) -> Option<String> {
        if !self.supports_sub_schema() {
            return None;
        }
        let field = self.type_field()?;
        match row.get(&Key::from_bytes(field.as_bytes())) {
            None | Some(Value::Null) => None,
            Some(Value::Array(values)) if values.len() == 1 => {
                values.values().next().map(to_string)
            }
            Some(Value::Array(_)) => None,
            Some(value) => Some(to_string(value)),
        }
    }

    /// `RecordTypeResolver::getRecordType()`.
    pub fn record_type_of(&self, row: &Array) -> Option<String> {
        let value = self.type_value(row)?;
        self.has_sub_schema(&value).then_some(value)
    }

    /// `RecordTypeResolver::getRecordTypeWithFallback()`.
    pub fn record_type_with_fallback(&self, row: &Array) -> String {
        if let Some(record_type) = self.record_type_of(row) {
            return record_type;
        }
        if self.has_sub_schema("0") {
            "0".into()
        } else {
            "1".into()
        }
    }

    /// The sub schema of the record's type, or the schema itself.
    pub fn for_record(&self, row: &Array) -> TcaSchema {
        self.record_type_of(row)
            .and_then(|record_type| self.sub_schema(&record_type))
            .unwrap_or_else(|| self.clone())
    }

    /// The raw TCA of the table (`$GLOBALS['TCA'][$table]`).
    pub fn definition(&self) -> &Array {
        &self.definition
    }
}

fn key_to_string(key: &Key) -> String {
    match key {
        Key::Int(i) => i.to_string(),
        Key::String(s) => String::from_utf8_lossy(s).into_owned(),
    }
}

/// `FieldTypeFactory::createFieldType()`: columns without `config.type` are no fields.
fn field_of(name: &str, column: &Array, label: Option<&str>) -> Option<Field> {
    let configuration = match column.get(&Key::from("config")) {
        Some(Value::Array(config)) => config.clone(),
        _ => return None,
    };
    if configuration
        .get(&Key::from("type"))
        .is_none_or(|kind| to_string(kind).is_empty())
    {
        return None;
    }
    let label = label.map(str::to_string).unwrap_or_else(|| {
        column
            .get(&Key::from("label"))
            .map(to_string)
            .unwrap_or_default()
    });
    Some(Field {
        name: name.to_string(),
        label,
        configuration,
        definition: column.clone(),
    })
}

/// `SynchronizedTranslationField::isSynchronized()`: whether a field of a translated record
/// takes its value from the translation parent (`l10n_mode` exclude or synchronized by
/// `allowLanguageSynchronization`).
pub fn is_synchronized_translation_field(
    schema: &TcaSchema,
    field_name: &str,
    row: &Array,
) -> Result<bool, crate::Error> {
    let Some(field) = schema.field(field_name) else {
        return Ok(false);
    };
    let Some(pointer) = schema.translation_origin_pointer_field() else {
        return Ok(false);
    };
    if row
        .get(&Key::from_bytes(pointer.as_bytes()))
        .map(to_int)
        .unwrap_or(0)
        <= 0
    {
        return Ok(false);
    }
    if field
        .definition
        .get(&Key::from("l10n_mode"))
        .is_some_and(|mode| to_string(mode) == "exclude")
    {
        return Ok(true);
    }
    let synchronization = match field.config("behaviour") {
        Some(Value::Array(behaviour)) => behaviour
            .get(&Key::from("allowLanguageSynchronization"))
            .is_some_and(Value::to_bool),
        _ => false,
    };
    if !synchronization {
        return Ok(false);
    }
    Err(crate::Error::unsupported(
        "l10n_state of synchronized translation fields",
    ))
}
