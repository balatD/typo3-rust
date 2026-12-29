//! The providers preparing the columns of the record type: `TcaColumnsOverrides`,
//! `TcaTypesCtrlOverrides`, `TcaInlineExpandCollapseState`, the `TcaColumnsProcess*` providers
//! collecting the columns to process with their labels and descriptions,
//! `TcaColumnsRemoveUnused`, the value providers `TcaText`, `TcaJson`, `TcaUuid`, `TcaSlug`,
//! `TcaShortcut`, and `TcaRecordTitle`.

use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use super::{trim_explode, trim_explode_limit};
use crate::Error;
use crate::form_engine::{FormData, FormEngine, array_of, key_string, string_of};
use crate::php::{to_int, to_string};

impl FormEngine<'_, '_, '_> {
    /// `TcaColumnsOverrides`.
    pub(super) fn tca_columns_overrides(&self, r: &mut FormData) -> Result<(), Error> {
        let record_type = r.string(&["recordTypeValue"]);
        let Some(Value::Array(overrides)) = r
            .at(&["processedTca", "types", &record_type, "columnsOverrides"])
            .cloned()
        else {
            return Ok(());
        };
        let columns = r.array(&["processedTca", "columns"]);
        r.set(
            &["processedTca", "columns"],
            typo3_php::standard::array_replace_recursive(&columns, &overrides),
        );
        if r.command() == "new" {
            let table = r.table();
            let table_with_dot = format!("{table}.");
            for (field, configuration) in overrides.iter() {
                let field = key_string(field);
                let overridden_default = match configuration {
                    Value::Array(configuration) => {
                        configuration.at(&["config", "default"]).cloned()
                    }
                    _ => None,
                }
                .unwrap_or_else(|| Value::from(""));
                if !matches!(&overridden_default, Value::String(s) if s.is_empty())
                    && !r.isset(&["userTsConfig", "TCAdefaults.", &table_with_dot, &field])
                    && !r.isset(&["pageTsConfig", "TCAdefaults.", &table_with_dot, &field])
                    && !r.isset(&["defaultValues", &table, &field])
                    && !typo3_php::compare::identical(
                        r.at(&["databaseRow", &field]).unwrap_or(&Value::from("")),
                        &overridden_default,
                    )
                {
                    r.set(&["databaseRow", &field], overridden_default);
                }
            }
        }
        r.unset(&["processedTca", "types", &record_type, "columnsOverrides"]);
        Ok(())
    }

    /// `TcaTypesCtrlOverrides`.
    pub(super) fn tca_types_ctrl_overrides(&self, r: &mut FormData) -> Result<(), Error> {
        let record_type = r.string(&["recordTypeValue"]);
        let Some(Value::Array(type_configuration)) =
            r.at(&["processedTca", "types", &record_type]).cloned()
        else {
            return Ok(());
        };
        for property in [
            "title",
            "previewRenderer",
            "label",
            "label_alt",
            "label_alt_force",
            "label_userFunc",
            "label_userFunc_options",
        ] {
            if let Some(value) = type_configuration.get(&Key::from(property)) {
                r.set(&["processedTca", "ctrl", property], value.clone());
            }
        }
        Ok(())
    }

    /// `TcaInlineExpandCollapseState`.
    pub(super) fn tca_inline_expand_collapse_state(&self, r: &mut FormData) -> Result<(), Error> {
        if !r.filled(&["inlineExpandCollapseStateArray"]) {
            let inline_view = self.user(|user| {
                typo3_backend_utility::php::get(&user.uc, "inlineView").map(to_string)
            });
            let full_state = inline_view
                .and_then(|json| crate::shell::json_decode(&json))
                .and_then(|value| match value {
                    Value::Array(array) => Some(array),
                    _ => None,
                })
                .unwrap_or_default();
            let mut state = Array::new();
            if r.filled(&["inlineTopMostParentUid"]) && r.filled(&["inlineTopMostParentTableName"])
            {
                if r.command() != "new" {
                    let table = r.string(&["inlineTopMostParentTableName"]);
                    let uid = r.string(&["inlineTopMostParentUid"]);
                    if let Some(Value::Array(found)) = full_state.at(&[&table, &uid])
                        && !found.is_empty()
                    {
                        state = found.clone();
                    }
                }
            } else if r.command() != "new" {
                let table = r.table();
                let uid = r.string(&["databaseRow", "uid"]);
                if let Some(Value::Array(found)) = full_state.at(&[&table, &uid])
                    && !found.is_empty()
                {
                    state = found.clone();
                }
            }
            r.set(&["inlineExpandCollapseStateArray"], state);
        }
        if !r.filled(&["isInlineChildExpanded"]) {
            let is_existing = r.command() == "edit";
            let collapse_all_set = r.isset(&["inlineParentConfig", "appearance", "collapseAll"]);
            let collapse_all_value = r.filled(&["inlineParentConfig", "appearance", "collapseAll"]);
            let collapse_all = collapse_all_set && collapse_all_value;
            let expand_all = collapse_all_set && !collapse_all_value;
            let foreign_table = r.at(&["inlineParentConfig", "foreign_table"]).cloned();
            let uid = r
                .at(&["databaseRow", "uid"])
                .cloned()
                .unwrap_or(Value::Null);
            let expanded_by_state = match foreign_table {
                Some(table) if !table.is_null() => {
                    match r.at(&["inlineExpandCollapseStateArray", &to_string(&table)]) {
                        Some(Value::Array(uids)) => uids.values().any(|candidate| {
                            typo3_php::compare::equals(
                                candidate,
                                &uid,
                                &mut typo3_php::Warnings(&mut Vec::new()),
                            )
                        }),
                        _ => false,
                    }
                }
                _ => false,
            };
            if !is_existing
                || (expanded_by_state && !collapse_all)
                || expand_all
                || r.filled(&["isInlineAjaxOpeningContext"])
            {
                r.set(&["isInlineChildExpanded"], true);
            }
        }
        Ok(())
    }

    fn push_column_to_process(r: &mut FormData, column: &str) {
        let mut columns = r.array(&["columnsToProcess"]);
        columns.push(column);
        r.set(&["columnsToProcess"], columns);
    }

    /// `TcaColumnsProcessCommon`.
    pub(super) fn tca_columns_process_common(&self, r: &mut FormData) -> Result<(), Error> {
        let ctrl = r.array(&["processedTca", "ctrl"]);
        if super::super::filled(&ctrl, "origUid") {
            Self::push_column_to_process(r, &string_of(&ctrl, "origUid"));
        }
        if super::super::filled(&ctrl, "type") {
            let parts = trim_explode_limit(":", &string_of(&ctrl, "type"), true, 2);
            Self::push_column_to_process(r, parts.first().map(String::as_str).unwrap_or(""));
        }
        for key in [
            "languageField",
            "transOrigPointerField",
            "transOrigDiffSourceField",
        ] {
            if super::super::filled(&ctrl, key) {
                Self::push_column_to_process(r, &string_of(&ctrl, key));
            }
        }
        Ok(())
    }

    /// `TcaColumnsProcessRecordTitle`.
    pub(super) fn tca_columns_process_record_title(&self, r: &mut FormData) -> Result<(), Error> {
        let inline_child = r.filled(&["isInlineChild"]);
        if inline_child && r.filled(&["processedTca", "ctrl", "formattedLabel_userFunc"]) {
            return Ok(());
        }
        if r.filled(&["processedTca", "ctrl", "label"]) {
            let label = r.string(&["processedTca", "ctrl", "label"]);
            Self::push_column_to_process(r, &label);
        }
        if r.filled(&["processedTca", "ctrl", "label_alt"]) {
            let alternatives = r.string(&["processedTca", "ctrl", "label_alt"]);
            for column in trim_explode(",", &alternatives, true) {
                if !column.is_empty() && column != "0" {
                    Self::push_column_to_process(r, &column);
                }
            }
        }
        for key in ["foreign_label", "symmetric_label"] {
            if inline_child && r.isset(&["inlineParentConfig", key]) {
                let column = r.string(&["inlineParentConfig", key]);
                Self::push_column_to_process(r, &column);
            }
        }
        Ok(())
    }

    /// `TcaColumnsProcessPlaceholders`.
    pub(super) fn tca_columns_process_placeholders(&self, r: &mut FormData) -> Result<(), Error> {
        for (_, configuration) in r.array(&["processedTca", "columns"]).iter() {
            let Value::Array(configuration) = configuration else {
                continue;
            };
            let config = array_of(configuration, "config");
            let (Some(placeholder), Some(kind)) = (
                config
                    .get(&Key::from("placeholder"))
                    .filter(|v| !v.is_null()),
                config.get(&Key::from("type")).filter(|v| !v.is_null()),
            ) else {
                continue;
            };
            if !matches!(
                to_string(kind).as_str(),
                "input"
                    | "text"
                    | "number"
                    | "email"
                    | "link"
                    | "password"
                    | "datetime"
                    | "color"
                    | "json"
            ) {
                continue;
            }
            let placeholder = to_string(placeholder);
            if placeholder.starts_with("__row|") {
                let names = trim_explode("|", &placeholder, true);
                if let Some(first) = names.get(1)
                    && !first.is_empty()
                    && first != "0"
                {
                    Self::push_column_to_process(r, first);
                }
            }
        }
        Ok(())
    }

    /// `TcaColumnsProcessShowitem`.
    pub(super) fn tca_columns_process_showitem(&self, r: &mut FormData) -> Result<(), Error> {
        let record_type = r.string(&["recordTypeValue"]);
        let Some(Value::String(showitem)) = r
            .at(&["processedTca", "types", &record_type, "showitem"])
            .cloned()
        else {
            return Err(Error::exception(
                "UnexpectedValueException",
                1438614542,
                format!(
                    "No or invalid showitem definition in TCA table {} for type {record_type}",
                    r.table()
                ),
            ));
        };
        if !r.filled(&["processedTca", "columns"]) {
            return Ok(());
        }
        if r.filled(&["isInlineChild"]) && !r.filled(&["isInlineChildExpanded"]) {
            return Ok(());
        }
        for item in trim_explode(",", &String::from_utf8_lossy(&showitem), true) {
            let parts = trim_explode(";", &item, false);
            let field = parts[0].clone();
            if field == "--div--" {
                continue;
            }
            if field == "--palette--" {
                if let Some(palette) = parts.get(2)
                    && let Some(Value::String(palette_items)) = r
                        .at(&["processedTca", "palettes", palette, "showitem"])
                        .cloned()
                    && !palette_items.is_empty()
                    && palette_items != b"0"
                {
                    for palette_item in
                        trim_explode(",", &String::from_utf8_lossy(&palette_items), true)
                    {
                        let palette_parts = trim_explode(";", &palette_item, false);
                        Self::push_column_to_process(r, &palette_parts[0]);
                    }
                }
            } else {
                Self::push_column_to_process(r, &field);
            }
        }
        Ok(())
    }

    /// `TcaColumnsRemoveUnused`.
    pub(super) fn tca_columns_remove_unused(&self, r: &mut FormData) -> Result<(), Error> {
        let to_process: Vec<String> = r
            .array(&["columnsToProcess"])
            .values()
            .map(to_string)
            .collect();
        for (column, _) in r.array(&["processedTca", "columns"]).iter() {
            let column = key_string(column);
            if !to_process.contains(&column) {
                r.unset(&["processedTca", "columns", &column]);
            }
        }
        Ok(())
    }

    /// `TcaColumnsProcessFieldLabels`.
    pub(super) fn tca_columns_process_field_labels(&self, r: &mut FormData) -> Result<(), Error> {
        let record_type = r.string(&["recordTypeValue"]);
        if let Some(showitem) = r
            .at(&["processedTca", "types", &record_type, "showitem"])
            .cloned()
            && !showitem.is_null()
        {
            for item in trim_explode(",", &to_string(&showitem), false) {
                let parts = trim_explode(";", &item, false);
                let field = parts[0].clone();
                let label = parts.get(1).filter(|l| !l.is_empty() && *l != "0").cloned();
                let palette = parts.get(2).filter(|p| !p.is_empty() && *p != "0").cloned();
                if field == "--div--" {
                    continue;
                }
                if field == "--palette--" {
                    let palette = palette.unwrap_or_default();
                    let Some(palette_items) = r
                        .at(&["processedTca", "palettes", &palette, "showitem"])
                        .filter(|v| !v.is_null())
                        .cloned()
                    else {
                        continue;
                    };
                    for palette_item in trim_explode(",", &to_string(&palette_items), false) {
                        let palette_parts = trim_explode(";", &palette_item, false);
                        let label = palette_parts
                            .get(1)
                            .filter(|l| !l.is_empty() && *l != "0")
                            .cloned();
                        if let Some(label) = label
                            && r.isset(&["processedTca", "columns", &palette_parts[0]])
                        {
                            r.set(
                                &["processedTca", "columns", &palette_parts[0], "label"],
                                label,
                            );
                        }
                    }
                } else if let Some(label) = label
                    && r.isset(&["processedTca", "columns", &field])
                {
                    r.set(&["processedTca", "columns", &field, "label"], label);
                }
            }
        }
        let table = r.table();
        let table_with_dot = format!("{table}.");
        for (field, _) in r.array(&["processedTca", "columns"]).iter() {
            let field = key_string(field);
            let field_ts_config = match r.at(&[
                "pageTsConfig",
                "TCEFORM.",
                &table_with_dot,
                &format!("{field}."),
            ]) {
                Some(Value::Array(config)) => config.clone(),
                _ => Array::new(),
            };
            let label = self
                .utility
                .language
                .translate_label(
                    field_ts_config
                        .get(&Key::from("label."))
                        .unwrap_or(&Value::Array(Array::new())),
                    &string_of(&field_ts_config, "label"),
                )
                .map_err(typo3_backend_utility::localization_error)?;
            if !label.is_empty() && label != "0" {
                r.set(&["processedTca", "columns", &field, "label"], label);
            }
        }
        for (field, configuration) in r.array(&["processedTca", "columns"]).iter() {
            let Value::Array(configuration) = configuration else {
                continue;
            };
            let Some(label) = configuration
                .get(&Key::from("label"))
                .filter(|v| !v.is_null())
            else {
                continue;
            };
            let translated = self.sl(&to_string(label))?;
            r.set(
                &["processedTca", "columns", &key_string(field), "label"],
                translated,
            );
        }
        Ok(())
    }

    /// `TcaColumnsProcessFieldDescriptions`.
    pub(super) fn tca_columns_process_field_descriptions(
        &self,
        r: &mut FormData,
    ) -> Result<(), Error> {
        let table_with_dot = format!("{}.", r.table());
        for (field, _) in r.array(&["processedTca", "columns"]).iter() {
            let field = key_string(field);
            let Some(Value::Array(field_ts_config)) = r
                .at(&[
                    "pageTsConfig",
                    "TCEFORM.",
                    &table_with_dot,
                    &format!("{field}."),
                ])
                .cloned()
            else {
                continue;
            };
            let description = self
                .utility
                .language
                .translate_label(
                    field_ts_config
                        .get(&Key::from("description."))
                        .unwrap_or(&Value::Array(Array::new())),
                    &string_of(&field_ts_config, "description"),
                )
                .map_err(typo3_backend_utility::localization_error)?;
            if !description.is_empty() {
                r.set(
                    &["processedTca", "columns", &field, "description"],
                    description,
                );
            }
        }
        for (field, configuration) in r.array(&["processedTca", "columns"]).iter() {
            let Value::Array(configuration) = configuration else {
                continue;
            };
            let Some(description) = configuration
                .get(&Key::from("description"))
                .filter(|v| !v.is_null())
            else {
                continue;
            };
            let translated = self.sl(&to_string(description))?;
            r.set(
                &["processedTca", "columns", &key_string(field), "description"],
                translated,
            );
        }
        Ok(())
    }

    /// `TcaText`: rich text fields get their configuration and the value transformed for the
    /// editor.
    pub(super) fn tca_text(&self, r: &mut FormData) -> Result<(), Error> {
        for (field, configuration) in r.array(&["processedTca", "columns"]).iter() {
            let Value::Array(configuration) = configuration else {
                continue;
            };
            let config = array_of(configuration, "config");
            if string_of(&config, "type") != "text"
                || !super::super::filled(&config, "enableRichtext")
            {
                continue;
            }
            let field = key_string(field);
            let richtext = self.richtext_configuration(
                &r.table(),
                &field,
                r.int(&["effectivePid"]),
                &r.string(&["recordTypeValue"]),
                &config,
            )?;
            if richtext
                .get(&Key::from("disabled"))
                .is_some_and(Value::to_bool)
            {
                continue;
            }
            r.set(
                &[
                    "processedTca",
                    "columns",
                    &field,
                    "config",
                    "richtextConfigurationName",
                ],
                config
                    .get(&Key::from("richtextConfiguration"))
                    .cloned()
                    .unwrap_or_else(|| Value::from("")),
            );
            let proc = array_of(&richtext, "proc.");
            r.set(
                &[
                    "processedTca",
                    "columns",
                    &field,
                    "config",
                    "richtextConfiguration",
                ],
                richtext,
            );
            if let Some(value) = r.at(&["databaseRow", &field]).cloned()
                && !value.is_null()
            {
                let transformed =
                    self.transform_text_for_rich_text_editor(&to_string(&value), &proc)?;
                r.set(&["databaseRow", &field], transformed);
            }
        }
        Ok(())
    }

    /// `TcaJson`.
    pub(super) fn tca_json(&self, r: &mut FormData) -> Result<(), Error> {
        if r.command() != "new" {
            return Ok(());
        }
        for (field, configuration) in r.array(&["processedTca", "columns"]).iter() {
            let Value::Array(configuration) = configuration else {
                continue;
            };
            if configuration
                .at(&["config", "type"])
                .map(to_string)
                .as_deref()
                != Some("json")
            {
                continue;
            }
            let field = key_string(field);
            if let Some(Value::String(json)) = r.at(&["databaseRow", &field]).cloned() {
                let decoded = match crate::shell::json_decode(&String::from_utf8_lossy(&json)) {
                    Some(value) if !json.is_empty() => value,
                    _ => Value::Array(Array::new()),
                };
                r.set(&["databaseRow", &field], decoded);
            }
        }
        Ok(())
    }

    /// `TcaUuid`.
    pub(super) fn tca_uuid(&self, r: &mut FormData) -> Result<(), Error> {
        for (field, configuration) in r.array(&["processedTca", "columns"]).iter() {
            let Value::Array(configuration) = configuration else {
                continue;
            };
            if configuration
                .at(&["config", "type"])
                .map(to_string)
                .as_deref()
                != Some("uuid")
            {
                continue;
            }
            let field = key_string(field);
            if typo3_datahandler::is_uuid(&r.string(&["databaseRow", &field])) {
                continue;
            }
            if configuration
                .at(&["config", "required"])
                .is_none_or(Value::to_bool)
            {
                r.set(
                    &["databaseRow", &field],
                    typo3_datahandler::new_uuid(&array_of(configuration, "config")),
                );
            }
        }
        Ok(())
    }

    /// `TcaSlug`.
    pub(super) fn tca_slug(&self, r: &mut FormData) -> Result<(), Error> {
        let language_field = r.string(&["processedTca", "ctrl", "languageField"]);
        let mut language_id = 0;
        if !language_field.is_empty() && r.isset(&["databaseRow", &language_field]) {
            language_id = match r.at(&["databaseRow", &language_field]) {
                Some(Value::Array(values)) => values.get(&Key::Int(0)).map(to_int).unwrap_or(0),
                Some(value) => to_int(value),
                None => 0,
            };
        }
        for (field, configuration) in r.array(&["processedTca", "columns"]).iter() {
            let Value::Array(configuration) = configuration else {
                continue;
            };
            if configuration
                .at(&["config", "type"])
                .map(to_string)
                .as_deref()
                != Some("slug")
            {
                continue;
            }
            let field = key_string(field);
            let prefix_user_func = configuration
                .at(&["config", "appearance", "prefix"])
                .map(to_string)
                .unwrap_or_default();
            let prefix = if !prefix_user_func.is_empty() {
                return Err(Error::unsupported(format!(
                    "the slug prefix user function {prefix_user_func}"
                )));
            } else {
                self.slug_prefix_for_site(r, language_id)
            };
            r.set(&["customData", &field, "slugPrefix"], prefix.as_str());
            r.set(
                &[
                    "processedTca",
                    "columns",
                    &field,
                    "config",
                    "appearance",
                    "prefix",
                ],
                prefix,
            );
        }
        Ok(())
    }

    /// `TcaSlug::getPrefixForSite()`.
    fn slug_prefix_for_site(&self, r: &FormData, language_id: i64) -> String {
        let crate::page_context::BackendSite::Site(site) = r.site.as_ref() else {
            // the null site has a default language with the base "/"
            return String::new();
        };
        let language = if language_id < 0 {
            site.languages.values().next()
        } else {
            site.languages
                .values()
                .find(|l| l.language_id == language_id)
        };
        let Some(language) = language else {
            return String::new();
        };
        let base = &language.base;
        let mut prefix = base.to_string().trim_end_matches('/').to_string();
        if !prefix.is_empty() && base.scheme.is_empty() && !base.host.is_empty() {
            prefix = format!("http:{prefix}");
        }
        prefix
    }

    /// `TcaShortcut`.
    pub(super) fn tca_shortcut(&self, r: &mut FormData) -> Result<(), Error> {
        if r.table() != "pages" {
            return Ok(());
        }
        let to_process: Vec<String> = r
            .array(&["columnsToProcess"])
            .values()
            .map(to_string)
            .collect();
        if !to_process.iter().any(|c| c == "shortcut")
            || !to_process.iter().any(|c| c == "shortcut_mode")
        {
            return Ok(());
        }
        let mode = r.at(&["databaseRow", "shortcut_mode"]).cloned();
        if let Some(mode) = mode
            && !mode.is_null()
        {
            let mode = match &mode {
                Value::Array(values) => values.get(&Key::Int(0)).cloned().unwrap_or(mode.clone()),
                other => other.clone(),
            };
            if to_int(&mode) == 0 {
                r.set(
                    &["processedTca", "columns", "shortcut", "config", "required"],
                    true,
                );
            }
        }
        Ok(())
    }

    /// `TcaInlineIsOnSymmetricSide`.
    pub(super) fn tca_inline_is_on_symmetric_side(&self, r: &mut FormData) -> Result<(), Error> {
        if !r.filled(&["isInlineChild"]) {
            return Ok(());
        }
        let uid = r
            .at(&["databaseRow", "uid"])
            .cloned()
            .unwrap_or(Value::Null);
        let mut symmetric_side = false;
        if typo3_backend_utility::php::can_be_interpreted_as_integer(&uid)
            && r.filled(&["inlineParentConfig", "symmetric_field"])
        {
            let field = r.string(&["inlineParentConfig", "symmetric_field"]);
            let related = match r.at(&["databaseRow", &field, "0"]) {
                Some(Value::Array(item)) => item.get(&Key::from("uid")).cloned(),
                related => related.cloned(),
            };
            symmetric_side = typo3_php::compare::equals(
                r.at(&["inlineParentUid"]).unwrap_or(&Value::Null),
                &related.unwrap_or(Value::Null),
                &mut typo3_php::Warnings(&mut Vec::new()),
            );
        }
        r.set(&["isOnSymmetricSide"], symmetric_side);
        Ok(())
    }

    /// `TcaRecordTitle`.
    pub(super) fn tca_record_title(&self, r: &mut FormData) -> Result<(), Error> {
        if !r.isset(&["processedTca", "ctrl", "label"]) {
            return Err(Error::exception(
                "UnexpectedValueException",
                1443706103,
                format!(
                    "TCA of table {} misses required ['ctrl']['label'] definition.",
                    r.table()
                ),
            ));
        }
        let inline_child = r.filled(&["isInlineChild"]);
        if inline_child && r.isset(&["processedTca", "ctrl", "formattedLabel_userFunc"]) {
            return Err(Error::unsupported(
                "formattedLabel_userFunc of inline children",
            ));
        }
        if inline_child
            && (r.isset(&["inlineParentConfig", "foreign_label"])
                || r.isset(&["inlineParentConfig", "symmetric_label"]))
        {
            let field = if r.filled(&["isOnSymmetricSide"]) {
                r.string(&["inlineParentConfig", "symmetric_label"])
            } else {
                r.string(&["inlineParentConfig", "foreign_label"])
            };
            let title = self.record_title_for_field(&field, r)?;
            r.set(&["recordTitle"], title);
            return Ok(());
        }
        if r.isset(&["processedTca", "ctrl", "label_userFunc"]) {
            let function = r.string(&["processedTca", "ctrl", "label_userFunc"]);
            let title = match self.site_record_title(&function, r)? {
                Some(title) => Some(title),
                None => crate::items_processors::label_of_extension(
                    self.shell,
                    &function,
                    &r.table(),
                    &r.array(&["databaseRow"]),
                )?,
            };
            let title = title.ok_or_else(|| {
                Error::unsupported(format!("the label user function {function} in FormEngine"))
            })?;
            r.set(&["recordTitle"], title);
            return Ok(());
        }
        let label = r.string(&["processedTca", "ctrl", "label"]);
        let mut titles = Vec::new();
        let title_by_label = self.record_title_for_field(&label, r)?;
        let has_title = !title_by_label.is_empty() && title_by_label != "0";
        if has_title {
            titles.push(title_by_label.clone());
        }
        let force = r.filled(&["processedTca", "ctrl", "label_alt_force"]);
        if r.filled(&["processedTca", "ctrl", "label_alt"]) && (force || !has_title) {
            let alternatives =
                trim_explode(",", &r.string(&["processedTca", "ctrl", "label_alt"]), true);
            for field in alternatives.iter().filter(|f| **f != label) {
                let title = self.record_title_for_field(field, r)?;
                let filled = !title.is_empty() && title != "0";
                if filled {
                    titles.push(title);
                }
                if !force && filled {
                    break;
                }
            }
        }
        r.set(&["recordTitle"], titles.join(", "));
        Ok(())
    }

    /// `TcaRecordTitle::getRecordTitleForField()`.
    fn record_title_for_field(&self, field: &str, r: &FormData) -> Result<String, Error> {
        if field == "uid" {
            return Ok(r.string(&["databaseRow", "uid"]));
        }
        let Some(Value::String(kind)) = r.at(&["processedTca", "columns", field, "config", "type"])
        else {
            return Ok(String::new());
        };
        let kind = String::from_utf8_lossy(kind).into_owned();
        let raw = r
            .at(&["databaseRow", field])
            .cloned()
            .unwrap_or(Value::Null);
        let config = r.array(&["processedTca", "columns", field, "config"]);
        Ok(match kind.as_str() {
            "radio" => {
                let mut title = String::new();
                if let Some(Value::Array(items)) = config.get(&Key::from("items")) {
                    for item in items.values() {
                        if let Value::Array(item) = item
                            && to_string(&raw) == string_of(item, "value")
                        {
                            title = string_of(item, "label");
                            break;
                        }
                    }
                }
                title
            }
            "inline" | "file" => {
                let mut title = String::new();
                if let Some(Value::Array(children)) =
                    r.at(&["processedTca", "columns", field, "children"])
                {
                    for child in children.values() {
                        if let Value::Array(child) = child
                            && matches!(child.get(&Key::from("vanillaUid")), Some(Value::Int(uid)) if *uid == to_int(&raw))
                        {
                            title = string_of(child, "recordTitle");
                            break;
                        }
                    }
                }
                title
            }
            "select" | "category" => {
                let Value::Array(values) = &raw else {
                    return Ok(String::new());
                };
                let mut parts = Vec::new();
                if let Some(Value::Array(items)) = config.get(&Key::from("items"))
                    && !items.is_empty()
                {
                    let list: Vec<(Value, String)> = items
                        .values()
                        .filter_map(|item| match item {
                            Value::Array(item) => Some((
                                item.get(&Key::from("value"))
                                    .cloned()
                                    .unwrap_or(Value::Null),
                                string_of(item, "label"),
                            )),
                            _ => None,
                        })
                        .collect();
                    for value in values.values() {
                        if let Some((_, label)) = list.iter().find(|(candidate, _)| {
                            typo3_php::compare::equals(
                                value,
                                candidate,
                                &mut typo3_php::Warnings(&mut Vec::new()),
                            )
                        }) {
                            parts.push(label.clone());
                        }
                    }
                }
                let title = parts.join(", ");
                if (title.is_empty() || title == "0") && !values.is_empty() {
                    values
                        .values()
                        .map(to_string)
                        .collect::<Vec<_>>()
                        .join(", ")
                } else {
                    title
                }
            }
            "group" => match &raw {
                Value::Array(values) => values
                    .values()
                    .map(|value| match value {
                        Value::Array(value) => string_of(value, "title"),
                        _ => String::new(),
                    })
                    .collect::<Vec<_>>()
                    .join(", "),
                _ => String::new(),
            },
            "folder" => match &raw {
                Value::Array(values) => values
                    .values()
                    .map(|value| match value {
                        Value::Array(value) => string_of(value, "folder"),
                        _ => String::new(),
                    })
                    .collect::<Vec<_>>()
                    .join(", "),
                _ => String::new(),
            },
            "check" => match config.get(&Key::from("items")) {
                Some(Value::Array(items)) if !items.is_empty() => {
                    let value = to_int(&raw);
                    let mut parts = Vec::new();
                    for (key, item) in items.iter() {
                        if let (Key::Int(index), Value::Array(item)) = (key, item)
                            && *index < 63
                            && value & (1 << index) != 0
                        {
                            parts.push(string_of(item, "label"));
                        }
                    }
                    parts.join(", ")
                }
                _ => {
                    if raw.to_bool() {
                        self.sl("LLL:EXT:core/Resources/Private/Language/locallang_common.xlf:yes")?
                    } else {
                        self.sl("LLL:EXT:core/Resources/Private/Language/locallang_common.xlf:no")?
                    }
                }
            },
            "input" | "number" | "uuid" => to_string(&raw),
            "country" => {
                let configuration = r.array(&["processedTca", "columns", field]);
                let items = self.country_items(r, field, &configuration)?;
                let raw = to_string(&raw);
                let item = items.values().find_map(|item| match item {
                    Value::Array(item) if string_of(item, "value") == raw => Some(item),
                    _ => None,
                });
                item.map_or(raw, |item| string_of(item, "label"))
            }
            "text" | "email" | "link" | "color" => match &raw {
                Value::String(text) => {
                    let stripped = typo3_php::string::strip_tags(text, None);
                    String::from_utf8_lossy(typo3_php::string::trim(&stripped)).into_owned()
                }
                _ => String::new(),
            },
            "datetime" => crate::form_engine::render::datetime::record_title(self, &raw, &config)?,
            "password" => {
                if raw.to_bool() {
                    "********".into()
                } else {
                    String::new()
                }
            }
            _ => String::new(),
        })
    }
}
