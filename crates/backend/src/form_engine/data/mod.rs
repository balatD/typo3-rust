//! `FormDataCompiler` with the `TcaDatabaseRecord` group: the providers configured in
//! `$GLOBALS['TYPO3_CONF_VARS']['SYS']['formEngine']['formDataGroup']['tcaDatabaseRecord']`, run
//! in their dependency order (`OrderedProviderList`).

mod database;
mod display_conditions;
mod flex;
mod items;
pub(crate) mod relations;
pub(crate) mod site;
mod tca;
mod user_settings;

pub(crate) use items::{backend_layout_items, col_pos_list_items, quote_database_identifiers};

use std::rc::Rc;

use typo3_php::{Array, Key, Value};

use super::{FormData, FormEngine};
use crate::Error;
use crate::page_context::BackendSite;

/// The input of `FormDataCompiler::compile()`.
pub(crate) struct CompilerInput {
    pub table: String,
    /// An integer or a `NEW...` id.
    pub vanilla_uid: Value,
    pub command: String,
    pub return_url: Option<String>,
    pub default_values: Option<Array>,
    pub override_values: Option<Array>,
    /// Further keys of the result array (inline and flex form contexts).
    pub extra: Array,
}

const PROVIDER_NAMESPACE: &str = "TYPO3\\CMS\\Backend\\Form\\FormDataProvider\\";

impl FormEngine<'_, '_, '_> {
    /// `FormDataCompiler::compile($input, TcaDatabaseRecord)`.
    pub(crate) fn compile(&self, input: CompilerInput) -> Result<FormData, Error> {
        self.compile_group(input, "tcaDatabaseRecord")
    }

    /// `FormDataCompiler::compile()` with the providers of the given `formDataGroup`.
    pub(crate) fn compile_group(
        &self,
        input: CompilerInput,
        group: &str,
    ) -> Result<FormData, Error> {
        let mut form_data = initialize_form_data(input)?;
        self.run_providers(&mut form_data, group)?;
        Ok(form_data)
    }

    /// `FormDataCompiler::compile($input, OnTheFly)` with the class names of the providers.
    pub(crate) fn compile_with_providers(
        &self,
        input: CompilerInput,
        providers: &[&str],
    ) -> Result<FormData, Error> {
        let mut form_data = initialize_form_data(input)?;
        for provider in providers {
            self.run_provider(provider, &mut form_data)?;
        }
        Ok(form_data)
    }

    /// `OrderedProviderList::compile()` of a form data group.
    pub(crate) fn run_providers(&self, result: &mut FormData, group: &str) -> Result<(), Error> {
        let Some(Value::Array(configured)) =
            self.sys(&["formEngine", "formDataGroup", group]).cloned()
        else {
            return Err(Error::unsupported(format!("the form data group {group}")));
        };
        // DependencyOrderingService with "depends" as the "after" relation
        let mut items = Array::new();
        for (class, configuration) in configured.iter() {
            let mut item = Array::new();
            if let Value::Array(configuration) = configuration {
                for (name, value) in configuration.iter() {
                    match crate::php::key_string(name).as_str() {
                        "depends" => item.insert("after", value.clone()),
                        _ => item.insert(name.clone(), value.clone()),
                    }
                }
            }
            items.insert(class.clone(), Value::Array(item));
        }
        let order = typo3_page_renderer::ordering::order_by_dependencies(&items)
            .map_err(crate::page::page_renderer_error)?;
        for class in order {
            if let Some(Value::Array(configuration)) = configured.get(&class)
                && matches!(
                    configuration.get(&Key::from("disabled")),
                    Some(Value::Bool(true))
                )
            {
                continue;
            }
            let class = crate::php::key_string(&class);
            match class.strip_prefix(PROVIDER_NAMESPACE) {
                Some(provider) => self.run_provider(provider, result)?,
                None => self.run_provider_of_extension(&class, result)?,
            }
        }
        Ok(())
    }

    fn run_provider_of_extension(&self, class: &str, r: &mut FormData) -> Result<(), Error> {
        let registry = &self.shell.scope.instance.extbase().registry;
        let provider = registry.form_data_provider(class);
        let provider = provider.map_err(crate::extbase::from_extbase_error)?;
        crate::extbase::with_extbase(self.shell, |extbase| provider(extbase, &mut r.data))
    }

    fn run_provider(&self, provider: &str, r: &mut FormData) -> Result<(), Error> {
        match provider {
            "ReturnUrl" => self.return_url(r),
            "InitializeProcessedTca" => self.initialize_processed_tca(r),
            "SiteDatabaseEditRow" => self.site_database_edit_row(r),
            "SiteTcaInline" => self.site_tca_inline(r),
            "TcaSiteLanguage" => self.tca_site_language(r),
            "DatabaseEditRow" => self.database_edit_row(r),
            "DatabaseParentPageRow" => self.database_parent_page_row(r),
            "DatabaseDefaultLanguagePageRow" => self.database_default_language_page_row(r),
            "DatabaseUserPermissionCheck" => self.database_user_permission_check(r),
            "DatabaseEffectivePid" => self.database_effective_pid(r),
            "DatabasePageRootline" => self.database_page_rootline(r),
            "UserTsConfig" => self.user_ts_config(r),
            "PageTsConfig" => self.page_ts_config(r),
            "InlineOverrideChildTca" => self.inline_override_child_tca(r),
            "DatabaseRowInitializeNew" => self.database_row_initialize_new(r),
            "DatabaseUniqueUidNewRow" => self.database_unique_uid_new_row(r),
            "DatabaseRowDefaultValues" => self.database_row_default_values(r),
            "DatabaseRecordOverrideValues" => self.database_record_override_values(r),
            "SiteResolving" => self.site_resolving(r),
            "DatabaseSystemLanguageRows" => self.database_system_language_rows(r),
            "DatabasePageLanguageOverlayRows" => self.database_page_language_overlay_rows(r),
            "DatabaseLanguageRows" => self.database_language_rows(r),
            "DatabaseRowDefaultAsReadonly" => self.database_row_default_as_readonly(r),
            "DatabaseRecordTypeValue" => self.database_record_type_value(r),
            "PageTsConfigMerged" => self.page_ts_config_merged(r),
            "TcaColumnsOverrides" => self.tca_columns_overrides(r),
            "TcaTypesCtrlOverrides" => self.tca_types_ctrl_overrides(r),
            "DatabaseRowDateTimeFields" => self.database_row_date_time_fields(r),
            "TcaInlineExpandCollapseState" => self.tca_inline_expand_collapse_state(r),
            "TcaColumnsProcessCommon" => self.tca_columns_process_common(r),
            "TcaColumnsProcessRecordTitle" => self.tca_columns_process_record_title(r),
            "TcaColumnsProcessPlaceholders" => self.tca_columns_process_placeholders(r),
            "TcaColumnsProcessShowitem" => self.tca_columns_process_showitem(r),
            "TcaColumnsRemoveUnused" => self.tca_columns_remove_unused(r),
            "TcaCountry" => self.tca_country(r),
            "TcaLanguage" => self.tca_language(r),
            "TcaColumnsProcessFieldLabels" => self.tca_columns_process_field_labels(r),
            "TcaColumnsProcessFieldDescriptions" => self.tca_columns_process_field_descriptions(r),
            "TcaFlexPrepare" => self.tca_flex_prepare(r),
            "TcaFlexProcess" => self.tca_flex_process(r),
            "TcaText" => self.tca_text(r),
            "TcaJson" => self.tca_json(r),
            "TcaUuid" => self.tca_uuid(r),
            "TcaRadioItems" => self.tca_radio_items(r),
            "TcaCheckboxItems" => self.tca_checkbox_items(r),
            "TcaSlug" => self.tca_slug(r),
            "TcaGroup" => self.tca_group(r),
            "TcaFolder" => self.tca_folder(r),
            "TcaSelectItems" => self.tca_select_items(r),
            "TcaTtContentCtypeItemsRestrictionByBackendLayout" => {
                self.tca_tt_content_ctype_items_restriction(r)
            }
            "TcaTtContentColPosItemsRestrictionByBackendLayout" => {
                self.tca_tt_content_col_pos_items_restriction(r)
            }
            "TcaSelectTreeItems" => self.tca_select_tree_items(r),
            "TcaCategory" => self.tca_category(r),
            "TcaColumnsRemoveEmptyRelations" => self.tca_columns_remove_empty_relations(r),
            "TcaTablePermission" => self.tca_table_permission(r),
            "TcaInlineConfiguration" => self.tca_inline_configuration(r),
            "TcaInline" => self.tca_inline(r),
            "TcaFiles" => self.tca_files(r),
            "TcaShortcut" => self.tca_shortcut(r),
            "TcaInputPlaceholders" => self.tca_input_placeholders(r),
            "TcaInlineIsOnSymmetricSide" => self.tca_inline_is_on_symmetric_side(r),
            "TcaRecordTitle" => self.tca_record_title(r),
            "EvaluateDisplayConditions" => self.evaluate_display_conditions(r),
            "UserSettingsDatabaseEditRow" => self.user_settings_database_edit_row(r),
            "UserSettingsDisabledFields" => self.user_settings_disabled_fields(r),
            "UserSettingsOverrideFields" => self.user_settings_override_fields(r),
            "SystemMaintainerAsReadonly" => self.system_maintainer_as_readonly(r),
            other => Err(Error::unsupported(format!(
                "the form data provider {PROVIDER_NAMESPACE}{other}"
            ))),
        }
    }
}

/// The checked input in the result array of the providers.
fn initialize_form_data(input: CompilerInput) -> Result<FormData, Error> {
    let mut result = initialize_result_array();
    if input.table.is_empty() {
        return Err(Error::exception(
            "InvalidArgumentException",
            1437654409,
            "No $tableName given",
        ));
    }
    let is_new_id = matches!(&input.vanilla_uid, Value::String(s) if s.starts_with(b"NEW"));
    if !typo3_backend_utility::php::can_be_interpreted_as_integer(&input.vanilla_uid) && !is_new_id
    {
        return Err(Error::exception(
            "InvalidArgumentException",
            1437654247,
            "$vanillaUid is not an integer or \"NEW...\" string ID",
        ));
    }
    if input.command != "edit" && input.command != "new" {
        return Err(Error::exception(
            "InvalidArgumentException",
            1437653136,
            "Command must be either \"edit\" or \"new\"",
        ));
    }
    if input.command == "edit" && crate::php::to_int(&input.vanilla_uid) < 0 {
        return Err(Error::exception(
            "InvalidArgumentException",
            1437654332,
            "Negative $vanillaUid is not supported with $command=\"edit",
        ));
    }
    result.insert("command", input.command.as_str());
    result.insert("tableName", input.table.as_str());
    result.insert("vanillaUid", input.vanilla_uid);
    if let Some(return_url) = input.return_url {
        result.insert("returnUrl", return_url);
    }
    if let Some(default_values) = input.default_values {
        result.insert("defaultValues", default_values);
    }
    if let Some(override_values) = input.override_values {
        result.insert("overrideValues", override_values);
    }
    for (key, value) in input.extra.iter() {
        result.insert(key.clone(), value.clone());
    }
    Ok(FormData {
        data: result,
        site: Rc::new(BackendSite::Null),
    })
}

/// `FormDataCompiler::initializeResultArray()` without the objects (request, site, schema
/// collection, full TCA).
fn initialize_result_array() -> Array {
    let mut result = Array::new();
    result.insert("command", "");
    result.insert("tableName", "");
    result.insert("vanillaUid", 0);
    result.insert("returnUrl", Value::Null);
    result.insert("recordTitle", "");
    result.insert("parentPageRow", Value::Null);
    result.insert("defaultLanguagePageRow", Value::Null);
    result.insert("neighborRow", Value::Null);
    result.insert("databaseRow", Array::new());
    result.insert("effectivePid", 0);
    result.insert("rootline", Array::new());
    result.insert("userPermissionOnPage", 0);
    result.insert("userTsConfig", Array::new());
    result.insert("pageTsConfig", Array::new());
    result.insert("systemLanguageRows", Array::new());
    result.insert("pageLanguageOverlayRows", Array::new());
    result.insert("defaultLanguageRow", Value::Null);
    result.insert("sourceLanguageRow", Value::Null);
    result.insert("defaultLanguageDiffRow", Value::Null);
    result.insert("additionalLanguageRows", Array::new());
    result.insert("recordTypeValue", "");
    result.insert("processedTca", Array::new());
    result.insert("columnsToProcess", Array::new());
    result.insert("disabledWizards", false);
    result.insert("flexParentDatabaseRow", Array::new());
    result.insert("flexSectionContainerPreparation", Array::new());
    result.insert("selectTreeCompileItems", false);
    result.insert("inlineExpandCollapseStateArray", Array::new());
    result.insert("inlineFirstPid", Value::Null);
    result.insert("inlineParentConfig", Array::new());
    result.insert("isInlineChild", false);
    result.insert("isInlineChildExpanded", false);
    result.insert("isInlineAjaxOpeningContext", false);
    result.insert("inlineParentUid", "");
    result.insert("inlineParentRecordType", "");
    result.insert("inlineParentTableName", "");
    result.insert("inlineParentFieldName", "");
    result.insert("inlineTopMostParentUid", "");
    result.insert("inlineTopMostParentTableName", "");
    result.insert("inlineTopMostParentFieldName", "");
    result.insert("isOnSymmetricSide", false);
    result.insert("inlineChildChildUid", Value::Null);
    result.insert(
        "isInlineDefaultLanguageRecordInLocalizedParentContext",
        false,
    );
    result.insert("inlineResolveExistingChildren", true);
    result.insert("inlineCompileExistingChildren", true);
    result.insert("elementBaseName", "");
    result.insert("tabAndInlineStack", Array::new());
    result.insert("inlineData", Array::new());
    result.insert("inlineStructure", Array::new());
    result.insert("overrideValues", Array::new());
    result.insert("defaultValues", Array::new());
    result.insert("renderData", Array::new());
    result.insert("customData", Array::new());
    result
}

/// `GeneralUtility::trimExplode()`.
pub(crate) fn trim_explode(delimiter: &str, value: &str, remove_empty: bool) -> Vec<String> {
    typo3_backend_utility::php::trim_explode(delimiter, value, remove_empty)
}

/// `GeneralUtility::trimExplode()` with a limit.
pub(crate) fn trim_explode_limit(
    delimiter: &str,
    value: &str,
    remove_empty: bool,
    limit: usize,
) -> Vec<String> {
    value
        .splitn(limit.max(1), delimiter)
        .map(|part| {
            part.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B'])
                .to_string()
        })
        .filter(|part| !remove_empty || !part.is_empty())
        .collect()
}
