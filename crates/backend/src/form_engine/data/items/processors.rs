//! The items processors of select, check and radio fields (`itemsProcFunc`): the core's handlers
//! for the TCA of `pages`, `tt_content`, `be_users`, `be_groups` and FAL
//! (`TcaItemsProcessorFunctions`, `TcaSystemLanguageCollector`, `MfaProviderRegistry`,
//! `BackendLayoutView`) and those registered in
//! [`crate::BackendConfiguration::items_processors`].

use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use super::{backend_layout_items, col_pos_list_items};
use crate::Error;
use crate::form_engine::{FormData, FormEngine, array_of, key_string, string_of};
use crate::items_processor::ItemsProcessorContext;
use crate::page_context::BackendSite;
use crate::php::to_string;

type CoreProcessor =
    fn(&FormEngine<'_, '_, '_>, &ItemsProcessorContext<'_>, Array) -> Result<Array, Error>;

/// `itemsProcFunc` references of the core and their handlers.
const CORE_PROCESSORS: &[(&str, CoreProcessor)] = &[
    (
        "TYPO3\\CMS\\Backend\\View\\BackendLayoutView->addBackendLayoutItems",
        backend_layout_items,
    ),
    (
        "TYPO3\\CMS\\Backend\\View\\BackendLayoutView->colPosListItemProcFunc",
        col_pos_list_items,
    ),
    (
        "TYPO3\\CMS\\Core\\Hooks\\TcaItemsProcessorFunctions->populateAvailableTables",
        available_tables,
    ),
    (
        "TYPO3\\CMS\\Core\\Hooks\\TcaItemsProcessorFunctions->populateAvailablePageTypes",
        available_page_types,
    ),
    (
        "TYPO3\\CMS\\Core\\Hooks\\TcaItemsProcessorFunctions->populateAvailableUserModules",
        available_user_modules,
    ),
    (
        "TYPO3\\CMS\\Core\\Hooks\\TcaItemsProcessorFunctions->populateExcludeFields",
        exclude_fields,
    ),
    (
        "TYPO3\\CMS\\Core\\Hooks\\TcaItemsProcessorFunctions->populateExplicitAuthValues",
        explicit_auth_values,
    ),
    (
        "TYPO3\\CMS\\Core\\Hooks\\TcaItemsProcessorFunctions->populateCustomPermissionOptions",
        custom_permission_options,
    ),
    (
        "TYPO3\\CMS\\Core\\Hooks\\TcaItemsProcessorFunctions->populateFileStorages",
        file_storages,
    ),
    (
        "TYPO3\\CMS\\Core\\Hooks\\TcaItemsProcessorFunctions->populateAvailableCategoryFields",
        available_category_fields,
    ),
    (
        "TYPO3\\CMS\\Core\\Localization\\TcaSystemLanguageCollector->populateAvailableSystemLanguagesForBackend",
        system_languages,
    ),
    (
        "TYPO3\\CMS\\Core\\Localization\\TcaSystemLanguageCollector->populateAvailableSiteLanguages",
        site_languages,
    ),
    (
        "TYPO3\\CMS\\Core\\Authentication\\Mfa\\MfaProviderRegistry->allowedProvidersItemsProcFunc",
        mfa_providers,
    ),
    (
        "TYPO3\\CMS\\Backend\\UserFunctions\\UserSettingsItemsProcFunc->addLanguageItems",
        super::super::user_settings::languages,
    ),
    (
        "TYPO3\\CMS\\Backend\\UserFunctions\\UserSettingsItemsProcFunc->renderStartModuleSelect",
        super::super::user_settings::start_modules,
    ),
    (
        "TYPO3\\CMS\\Backend\\UserFunctions\\UserSettingsItemsProcFunc->renderDateTimeFirstDayOfWeekSelect",
        super::super::user_settings::first_days_of_week,
    ),
    (
        "TYPO3\\CMS\\Backend\\Configuration\\TCA\\ItemsProcessorFunctions->populateAvailableLanguagesFromSites",
        super::sites::available_languages,
    ),
    (
        "TYPO3\\CMS\\Backend\\Configuration\\TCA\\ItemsProcessorFunctions->populateFallbackLanguages",
        super::sites::fallback_languages,
    ),
    (
        "TYPO3\\CMS\\Backend\\Configuration\\TCA\\ItemsProcessorFunctions->populateFlags",
        super::sites::flags,
    ),
    (
        "TYPO3\\CMS\\Core\\Site\\TcaSiteSetCollector->populateSiteSets",
        super::sites::site_sets,
    ),
];

impl FormEngine<'_, '_, '_> {
    /// `AbstractItemProvider::resolveItemsProcessorFunction()`.
    pub(super) fn resolve_items_processor_function(
        &self,
        r: &FormData,
        field: &str,
        items: Array,
    ) -> Result<Array, Error> {
        let config = r.array(&["processedTca", "columns", field, "config"]);
        let table = r.table();
        if crate::form_engine::filled(&config, "itemsProcessors") {
            return Err(Error::unsupported(format!(
                "itemsProcessors of the field {table}.{field}"
            )));
        }
        let function = string_of(&config, "itemsProcFunc");
        let row = r.array(&["databaseRow"]);
        let context = ItemsProcessorContext {
            table: &table,
            field,
            row: &row,
            config: &config,
        };
        let registered = self
            .shell
            .scope
            .backend
            .configuration
            .items_processors
            .get(&function);
        let processed = if let Some(processor) = registered {
            processor(&context, items.clone())
        } else if let Some((_, processor)) =
            CORE_PROCESSORS.iter().find(|(name, _)| *name == function)
        {
            processor(self, &context, items.clone())
        } else {
            let result =
                crate::items_processors::of_extension(self.shell, &function, &config, &row, items.clone());
            result.and_then(|processed| {
                processed
                    .ok_or_else(|| Error::unsupported(format!("the itemsProcFunc {function}")))
            })
        };
        match processed {
            Ok(items) => Ok(crate::items_processor::normalize_items(
                &items,
                &string_of(&config, "type"),
            )),
            Err(Error::Exception { message, .. }) => {
                let label = r.string(&["processedTca", "columns", field, "label"]);
                let label = if label.is_empty() {
                    field.to_string()
                } else {
                    self.sl(&label)?
                };
                let text = self.sl(
                    "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:error.items_proc_func_error",
                )?;
                crate::data_handler::enqueue_in_session(
                    self.shell,
                    crate::data_handler::FLASH_MESSAGES,
                    typo3_fluid_typo3::messaging::FlashMessage {
                        message: crate::form_engine::sprintf(
                            &text,
                            &[Value::from(label), Value::from(message)],
                        ),
                        title: String::new(),
                        severity: typo3_fluid_typo3::messaging::Severity::Error,
                        store_in_session: true,
                    },
                )?;
                Ok(items)
            }
            Err(error) => Err(error),
        }
    }

    /// `mapRecordTypeToIconIdentifier()` of a table and row.
    fn record_type_icon(&self, table: &str, row: &Array) -> Result<String, Error> {
        let instance = self.shell.scope.instance;
        let ctrl = instance.tca.ctrl(table).cloned().unwrap_or_default();
        self.shell
            .scope
            .backend
            .icon_factory
            .map_record_type_to_icon_identifier(table, row, &ctrl)
            .map_err(crate::view::fluid_error)
    }

    /// The schemata of all tables, by name like `TcaSchemaFactory::all()`.
    fn schemata(&self) -> Vec<(String, std::rc::Rc<typo3_backend_utility::TcaSchema>)> {
        let mut tables = self.shell.scope.instance.tca.table_names();
        tables.sort();
        tables
            .into_iter()
            .filter_map(|table| self.utility.schema(&table).map(|schema| (table, schema)))
            .collect()
    }
}

pub(super) fn item(entries: &[(&str, Value)]) -> Array {
    entries
        .iter()
        .map(|(name, value)| (Key::from(*name), value.clone()))
        .collect()
}

/// `populateAvailableTables()`: all tables that are not for administrators only.
fn available_tables(
    engine: &FormEngine<'_, '_, '_>,
    _context: &ItemsProcessorContext<'_>,
    mut items: Array,
) -> Result<Array, Error> {
    for (table, schema) in engine.schemata() {
        if schema.is_admin_only() {
            continue;
        }
        let icon = engine.record_type_icon(&table, &Array::new())?;
        items.push(item(&[
            ("label", Value::from(schema.title())),
            ("value", Value::from(table)),
            ("icon", Value::from(icon)),
        ]));
    }
    Ok(items)
}

/// `populateAvailablePageTypes()`.
fn available_page_types(
    engine: &FormEngine<'_, '_, '_>,
    _context: &ItemsProcessorContext<'_>,
    mut items: Array,
) -> Result<Array, Error> {
    let Some(schema) = engine.utility.schema("pages") else {
        return Ok(items);
    };
    let page_types = schema
        .type_field()
        .and_then(|field| schema.field(&field).cloned())
        .map(|field| array_of(&field.configuration, "items"))
        .unwrap_or_default();
    for page_type in page_types.values() {
        let Value::Array(page_type) = page_type else {
            continue;
        };
        let value = page_type
            .get(&Key::from("value"))
            .cloned()
            .unwrap_or(Value::Null);
        if !value.to_bool() || to_string(&value) == "--div--" {
            continue;
        }
        let mut row = Array::new();
        row.insert("doktype", value.clone());
        items.push(item(&[
            ("label", Value::from(string_of(page_type, "label"))),
            ("value", value),
            ("icon", Value::from(engine.record_type_icon("pages", &row)?)),
        ]));
    }
    Ok(items)
}

/// `populateAvailableUserModules()`: the modules with user access and the path to them.
fn available_user_modules(
    engine: &FormEngine<'_, '_, '_>,
    _context: &ItemsProcessorContext<'_>,
    mut items: Array,
) -> Result<Array, Error> {
    let registry = &engine.shell.scope.backend.modules;
    for module in registry.modules().filter(|module| module.access == "user") {
        let mut label = engine.sl(&module.title)?;
        let mut parent = registry.parent(&module.identifier);
        while let Some(identifier) = parent {
            if let Some(module) = registry.module(identifier) {
                label = format!("{} > {label}", engine.sl(&module.title)?);
            }
            parent = registry.parent(identifier);
        }
        let help = if module.description.is_empty() {
            Value::Null
        } else {
            Value::Array(item(&[
                ("title", Value::from(engine.sl(&module.short_description)?)),
                ("description", Value::from(engine.sl(&module.description)?)),
            ]))
        };
        items.push(item(&[
            ("label", Value::from(label)),
            ("value", Value::from(module.identifier.as_str())),
            (
                "icon",
                Value::from(registry.icon_identifier(&module.identifier)),
            ),
            ("description", help),
        ]));
    }
    Ok(items)
}

/// A field editors only see when it is allowed for their group (`getGroupedExcludeFields()`).
struct ExcludeField {
    /// What the fields of a table are sorted by.
    sort_label: String,
    /// The header of fields in flex forms.
    section: Option<String>,
    name: String,
    full_name: String,
    label: String,
}

/// `populateExcludeFields()`.
fn exclude_fields(
    engine: &FormEngine<'_, '_, '_>,
    _context: &ItemsProcessorContext<'_>,
    mut items: Array,
) -> Result<Array, Error> {
    let mut tables = Vec::new();
    for (table, schema) in engine.schemata() {
        let title = engine.sl(&schema.title())?;
        let title = if title.is_empty() || title == "0" {
            table.clone()
        } else {
            title
        };
        tables.push((title, table, schema));
    }
    tables.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    for (title, table, schema) in tables {
        if (!schema.ignores_root_level_restriction() && schema.root_level() == 1)
            || schema.is_admin_only()
        {
            continue;
        }
        let mut fields = Vec::new();
        for field in schema.fields() {
            let hidden_for_editors = field
                .definition
                .get(&Key::from("displayCond"))
                .is_some_and(|condition| to_string_if_scalar(condition) == "HIDE_FOR_NON_ADMINS");
            if field.supports_access_control() && !hidden_for_editors {
                let label = engine.sl(&field.label)?;
                fields.push(ExcludeField {
                    sort_label: format!("{title}:{label}"),
                    section: None,
                    name: field.name.clone(),
                    full_name: field.name.clone(),
                    label,
                });
            }
        }
        flex_form_exclude_fields(engine, &table, &title, &schema, &mut fields)?;
        fields.sort_by(|a, b| {
            let key = |field: &ExcludeField| field.sort_label.to_ascii_lowercase().into_bytes();
            key(a).cmp(&key(b))
        });
        for field in fields {
            let (header, header_label) = match &field.section {
                Some(section) => (section.clone(), section.clone()),
                None => (table.clone(), schema.title()),
            };
            if !items.contains_key(&Key::from(header.as_str())) {
                items.insert(
                    header.as_str(),
                    item(&[
                        ("label", Value::from(header_label)),
                        ("value", Value::from("--div--")),
                        (
                            "icon",
                            Value::from(engine.record_type_icon(&table, &Array::new())?),
                        ),
                    ]),
                );
            }
            items.push(item(&[
                (
                    "label",
                    Value::from(format!(
                        "{} ({})",
                        field.label.trim_end_matches(':'),
                        field.name
                    )),
                ),
                ("value", Value::from(format!("{table}:{}", field.full_name))),
                ("icon", Value::from("empty-empty")),
            ]));
        }
    }
    Ok(items)
}

fn to_string_if_scalar(value: &Value) -> String {
    match value {
        Value::Array(_) => String::new(),
        value => to_string(value),
    }
}

/// The exclude fields of the data structures in the TCA (`getRegisteredFlexForms()`).
fn flex_form_exclude_fields(
    engine: &FormEngine<'_, '_, '_>,
    table: &str,
    title: &str,
    schema: &typo3_backend_utility::TcaSchema,
    fields: &mut Vec<ExcludeField>,
) -> Result<(), Error> {
    let record_types: Vec<String> = if schema.supports_sub_schema() {
        array_of(schema.definition(), "types")
            .keys()
            .map(key_string)
            .filter(|record_type| schema.has_sub_schema(record_type))
            .collect()
    } else {
        Vec::new()
    };
    for field in schema.fields_of_type("flex") {
        let mut field_label = String::new();
        for key in std::iter::once("default").chain(record_types.iter().map(String::as_str)) {
            let sub_schema = schema
                .sub_schema(key)
                .filter(|_| schema.has_sub_schema(key));
            let label = match &sub_schema {
                Some(sub_schema) => match sub_schema.field(&field.name) {
                    Some(field) => field.label.clone(),
                    None => continue,
                },
                None => field.label.clone(),
            };
            let identifier = item(&[
                ("type", Value::from("tca")),
                ("tableName", Value::from(table)),
                ("fieldName", Value::from(field.name.as_str())),
                ("dataStructureKey", Value::from(key)),
            ]);
            let Some(data_structure) = engine
                .data_structure_by_identifier(&crate::shell::json(&Value::Array(identifier), 0))?
            else {
                continue;
            };
            if !label.is_empty() {
                field_label = engine.sl(&label)?;
            }
            let section = format!("{title} {field_label} {key}");
            for (sheet, configuration) in array_of(&data_structure, "sheets").iter() {
                let Value::Array(configuration) = configuration else {
                    continue;
                };
                let elements = configuration
                    .array_at(&["ROOT", "el"])
                    .cloned()
                    .unwrap_or_default();
                for (name, element) in elements.iter() {
                    let Value::Array(element) = element else {
                        continue;
                    };
                    if !crate::form_engine::filled(element, "exclude") {
                        continue;
                    }
                    let name = key_string(name);
                    let label = if crate::form_engine::filled(element, "label") {
                        engine.sl(&string_of(element, "label"))?
                    } else {
                        name.clone()
                    };
                    fields.push(ExcludeField {
                        sort_label: format!("{}:{label}", section.trim_matches([':', ' '])),
                        section: Some(section.trim_matches(':').to_string()),
                        full_name: format!("{};{key};{};{name}", field.name, key_string(sheet)),
                        name,
                        label,
                    });
                }
            }
        }
    }
    Ok(())
}

/// `populateExplicitAuthValues()`: the values of select fields with explicit permissions.
fn explicit_auth_values(
    engine: &FormEngine<'_, '_, '_>,
    _context: &ItemsProcessorContext<'_>,
    mut items: Array,
) -> Result<Array, Error> {
    for (table, schema) in engine.schemata() {
        for field in schema.fields_of_type("select") {
            if string_of(&field.configuration, "authMode") != "explicitAllow" {
                continue;
            }
            let mut options: Vec<(String, String)> = Vec::new();
            for option in array_of(&field.configuration, "items").values() {
                let Value::Array(option) = option else {
                    continue;
                };
                let value = string_of(option, "value");
                if value.is_empty() || value == "--div--" {
                    continue;
                }
                let label = engine.sl(&string_of(option, "label"))?;
                match options.iter_mut().find(|(existing, _)| *existing == value) {
                    Some((_, existing)) => *existing = label,
                    None => options.push((value, label)),
                }
            }
            if options.is_empty() {
                continue;
            }
            items.push(item(&[
                (
                    "label",
                    Value::from(format!(
                        "{}: {}",
                        engine.sl(&schema.title())?,
                        engine.sl(&field.label)?
                    )),
                ),
                ("value", Value::from("--div--")),
            ]));
            for (value, label) in options {
                items.push(item(&[
                    ("label", Value::from(label)),
                    (
                        "value",
                        Value::from(format!(
                            "{table}:{}:{}",
                            field.name,
                            value.replace([':', '|', ','], "")
                        )),
                    ),
                    ("icon", Value::from("status-status-permission-granted")),
                ]));
            }
        }
    }
    Ok(items)
}

/// `populateCustomPermissionOptions()`: `$GLOBALS['TYPO3_CONF_VARS']['BE']['customPermOptions']`.
fn custom_permission_options(
    engine: &FormEngine<'_, '_, '_>,
    _context: &ItemsProcessorContext<'_>,
    mut items: Array,
) -> Result<Array, Error> {
    let options = match engine.shell.scope.backend.be(&["customPermOptions"]) {
        Some(Value::Array(options)) => options.clone(),
        _ => return Ok(items),
    };
    let registry = engine.shell.scope.backend.icon_factory.registry();
    for (key, option) in options.iter() {
        let Value::Array(option) = option else {
            continue;
        };
        let option_items = array_of(option, "items");
        if option_items.is_empty() {
            continue;
        }
        items.push(item(&[
            (
                "label",
                Value::from(engine.sl(&string_of(option, "header"))?),
            ),
            ("value", Value::from("--div--")),
        ]));
        for (item_key, configuration) in option_items.iter() {
            let text = |index: i64| match configuration {
                Value::Array(configuration) => configuration
                    .get(&Key::Int(index))
                    .map(to_string)
                    .unwrap_or_default(),
                _ => String::new(),
            };
            let icon = match text(1) {
                icon if !icon.is_empty() && registry.is_registered(&icon) => icon,
                _ => "empty-empty".into(),
            };
            items.push(item(&[
                ("label", Value::from(engine.sl(&text(0))?)),
                (
                    "value",
                    Value::from(format!(
                        "{}:{}",
                        key_string(key),
                        key_string(item_key).replace([':', '|', ','], "")
                    )),
                ),
                ("icon", Value::from(icon)),
                ("description", Value::from(engine.sl(&text(2))?)),
            ]));
        }
    }
    Ok(items)
}

/// `populateFileStorages()`: the storages of the user.
fn file_storages(
    engine: &FormEngine<'_, '_, '_>,
    _context: &ItemsProcessorContext<'_>,
    mut items: Array,
) -> Result<Array, Error> {
    for storage in engine.fal()?.file_storages()? {
        items.push(item(&[
            ("label", Value::from(storage.name())),
            ("value", Value::Int(storage.uid())),
            ("icon", Value::from("mimetypes-x-sys_file_storage")),
        ]));
    }
    Ok(items)
}

/// `populateAvailableCategoryFields()`: the category fields of the configured table.
fn available_category_fields(
    engine: &FormEngine<'_, '_, '_>,
    context: &ItemsProcessorContext<'_>,
    mut items: Array,
) -> Result<Array, Error> {
    let table = context
        .config
        .at(&["itemsProcConfig", "table"])
        .map(to_string)
        .unwrap_or_default();
    if table.is_empty() {
        return Err(Error::exception(
            "UnexpectedValueException",
            1627565458,
            "No table to search for category fields given.",
        ));
    }
    let Some(schema) = engine.utility.schema(&table) else {
        return Err(Error::exception(
            "RuntimeException",
            1627565459,
            format!(
                "Given table {table} does not define any valid schema to search for category fields."
            ),
        ));
    };
    let mut allowed: Vec<String> = context
        .config
        .array_at(&["itemsProcConfig", "allowedRelationships"])
        .map(|relationships| relationships.values().map(to_string).collect())
        .unwrap_or_default();
    if allowed.is_empty() {
        allowed.push("manyToMany".into());
    }
    for field in schema.fields_of_type("category") {
        if allowed.contains(&string_of(&field.configuration, "relationship")) {
            items.push(item(&[
                ("label", Value::from(engine.sl(&field.label)?)),
                ("value", Value::from(field.name.as_str())),
            ]));
        }
    }
    Ok(items)
}

/// `populateAvailableSystemLanguagesForBackend()`: the languages with a language pack first.
fn system_languages(
    engine: &FormEngine<'_, '_, '_>,
    _context: &ItemsProcessorContext<'_>,
    _items: Array,
) -> Result<Array, Error> {
    let scope = engine.shell.scope;
    let configuration = &scope.backend.configuration;
    let mut active = vec!["en".to_string()];
    active.extend(
        array_of(&configuration.lang, "availableLocales")
            .values()
            .map(to_string),
    );
    let mut installed = Array::new();
    let mut unavailable = Vec::new();
    for (language, name) in scope.backend.localization.locales.languages() {
        let is_available = active.contains(language)
            || scope
                .instance
                .environment
                .is_dir(&format!("{}/{language}", configuration.labels_path));
        let entry = item(&[
            ("label", Value::from(name.as_str())),
            ("value", Value::from(language.as_str())),
            (
                "group",
                Value::from(if is_available {
                    "installed"
                } else {
                    "unavailable"
                }),
            ),
        ]);
        if is_available {
            installed.push(entry);
        } else {
            unavailable.push(entry);
        }
    }
    for entry in unavailable {
        installed.push(entry);
    }
    Ok(installed)
}

/// `populateAvailableSiteLanguages()`: the languages of all sites.
fn site_languages(
    engine: &FormEngine<'_, '_, '_>,
    context: &ItemsProcessorContext<'_>,
    mut items: Array,
) -> Result<Array, Error> {
    let mut languages: std::collections::BTreeMap<i64, (String, String)> =
        std::collections::BTreeMap::new();
    for site in engine.shell.scope.instance.sites().sites.values() {
        for language in site.languages.values() {
            let label = format!("{} [Site: {}]", language.title, site.identifier);
            languages
                .entry(language.language_id)
                .and_modify(|(labels, _)| labels.push_str(&format!(", {label}")))
                .or_insert_with(|| (label, language.flag_identifier.clone()));
        }
    }
    if languages.is_empty() {
        let pid = context
            .row
            .get(&Key::from("pid"))
            .map(crate::php::to_int)
            .unwrap_or(0);
        for (id, language) in BackendSite::Null.available_languages(engine.shell, false, pid)? {
            languages.insert(id, (language.title, language.flag_identifier));
        }
    }
    for (id, (label, flag)) in languages {
        items.push(item(&[
            ("label", Value::from(label)),
            ("value", Value::Int(id)),
            ("icon", Value::from(flag)),
        ]));
    }
    Ok(items)
}

/// `allowedProvidersItemsProcFunc()` with the MFA providers of the core.
fn mfa_providers(
    _engine: &FormEngine<'_, '_, '_>,
    _context: &ItemsProcessorContext<'_>,
    mut items: Array,
) -> Result<Array, Error> {
    for (identifier, label, icon) in [
        ("totp", "totp", "actions-qrcode"),
        ("recovery-codes", "recoveryCodes", "content-text-columns"),
    ] {
        let label = |key: &str| {
            Value::from(format!(
                "LLL:EXT:core/Resources/Private/Language/locallang_mfa_provider.xlf:{label}.{key}"
            ))
        };
        items.push(item(&[
            ("label", label("title")),
            ("value", Value::from(identifier)),
            ("icon", Value::from(icon)),
            ("description", label("description")),
        ]));
    }
    Ok(items)
}
