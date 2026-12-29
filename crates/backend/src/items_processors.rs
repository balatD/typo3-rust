//! The `itemsProcFunc`s of the core TCA (`TcaItemsProcessorFunctions`,
//! `TcaSystemLanguageCollector`, `BackendLayoutView`) for the labels of field values
//! (`SchemaLabelResolver`): labels and values only, without the dividers, icons and sorting the
//! selectors of FormEngine show.

use typo3_authentication::mfa::Provider;
use typo3_backend_utility::php::{get, get_int, get_string};
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Value};

use typo3_extbase::ItemsField;

use crate::Error;
use crate::form_engine::FormEngine;
use crate::form_engine::data::{backend_layout_items, col_pos_list_items};
use crate::items_processor::ItemsProcessorContext;
use crate::shell::Shell;

fn push(items: &mut Array, label: impl Into<Value>, value: impl Into<Value>) {
    let item: Array = [("label", label.into()), ("value", value.into())]
        .into_iter()
        .collect();
    items.push(item);
}

/// The processed items of a field; `None` for functions that are not ported.
pub(crate) fn process(
    shell: &Shell<'_, '_>,
    table: &str,
    field: &str,
    row: &Array,
    items: &Array,
) -> Result<Option<Array>, Error> {
    let utility = shell.utility();
    let configuration = utility
        .schema(table)
        .and_then(|schema| schema.field(field).map(|field| field.configuration.clone()))
        .unwrap_or_default();
    if get(&configuration, "itemsProcessors").is_some_and(Value::to_bool) {
        return Ok(None);
    }
    let function = get_string(&configuration, "itemsProcFunc");
    let Some((class, method)) = function.rsplit_once("->") else {
        return Ok(None);
    };
    let class = class.rsplit('\\').next().unwrap_or_default();
    let mut items = items.clone();
    match (class, method) {
        ("BackendLayoutView", _) => {
            let engine = FormEngine::new(shell);
            let context = ItemsProcessorContext {
                table,
                field,
                row,
                config: &configuration,
            };
            return match method {
                "addBackendLayoutItems" => backend_layout_items(&engine, &context, items),
                "colPosListItemProcFunc" => col_pos_list_items(&engine, &context, items),
                _ => return Ok(None),
            }
            .map(Some);
        }
        ("TcaItemsProcessorFunctions", "populateAvailableTables") => {
            for schema in utility.schemas() {
                if !schema.is_admin_only() {
                    push(&mut items, schema.title(), schema.table());
                }
            }
        }
        ("TcaItemsProcessorFunctions", "populateAvailablePageTypes") => {
            let types = utility
                .schema("pages")
                .and_then(|schema| {
                    schema
                        .field(&schema.type_field()?)
                        .and_then(|field| field.configuration.array_at(&["items"]).cloned())
                })
                .unwrap_or_default();
            for item in types.values() {
                if let Value::Array(item) = item
                    && get(item, "value").is_some_and(Value::to_bool)
                    && get_string(item, "value") != "--div--"
                {
                    push(
                        &mut items,
                        get_string(item, "label"),
                        get_string(item, "value"),
                    );
                }
            }
        }
        ("TcaItemsProcessorFunctions", "populateAvailableUserModules") => {
            let registry = &shell.scope.backend.modules;
            for module in registry.modules().filter(|module| module.access == "user") {
                let mut label = shell.sl(&module.title)?;
                let mut parent = registry.parent(&module.identifier);
                while let Some(module) = parent.and_then(|parent| registry.module(parent)) {
                    label = format!("{} > {label}", shell.sl(&module.title)?);
                    parent = registry.parent(&module.identifier);
                }
                push(&mut items, label, module.identifier.as_str());
            }
        }
        ("TcaItemsProcessorFunctions", "populateExcludeFields") => {
            if get_string(row, field).contains(';') {
                return Err(Error::unsupported("the exclude fields of flex forms"));
            }
            for schema in utility.schemas() {
                for field in schema.fields() {
                    if !field.supports_access_control() {
                        continue;
                    }
                    let label = shell.sl(&field.label)?;
                    push(
                        &mut items,
                        format!("{} ({})", label.trim_end_matches(':'), field.name),
                        format!("{}:{}", schema.table(), field.name),
                    );
                }
            }
        }
        ("TcaItemsProcessorFunctions", "populateExplicitAuthValues") => {
            for schema in utility.schemas() {
                for field in schema.fields_of_type("select") {
                    if get_string(&field.configuration, "authMode") != "explicitAllow" {
                        continue;
                    }
                    for item in field
                        .configuration
                        .array_at(&["items"])
                        .cloned()
                        .unwrap_or_default()
                        .values()
                    {
                        let Value::Array(item) = item else {
                            continue;
                        };
                        let value = get_string(item, "value");
                        if value.is_empty() || value == "--div--" {
                            continue;
                        }
                        push(
                            &mut items,
                            shell.sl(&get_string(item, "label"))?,
                            format!(
                                "{}:{}:{}",
                                schema.table(),
                                field.name,
                                value.replace([':', '|', ','], "")
                            ),
                        );
                    }
                }
            }
        }
        ("TcaItemsProcessorFunctions", "populateCustomPermissionOptions") => {
            if shell
                .scope
                .backend
                .be(&["customPermOptions"])
                .is_some_and(Value::to_bool)
            {
                return Ok(None);
            }
        }
        ("TcaItemsProcessorFunctions", "populateFileStorages") => {
            let fal = crate::fal::fal(shell)?;
            for storage in fal.file_storages()? {
                push(&mut items, storage.name(), storage.uid());
            }
        }
        ("TcaItemsProcessorFunctions", "populateAvailableCategoryFields") => {
            let table = configuration
                .at(&["itemsProcConfig", "table"])
                .map(crate::php::to_string)
                .unwrap_or_default();
            if configuration
                .at(&["itemsProcConfig", "allowedRelationships"])
                .is_some()
            {
                return Ok(None);
            }
            let Some(schema) = utility.schema(&table) else {
                return Ok(None);
            };
            for field in schema.fields_of_type("category") {
                if get_string(&field.configuration, "relationship") == "manyToMany" {
                    push(&mut items, shell.sl(&field.label)?, field.name.as_str());
                }
            }
        }
        ("TcaSystemLanguageCollector", "populateAvailableSystemLanguagesForBackend") => {
            items = Array::new();
            for (key, name) in shell.scope.backend.localization.locales.languages() {
                push(&mut items, name.as_str(), key.as_str());
            }
        }
        ("TcaSystemLanguageCollector", "populateAvailableSiteLanguages") => {
            let mut languages: std::collections::BTreeMap<i64, String> = Default::default();
            for site in shell.scope.instance.sites().sites.values() {
                for language in site.languages.values() {
                    let label = format!("{} [Site: {}]", language.title, site.identifier);
                    languages
                        .entry(language.language_id)
                        .and_modify(|labels| {
                            labels.push_str(", ");
                            labels.push_str(&label);
                        })
                        .or_insert(label);
                }
            }
            if languages.is_empty() {
                let page = get_int(row, "pid");
                for (id, language) in crate::page_context::BackendSite::Null
                    .available_languages(shell, false, page)?
                {
                    languages.insert(id, language.title);
                }
            }
            for (id, label) in languages {
                push(&mut items, label, id);
            }
        }
        ("MfaProviderRegistry", "allowedProvidersItemsProcFunc") => {
            for provider in Provider::ALL {
                push(&mut items, provider.label("title"), provider.identifier());
            }
        }
        _ => return of_extension(shell, &function, &configuration, row, items),
    }
    Ok(Some(items))
}

/// The items by the function of an extension; `None` without its Rust code.
pub(crate) fn of_extension(
    shell: &Shell<'_, '_>,
    function: &str,
    config: &Array,
    row: &Array,
    items: Array,
) -> Result<Option<Array>, Error> {
    let registry = &shell.scope.instance.extbase().registry;
    let Some(process) = registry.items_processor(function) else {
        return Ok(None);
    };
    crate::extbase::with_extbase(shell, |extbase| {
        process(extbase, &ItemsField { config, row }, items)
    })
    .map(Some)
}

/// The title of a record by the `label_userFunc` of an extension; `None` without its Rust code.
pub(crate) fn label_of_extension(
    shell: &Shell<'_, '_>,
    function: &str,
    table: &str,
    row: &Array,
) -> Result<Option<String>, Error> {
    let registry = &shell.scope.instance.extbase().registry;
    let Some(label) = registry.record_label(function) else {
        return Ok(None);
    };
    crate::extbase::with_extbase(shell, |extbase| label(extbase, table, row)).map(Some)
}
