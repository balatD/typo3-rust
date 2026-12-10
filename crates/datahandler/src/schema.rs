//! `Schema\TcaSchemaFactory`, `TcaSchema` with its capabilities and sub schemata (record types
//! with `columnsOverrides`), the field types of `FieldTypeFactory` and `RecordTypeResolver`.

use std::collections::HashMap;
use std::rc::Rc;

use indexmap::IndexMap;
use typo3_core::Tca;
use typo3_php::{Array, Key, Value};

use crate::php::{self, array_at, bool_at, get, string_at};

/// `FieldTranslationBehaviour` from `l10n_mode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TranslationBehaviour {
    Translatable,
    PrefixLanguageTitle,
    Excluded,
}

/// `RelationshipType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelationshipType {
    OneToOne,
    OneToMany,
    ManyToOne,
    ManyToMany,
    List,
    Undefined,
}

impl RelationshipType {
    /// `RelationshipType::fromTcaConfiguration()` of a field configuration.
    pub fn from_configuration(config: &Array) -> Self {
        if get(config, "MM").is_some() {
            return RelationshipType::ManyToMany;
        }
        if let Some(relationship) = get(config, "relationship") {
            return match php::string(relationship).as_str() {
                "oneToOne" => RelationshipType::OneToOne,
                "oneToMany" => RelationshipType::OneToMany,
                "manyToOne" => RelationshipType::ManyToOne,
                _ => RelationshipType::Undefined,
            };
        }
        if get(config, "foreign_field").is_some() {
            return RelationshipType::OneToMany;
        }
        if get(config, "foreign_table").is_some() || string_at(config, "type") == "group" {
            return RelationshipType::List;
        }
        RelationshipType::Undefined
    }

    /// `isSingularRelationship()`.
    pub fn is_singular(self) -> bool {
        matches!(
            self,
            RelationshipType::OneToOne
                | RelationshipType::ManyToOne
                | RelationshipType::OneToMany
                | RelationshipType::List
        )
    }
}

const FIELD_TYPES: [&str; 25] = [
    "category",
    "check",
    "color",
    "country",
    "datetime",
    "email",
    "file",
    "flex",
    "folder",
    "group",
    "imageManipulation",
    "inline",
    "input",
    "json",
    "language",
    "link",
    "none",
    "number",
    "passthrough",
    "password",
    "radio",
    "slug",
    "text",
    "user",
    "uuid",
];

/// A field of a schema: the column configuration with the `config` sub array merged into the
/// column level, as `FieldTypeFactory::streamlineFieldConfiguration()` does.
#[derive(Debug, Clone)]
pub struct Field {
    pub name: String,
    pub config: Array,
}

impl Field {
    fn create(name: &str, column: &Array) -> Option<Self> {
        let field_type = php::array_path(column, &["config"])
            .map(|config| string_at(config, "type"))
            .unwrap_or_default();
        if field_type != "select" && !FIELD_TYPES.contains(&field_type.as_str()) {
            return None;
        }
        let mut rest = column.clone();
        rest.remove(&Key::from("config"));
        let config = array_at(column, "config").cloned().unwrap_or_default();
        Some(Self {
            name: name.to_string(),
            config: php::array_replace_recursive(&config, &rest),
        })
    }

    /// `getType()`: the TCA type.
    pub fn field_type(&self) -> String {
        string_at(&self.config, "type")
    }

    /// `isType(...)`.
    pub fn is_type(&self, types: &[&str]) -> bool {
        types.contains(&self.field_type().as_str())
    }

    /// A select field with a relation (`SelectRelationFieldType`) rather than a static list.
    pub fn is_select_relation(&self) -> bool {
        self.field_type() == "select"
            && RelationshipType::from_configuration(&self.config) != RelationshipType::Undefined
    }

    /// `instanceof RelationalFieldTypeInterface`.
    pub fn is_relational(&self) -> bool {
        matches!(
            self.field_type().as_str(),
            "category" | "group" | "file" | "inline"
        ) || self.is_select_relation()
    }

    /// `getRelationshipType()` of a relational field.
    pub fn relationship_type(&self) -> RelationshipType {
        if !self.is_relational() {
            return RelationshipType::Undefined;
        }
        RelationshipType::from_configuration(&self.config)
    }

    /// `isNullable()`.
    pub fn is_nullable(&self) -> bool {
        match self.field_type().as_str() {
            "category" | "check" | "flex" | "inline" | "group" | "file" | "json" | "language"
            | "radio" | "slug" | "uuid" | "folder" | "imageManipulation" | "select" => false,
            "datetime" if self.datetime_persistence_type().is_some() => {
                get(&self.config, "nullable").is_none_or(Value::to_bool)
            }
            _ => bool_at(&self.config, "nullable"),
        }
    }

    /// `DateTimeFieldType::getPersistenceType()`: the native database type, if any.
    pub fn datetime_persistence_type(&self) -> Option<String> {
        let db_type = string_at(&self.config, "dbType");
        ["date", "datetime", "time"]
            .contains(&db_type.as_str())
            .then_some(db_type)
    }

    /// `hasDefaultValue()`.
    pub fn has_default_value(&self) -> bool {
        match self.field_type().as_str() {
            "inline" | "file" | "language" | "folder" | "imageManipulation" => false,
            "slug" | "uuid" => true,
            _ => get(&self.config, "default").is_some(),
        }
    }

    /// `getDefaultValue()`.
    pub fn default_value(&self) -> Value {
        match self.field_type().as_str() {
            "slug" | "uuid" => Value::from(""),
            _ => get(&self.config, "default").cloned().unwrap_or(Value::Null),
        }
    }

    /// `getTranslationBehaviour()`.
    pub fn translation_behaviour(&self) -> TranslationBehaviour {
        match get(&self.config, "l10n_mode").and_then(Value::as_str) {
            Some("exclude") => TranslationBehaviour::Excluded,
            Some("prefixLangTitle") => TranslationBehaviour::PrefixLanguageTitle,
            _ => TranslationBehaviour::Translatable,
        }
    }

    /// `supportsAccessControl()`: the `exclude` flag.
    pub fn supports_access_control(&self) -> bool {
        bool_at(&self.config, "exclude")
    }

    /// `getDisplayConditions() === 'HIDE_FOR_NON_ADMINS'`.
    pub fn is_hidden_for_non_admins(&self) -> bool {
        get(&self.config, "displayCond").and_then(Value::as_str) == Some("HIDE_FOR_NON_ADMINS")
    }

    /// `getSoftReferenceKeys()`: the soft reference parsers of the field.
    pub fn soft_reference_keys(&self) -> Option<Vec<String>> {
        let supported = match self.field_type().as_str() {
            "email" | "input" | "link" | "text" => true,
            "select" => !self.is_select_relation(),
            _ => false,
        };
        if !supported {
            return None;
        }
        get(&self.config, "softref")
            .map(|softref| php::trim_explode(",", &php::string(softref), true))
    }

    /// `GroupFieldType::getAllowedSchemaNames()`.
    pub fn allowed_schema_names(&self) -> Vec<String> {
        php::trim_explode(",", &string_at(&self.config, "allowed"), true)
    }

    /// `GroupFieldType::allowsAllSchemata()`.
    pub fn allows_all_schemata(&self) -> bool {
        self.allowed_schema_names().iter().any(|name| name == "*")
    }
}

/// The language capability of a schema.
#[derive(Debug, Clone)]
pub struct LanguageCapability {
    pub language_field: String,
    pub translation_origin_pointer_field: String,
    pub translation_source_field: Option<String>,
    pub diff_source_field: Option<String>,
}

/// `RootLevelCapability`.
#[derive(Debug, Clone, Copy)]
pub struct RootLevelCapability {
    pub root_level_type: i64,
    pub ignore_root_level_restriction: bool,
}

impl RootLevelCapability {
    /// `rootLevel` 0: records only on pages.
    pub const TYPE_ONLY_ON_PAGES: i64 = 0;
    pub const TYPE_ONLY_ON_ROOTLEVEL: i64 = 1;
    pub const TYPE_BOTH: i64 = -1;
}

/// The type information of a schema (`ctrl.type`), possibly pointing to a field of a foreign
/// schema ("uid_local:type").
#[derive(Debug, Clone)]
pub struct TypeInformation {
    pub field_name: String,
    pub foreign_field_name: Option<String>,
    pub foreign_schema_name: Option<String>,
}

impl TypeInformation {
    /// Whether the type field is in a related record (`field:foreignField`).
    pub fn is_pointer_to_foreign_field_in_foreign_schema(&self) -> bool {
        self.foreign_field_name.is_some()
    }
}

/// `TcaSchema`.
#[derive(Debug, Clone)]
pub struct Schema {
    pub name: String,
    fields: IndexMap<String, Rc<Field>>,
    /// The `ctrl` section, with `palettes` and (for tables without type field) the first type merged.
    pub ctrl: Array,
    sub_schemata: Option<IndexMap<String, Rc<Schema>>>,
}

impl Schema {
    /// `hasField()`.
    pub fn has_field(&self, name: &str) -> bool {
        self.fields.contains_key(name)
    }

    pub fn field(&self, name: &str) -> Option<&Rc<Field>> {
        self.fields.get(name)
    }

    /// The fields in column order.
    pub fn fields(&self) -> impl Iterator<Item = &Rc<Field>> {
        self.fields.values()
    }

    fn ctrl_string(&self, key: &str) -> String {
        string_at(&self.ctrl, key)
    }

    /// The field of a capability backed by a `ctrl` setting naming a field, if set.
    fn system_field(&self, key: &str) -> Option<String> {
        let name = self.ctrl_string(key);
        (!name.is_empty()).then_some(name)
    }

    /// `SoftDelete`: the `delete` field.
    pub fn soft_delete_field(&self) -> Option<String> {
        php::get(&self.ctrl, "delete")
            .filter(|value| value.to_bool())
            .map(php::string)
    }

    /// `CreatedAt`: the `crdate` field.
    pub fn created_at_field(&self) -> Option<String> {
        php::get(&self.ctrl, "crdate")
            .filter(|value| value.to_bool())
            .map(php::string)
    }

    /// `UpdatedAt`: the `tstamp` field.
    pub fn updated_at_field(&self) -> Option<String> {
        php::get(&self.ctrl, "tstamp")
            .filter(|value| value.to_bool())
            .map(php::string)
    }

    /// `SortByField`: the `sortby` field.
    pub fn sort_by_field(&self) -> Option<String> {
        php::get(&self.ctrl, "sortby")
            .filter(|value| value.to_bool())
            .map(php::string)
    }

    /// `AncestorReferenceField`: the `origUid` field.
    pub fn ancestor_reference_field(&self) -> Option<String> {
        php::get(&self.ctrl, "origUid")
            .filter(|value| value.to_bool())
            .map(php::string)
    }

    /// `EditLock`: the `editlock` field, if it is a field of the schema.
    pub fn edit_lock_field(&self) -> Option<String> {
        self.system_field("editlock")
            .filter(|name| self.has_field(name))
    }

    /// `RestrictionDisabledField`: the field of `enablecolumns.disabled`.
    pub fn disabled_field(&self) -> Option<String> {
        php::path(&self.ctrl, &["enablecolumns", "disabled"]).map(php::string)
    }

    /// `Label`: the primary label field.
    pub fn label_field(&self) -> Option<String> {
        php::get(&self.ctrl, "label")
            .filter(|value| value.to_bool())
            .map(php::string)
    }

    /// `PrependLabelTextAtCopy`: the label reference, if not empty.
    pub fn prepend_at_copy(&self) -> Option<String> {
        let label = self.ctrl_string("prependAtCopy");
        (!label.is_empty()).then_some(label)
    }

    /// `HideRecordsAtCopy`.
    pub fn hide_at_copy(&self) -> bool {
        bool_at(&self.ctrl, "hideAtCopy")
    }

    /// `AccessReadOnly`.
    pub fn is_read_only(&self) -> bool {
        bool_at(&self.ctrl, "readOnly")
    }

    /// `AccessAdminOnly`.
    pub fn is_admin_only(&self) -> bool {
        bool_at(&self.ctrl, "adminOnly")
    }

    /// `RestrictionRootLevel`.
    pub fn root_level(&self) -> RootLevelCapability {
        RootLevelCapability {
            root_level_type: php::get(&self.ctrl, "rootLevel").map_or(0, php::int),
            ignore_root_level_restriction: php::path(
                &self.ctrl,
                &["security", "ignoreRootLevelRestriction"],
            )
            .is_some_and(Value::to_bool),
        }
    }

    /// `RestrictionWebMount`: `security.ignoreWebMountRestriction`.
    pub fn ignores_web_mount_restriction(&self) -> bool {
        php::path(&self.ctrl, &["security", "ignoreWebMountRestriction"])
            .is_some_and(Value::to_bool)
    }

    /// `isWorkspaceAware()`.
    pub fn is_workspace_aware(&self) -> bool {
        bool_at(&self.ctrl, "versioningWS")
    }

    /// `isLanguageAware()`.
    pub fn is_language_aware(&self) -> bool {
        php::isset(get(&self.ctrl, "languageField"))
            && php::isset(get(&self.ctrl, "transOrigPointerField"))
    }

    /// `getCapability(TcaSchemaCapability::Language)`.
    pub fn language(&self) -> Option<LanguageCapability> {
        if !self.is_language_aware() {
            return None;
        }
        let optional = |key: &str| {
            php::get(&self.ctrl, key)
                .filter(|value| !value.is_null())
                .map(php::string)
                .filter(|name| self.has_field(name))
        };
        Some(LanguageCapability {
            language_field: self.ctrl_string("languageField"),
            translation_origin_pointer_field: self.ctrl_string("transOrigPointerField"),
            translation_source_field: optional("translationSource"),
            diff_source_field: optional("transOrigDiffSourceField"),
        })
    }

    /// The language field, for language aware schemata.
    pub fn language_field(&self) -> Option<String> {
        self.language().map(|language| language.language_field)
    }

    /// The translation origin pointer field (`l10n_parent`), for language aware schemata.
    pub fn trans_orig_pointer_field(&self) -> Option<String> {
        self.language()
            .map(|language| language.translation_origin_pointer_field)
    }

    /// `supportsSubSchema()`.
    pub fn supports_sub_schema(&self) -> bool {
        php::isset(get(&self.ctrl, "type"))
    }

    /// `getSubSchemaTypeInformation()`.
    pub fn type_information(&self) -> Option<TypeInformation> {
        let type_information = php::string(get(&self.ctrl, "type")?);
        if let Some((local, foreign)) = type_information.split_once(':') {
            let field = self.field(local)?;
            let foreign_table = string_at(&field.config, "foreign_table");
            return Some(TypeInformation {
                field_name: local.to_string(),
                foreign_field_name: Some(foreign.to_string()),
                foreign_schema_name: (!foreign_table.is_empty()).then_some(foreign_table),
            });
        }
        Some(TypeInformation {
            field_name: type_information,
            foreign_field_name: None,
            foreign_schema_name: None,
        })
    }

    pub fn has_sub_schema(&self, name: &str) -> bool {
        self.sub_schemata
            .as_ref()
            .is_some_and(|sub| sub.contains_key(name))
    }

    pub fn sub_schema(&self, name: &str) -> Option<&Rc<Schema>> {
        self.sub_schemata.as_ref()?.get(name)
    }

    /// The sub schemata by record type.
    pub fn sub_schemata(&self) -> impl Iterator<Item = (&String, &Rc<Schema>)> {
        self.sub_schemata.iter().flat_map(|sub| sub.iter())
    }

    /// The raw configuration of the schema (`getRawConfiguration()`).
    pub fn raw_configuration(&self) -> &Array {
        &self.ctrl
    }
}

/// `TcaSchemaFactory`: the schemata of all tables, ordered by table name.
#[derive(Debug, Clone, Default)]
pub struct SchemaFactory {
    schemata: IndexMap<String, Rc<Schema>>,
    /// MM tables shared by the passive side of a relation: table → local MM fields of other
    /// tables pointing to it (`getPassiveRelations()` of many-to-many relations).
    passive_mm: HashMap<String, Vec<(String, String)>>,
}

impl SchemaFactory {
    /// `TcaSchemaBuilder::buildFromStructure()`.
    pub fn new(tca: &Tca) -> Self {
        let mut names = tca.table_names();
        names.sort_by(|a, b| {
            typo3_php::sort::compare_keys(&Key::from(a.as_str()), &Key::from(b.as_str())).cmp(&0)
        });
        let mut schemata = IndexMap::new();
        for name in names {
            let Some(definition) = tca.table(&name) else {
                continue;
            };
            let Value::Array(definition) = php::tca_value(definition) else {
                continue;
            };
            schemata.insert(name.clone(), Rc::new(build(&name, &definition)));
        }
        let mut passive_mm: HashMap<String, Vec<(String, String)>> = HashMap::new();
        for (name, schema) in &schemata {
            for field in schema.fields() {
                if !field.is_relational() || php::empty(get(&field.config, "MM")) {
                    continue;
                }
                let target = if field.field_type() == "group" {
                    string_at(&field.config, "allowed")
                } else {
                    string_at(&field.config, "foreign_table")
                };
                for table in php::trim_explode(",", &target, true) {
                    passive_mm
                        .entry(table)
                        .or_default()
                        .push((name.clone(), field.name.clone()));
                }
            }
        }
        Self {
            schemata,
            passive_mm,
        }
    }

    pub fn has(&self, table: &str) -> bool {
        self.schemata.contains_key(table)
    }

    pub fn get(&self, table: &str) -> Option<&Rc<Schema>> {
        self.schemata.get(table)
    }

    /// `all()`: all schemata, ordered by name.
    pub fn all(&self) -> impl Iterator<Item = &Rc<Schema>> {
        self.schemata.values()
    }

    pub fn names(&self) -> Vec<String> {
        self.schemata.keys().cloned().collect()
    }

    /// MM fields of other schemata relating to the given table: (table, field).
    pub fn passive_many_to_many(&self, table: &str) -> &[(String, String)] {
        self.passive_mm.get(table).map_or(&[], Vec::as_slice)
    }
}

fn build(name: &str, definition: &Array) -> Schema {
    let mut fields = IndexMap::new();
    if let Some(columns) = array_at(definition, "columns") {
        for (key, column) in columns.iter() {
            let field_name = php::key_string(key);
            if let Value::Array(column) = column
                && let Some(field) = Field::create(&field_name, column)
            {
                fields.insert(field_name, Rc::new(field));
            }
        }
    }
    let mut ctrl = array_at(definition, "ctrl").cloned().unwrap_or_default();
    if let Some(Value::Array(palettes)) = get(definition, "palettes") {
        ctrl.insert("palettes", Value::Array(palettes.clone()));
    }
    let types = array_at(definition, "types").cloned().unwrap_or_default();
    let mut sub_schemata = IndexMap::new();
    if php::isset(php::path(definition, &["ctrl", "type"])) {
        for (key, sub_definition) in types.iter() {
            let sub_name = php::key_string(key);
            let Value::Array(sub_definition) = sub_definition else {
                continue;
            };
            let mut sub_fields = IndexMap::new();
            for (field_name, column) in relevant_fields(definition, sub_definition) {
                if let Some(field) = Field::create(&field_name, &column) {
                    sub_fields.insert(field_name, Rc::new(field));
                }
            }
            sub_schemata.insert(
                sub_name.clone(),
                Rc::new(Schema {
                    name: format!("{name}.{sub_name}"),
                    fields: sub_fields,
                    ctrl: php::array_replace_recursive(&ctrl, sub_definition),
                    sub_schemata: None,
                }),
            );
        }
    } else if let Some((_, Value::Array(first))) = types.iter().next() {
        ctrl = php::array_replace_recursive(&ctrl, first);
    }
    Schema {
        name: name.to_string(),
        fields,
        ctrl,
        sub_schemata: (!sub_schemata.is_empty()).then_some(sub_schemata),
    }
}

/// `TcaSchemaBuilder::findRelevantFieldsForSubSchema()`: the fields of the showitem list of a
/// type, palettes unpacked, with the `columnsOverrides` of the type.
fn relevant_fields(definition: &Array, sub_definition: &Array) -> IndexMap<String, Array> {
    let mut fields = IndexMap::new();
    let columns = array_at(definition, "columns").cloned().unwrap_or_default();
    let final_configuration = |field_name: &str, label: &str| {
        let mut configuration = array_at(&columns, field_name).cloned().unwrap_or_default();
        if let Some(overrides) = php::array_path(sub_definition, &["columnsOverrides", field_name])
        {
            configuration = php::array_replace_recursive(&configuration, overrides);
        }
        if !label.is_empty() {
            configuration.insert("label", label);
        }
        configuration
    };
    for item in php::trim_explode(",", &string_at(sub_definition, "showitem"), true) {
        let parts = php::trim_explode(";", &format!("{item};;;"), false);
        let (field_name, label, palette) = (&parts[0], &parts[1], &parts[2]);
        if field_name == "--div--" {
            continue;
        }
        if field_name == "--palette--" && !palette.is_empty() {
            let Some(palette_items) = php::path(definition, &["palettes", palette, "showitem"])
            else {
                continue;
            };
            for palette_item in php::trim_explode(",", &php::string(palette_items), false) {
                let parts = php::trim_explode(";", &format!("{palette_item};;"), false);
                if get(&columns, &parts[0]).is_some() {
                    fields.insert(parts[0].clone(), final_configuration(&parts[0], &parts[1]));
                }
            }
        } else if get(&columns, field_name).is_some() {
            fields.insert(field_name.clone(), final_configuration(field_name, label));
        }
    }
    fields
}
