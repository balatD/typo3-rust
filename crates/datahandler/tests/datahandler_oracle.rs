//! The DataHandler scenarios of the upstream functional tests, replayed against the recordings
//! of `oracle/DataHandlerOracleTest.php`: one test per scenario group. Tests listed in
//! `known_failures.txt` are expected to differ; `cargo test -p typo3-datahandler --test
//! datahandler_oracle -- --ignored --nocapture summary` prints the pass rate per group and,
//! with `DATAHANDLER_ORACLE_BLESS=1`, rewrites the list.

mod oracle;

macro_rules! group {
    ($name:ident, $group:literal) => {
        #[test]
        fn $name() {
            oracle::check_group($group);
        }
    };
}

group!(category_many_to_many_modify, "CategoryManyToMany-Modify");
group!(category_one_to_many_modify, "CategoryOneToMany-Modify");
group!(category_one_to_one_modify, "CategoryOneToOne-Modify");
group!(columns_overrides, "ColumnsOverrides");
group!(
    data_handler_always_allow_live_edit_workspace,
    "DataHandler-AlwaysAllowLiveEditWorkspace"
);
group!(
    data_handler_checkbox_validation,
    "DataHandler-CheckboxValidation"
);
group!(
    data_handler_clear_cache_queue,
    "DataHandler-ClearCacheQueue"
);
group!(
    data_handler_copy_page_with_bidirectional_mm,
    "DataHandler-CopyPageWithBidirectionalMM"
);
group!(data_handler_copy_record, "DataHandler-CopyRecord");
group!(data_handler_correlation_id, "DataHandler-CorrelationId");
group!(data_handler_datetime, "DataHandler-Datetime");
group!(data_handler_datetime_legacy, "DataHandler-DatetimeLegacy");
group!(data_handler_default_values, "DataHandler-DefaultValues");
group!(data_handler_delete_action, "DataHandler-DeleteAction");
group!(data_handler_delete_page, "DataHandler-DeletePage");
group!(data_handler_exclude_columns, "DataHandler-ExcludeColumns");
group!(
    data_handler_file_reference_hidden_field,
    "DataHandler-FileReferenceHiddenField"
);
group!(data_handler_hook, "DataHandler-Hook");
group!(
    data_handler_inline_child_language,
    "DataHandler-InlineChildLanguage"
);
group!(
    data_handler_integer_column_sanitization,
    "DataHandler-IntegerColumnSanitization"
);
group!(
    data_handler_items_processor_failure,
    "DataHandler-ItemsProcessorFailure"
);
group!(data_handler_localize_record, "DataHandler-LocalizeRecord");
group!(
    data_handler_localize_record_access,
    "DataHandler-LocalizeRecordAccess"
);
group!(
    data_handler_monoglot_inline_child_copy_origin,
    "DataHandler-MonoglotInlineChildCopyOrigin"
);
group!(
    data_handler_monoglot_inline_child_removed_from_default_record,
    "DataHandler-MonoglotInlineChildRemovedFromDefaultRecord"
);
group!(data_handler_move_action, "DataHandler-MoveAction");
group!(
    data_handler_move_unique_fields_history,
    "DataHandler-MoveUniqueFieldsHistory"
);
group!(
    data_handler_new_record_outside_site,
    "DataHandler-NewRecordOutsideSite"
);
group!(
    data_handler_new_record_without_resolvable_pid,
    "DataHandler-NewRecordWithoutResolvablePid"
);
group!(
    data_handler_new_translation_of_new_record,
    "DataHandler-NewTranslationOfNewRecord"
);
group!(data_handler_page_permission, "DataHandler-PagePermission");
group!(
    data_handler_page_translation_fe_group,
    "DataHandler-PageTranslationFeGroup"
);
group!(data_handler_security, "DataHandler-Security");
group!(data_handler_select_check_box, "DataHandler-SelectCheckBox");
group!(data_handler_slug_unique, "DataHandler-SlugUnique");
group!(data_handler_switch_doktype, "DataHandler-SwitchDoktype");
group!(
    data_handler_translation_diff_source,
    "DataHandler-TranslationDiffSource"
);
group!(
    data_handler_translation_diff_source_language_fields,
    "DataHandler-TranslationDiffSourceLanguageFields"
);
group!(
    data_handler_translation_switched_to_default_language,
    "DataHandler-TranslationSwitchedToDefaultLanguage"
);
group!(data_handler_undelete_record, "DataHandler-UndeleteRecord");
group!(fal_modify, "FAL-Modify");
group!(flex_modify, "Flex-Modify");
group!(flexform_action, "Flexform-Action");
group!(flexform_irre_action, "FlexformIrre-Action");
group!(flex_section_container_modify, "FlexSectionContainer-Modify");
group!(group_modify, "Group-Modify");
group!(irre_csv_modify, "IrreCsv-Modify");
group!(
    irre_foreign_field_inline_localize_synchronize,
    "IrreForeignField-InlineLocalizeSynchronize"
);
group!(irre_foreign_field_modify, "IrreForeignField-Modify");
group!(
    localization_synchronized_translation_field,
    "Localization-SynchronizedTranslationField"
);
group!(many_to_many_modify, "ManyToMany-Modify");
// A scenario of the port: records with a uid that is given (`suggestedInsertUids`).
group!(oracle_suggested_uid, "Oracle-SuggestedUid");
group!(regular_check_value, "Regular-CheckValue");
group!(
    regular_check_value_for_checkboxes,
    "Regular-CheckValueForCheckboxes"
);
group!(
    regular_check_value_for_select,
    "Regular-CheckValueForSelect"
);
group!(regular_min_value, "Regular-MinValue");
group!(regular_modify, "Regular-Modify");
group!(regular_multi_site, "Regular-MultiSite");
group!(regular_pages_ts_config_guard, "Regular-PagesTsConfigGuard");
group!(regular_free_mode_modify, "RegularFreeMode-Modify");
group!(regular_localize_modify, "RegularLocalize-Modify");
group!(select_modify, "Select-Modify");
group!(select_flex_modify, "SelectFlex-Modify");
group!(type_specific_tca_defaults, "TypeSpecificTcaDefaults");
group!(unique_value_modify, "UniqueValue-Modify");
group!(uuid_modify, "Uuid-Modify");

#[test]
fn every_fixture_has_a_test() {
    let source = include_str!("datahandler_oracle.rs");
    for group in oracle::groups() {
        assert!(
            source.contains(&format!("\"{group}\"")),
            "no test for {group}"
        );
    }
}

/// A recording the port does not reproduce is reported as failure.
#[test]
fn a_changed_recording_fails() {
    let failed = oracle::replay_with_tampered_result("DataHandler-CorrelationId");
    assert!(failed.is_some(), "a tampered recording must not pass");
}

#[test]
#[ignore = "prints the pass rate of all groups"]
fn summary() {
    oracle::summary();
}
