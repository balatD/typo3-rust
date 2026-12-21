//! The relation providers: `TcaGroup`, `TcaFolder`, `TcaInlineConfiguration`, `TcaInline`,
//! `TcaFiles` and `TcaInputPlaceholders`. File references (FAL) are resolved in the live
//! workspace; inline children of other tables (IRRE) are not ported.

use typo3_backend_utility::php::can_be_interpreted_as_integer;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use super::trim_explode;
use crate::Error;
use crate::form_engine::{FormData, FormEngine, array_of, filled, key_string, string_of};
use crate::php::{to_int, to_string};

fn max_items(config: &Array) -> i64 {
    let value = typo3_datahandler::php::force_integer_in_range(
        config.get(&Key::from("maxitems")).unwrap_or(&Value::Int(0)),
        0,
        99999,
        0,
    );
    if value == 0 { 99999 } else { value }
}

impl FormEngine<'_, '_, '_> {
    /// `TcaGroup`.
    pub(super) fn tca_group(&self, r: &mut FormData) -> Result<(), Error> {
        let table = r.table();
        for (field, configuration) in r.array(&["processedTca", "columns"]).iter() {
            let Value::Array(configuration) = configuration else {
                continue;
            };
            let config = array_of(configuration, "config");
            if string_of(&config, "type") != "group" {
                continue;
            }
            let field = key_string(field);
            r.set(
                &["processedTca", "columns", &field, "config", "maxitems"],
                max_items(&config),
            );
            let content = if r.filled(&["databaseRow", &field]) {
                r.string(&["databaseRow", &field])
            } else {
                String::new()
            };
            if !filled(&config, "allowed") {
                return Err(Error::exception(
                    "RuntimeException",
                    1482250512,
                    format!(
                        "Mandatory TCA config setting \"allowed\" missing in field \"{field}\" of table \"{table}\""
                    ),
                ));
            }
            let uid = r
                .at(&["databaseRow", "uid"])
                .cloned()
                .unwrap_or(Value::Null);
            let mm_uid = if can_be_interpreted_as_integer(&uid) {
                uid
            } else {
                Value::Int(0)
            };
            let allowed = string_of(&config, "allowed");
            let mm = string_of(&config, "MM");
            let resolved = self.with_relation_handler(|handler| {
                handler.start(&content, &allowed, &mm, &mm_uid, &table, &config)?;
                let records = handler.from_db()?;
                let mut resolved = Vec::new();
                for item in &handler.item_array {
                    let id = crate::php::to_int(&item.id);
                    if let Some(record) = records.get(&item.table).and_then(|rows| rows.get(&id)) {
                        resolved.push((item.table.clone(), record.clone()));
                    }
                }
                Ok(resolved)
            })?;
            let mut items = Array::new();
            for (relation_table, record) in resolved {
                let title = typo3_backend_utility::record::get_record_title(
                    &self.utility,
                    &relation_table,
                    &record,
                    false,
                    false,
                )?;
                let mut item = Array::new();
                item.insert("table", relation_table.as_str());
                item.insert(
                    "uid",
                    record
                        .get(&Key::from("uid"))
                        .cloned()
                        .unwrap_or(Value::Null),
                );
                item.insert("title", title);
                item.insert("row", record);
                items.push(item);
            }
            let clipboard = crate::clipboard::Clipboard::initialize(self.shell)?;
            let allowed_tables = trim_explode(",", &allowed, true);
            let mut elements: Vec<String> = Vec::new();
            if allowed_tables.first().map(String::as_str) != Some("*") {
                for allowed_table in &allowed_tables {
                    elements.extend(
                        clipboard
                            .el_from_table(allowed_table)
                            .into_iter()
                            .map(|(reference, _)| reference),
                    );
                }
            } else {
                elements.extend(
                    clipboard
                        .el_from_table("")
                        .into_iter()
                        .map(|(reference, _)| reference),
                );
            }
            let mut clipboard_elements = Array::new();
            for element in elements {
                let (element_table, element_uid) =
                    element.split_once('|').unwrap_or((element.as_str(), ""));
                let uid = crate::php::to_int(&Value::from(element_uid));
                let record = typo3_backend_utility::record::get_record_wsol(
                    &self.utility,
                    element_table,
                    uid,
                    "*",
                )?
                .unwrap_or_default();
                let mut entry = Array::new();
                entry.insert(
                    "title",
                    typo3_backend_utility::record::get_record_title(
                        &self.utility,
                        element_table,
                        &record,
                        false,
                        true,
                    )?,
                );
                entry.insert("value", format!("{element_table}_{element_uid}"));
                clipboard_elements.push(entry);
            }
            r.set(&["databaseRow", &field], items);
            r.set(
                &[
                    "processedTca",
                    "columns",
                    &field,
                    "config",
                    "clipboardElements",
                ],
                clipboard_elements,
            );
        }
        Ok(())
    }

    /// `TcaFolder`: only empty folder fields, resolving folders needs FAL.
    pub(super) fn tca_folder(&self, r: &mut FormData) -> Result<(), Error> {
        for (field, configuration) in r.array(&["processedTca", "columns"]).iter() {
            let Value::Array(configuration) = configuration else {
                continue;
            };
            let config = array_of(configuration, "config");
            if string_of(&config, "type") != "folder" {
                continue;
            }
            let field = key_string(field);
            r.set(
                &["processedTca", "columns", &field, "config", "maxitems"],
                max_items(&config),
            );
            let content = if r.filled(&["databaseRow", &field]) {
                r.string(&["databaseRow", &field])
            } else {
                String::new()
            };
            if !trim_explode(",", &content, true).is_empty() {
                return Err(Error::unsupported("folder fields with folders (FAL)"));
            }
            r.set(&["databaseRow", &field], Array::new());
        }
        Ok(())
    }

    /// `TcaInlineConfiguration`.
    pub(super) fn tca_inline_configuration(&self, r: &mut FormData) -> Result<(), Error> {
        let table = r.table();
        for (field, configuration) in r.array(&["processedTca", "columns"]).iter() {
            let Value::Array(configuration) = configuration else {
                continue;
            };
            if configuration
                .at(&["config", "type"])
                .map(to_string)
                .as_deref()
                != Some("inline")
            {
                continue;
            }
            let field = key_string(field);
            let mut config = array_of(configuration, "config");
            if config
                .get(&Key::from("foreign_table"))
                .is_none_or(Value::is_null)
            {
                return Err(Error::exception(
                    "UnexpectedValueException",
                    1443793404,
                    format!("Inline field {field} of table {table} must have a foreign_table config"),
                ));
            }
            // initializeMinMaxItems()
            let minitems = match config.get(&Key::from("minitems")).filter(|v| !v.is_null()) {
                Some(value) => {
                    typo3_datahandler::php::force_integer_in_range(value, 0, 2_000_000_000, 0)
                }
                None => 0,
            };
            let maxitems = match config.get(&Key::from("maxitems")).filter(|v| !v.is_null()) {
                Some(value) => {
                    typo3_datahandler::php::force_integer_in_range(value, 1, 2_000_000_000, 1)
                }
                None => 99999,
            };
            config.insert("minitems", minitems);
            config.insert("maxitems", maxitems);
            // initializeChildrenLanguage()
            let foreign_table = string_of(&config, "foreign_table");
            let language_field = r.string(&["processedTca", "ctrl", "languageField"]);
            if !language_field.is_empty()
                && self
                    .utility
                    .schema(&foreign_table)
                    .is_some_and(|schema| schema.is_language_aware())
                && config
                    .at(&["inline", "parentSysLanguageUid"])
                    .is_none_or(Value::is_null)
                && r.isset(&["databaseRow", &language_field])
            {
                let language = match r.at(&["databaseRow", &language_field]) {
                    Some(Value::Array(values)) => values.get(&Key::Int(0)).map(to_int).unwrap_or(0),
                    Some(value) => to_int(value),
                    None => 0,
                };
                config.set_at(&["inline", "parentSysLanguageUid"], language);
            }
            config.set_at(
                &["inline", "parentRecordType"],
                r.at(&["recordTypeValue"]).cloned().unwrap_or(Value::Null),
            );
            // initializeAppearance()
            let mut appearance = match config.get(&Key::from("appearance")) {
                Some(Value::Array(appearance)) => appearance.clone(),
                _ => Array::new(),
            };
            if !matches!(
                appearance.get(&Key::from("levelLinksPosition")),
                Some(Value::String(position)) if [b"top".as_slice(), b"bottom", b"both"].contains(&position.as_slice())
            ) {
                appearance.insert("levelLinksPosition", "top");
            }
            if config
                .get(&Key::from("foreign_selector"))
                .is_some_and(Value::to_bool)
                && !appearance
                    .get(&Key::from("useCombination"))
                    .is_some_and(Value::to_bool)
            {
                appearance.insert("showAllLocalizationLink", false);
                appearance.insert("showSynchronizationLink", false);
                appearance.insert("showNewRecordLink", false);
            }
            let show_possible = appearance
                .get(&Key::from("showPossibleLocalizationRecords"))
                .is_some_and(Value::to_bool);
            appearance.insert("showPossibleLocalizationRecords", show_possible);
            let mut enabled = Array::new();
            for control in ["info", "new", "dragdrop", "sort", "hide", "delete", "localize"] {
                enabled.insert(control, true);
            }
            if let Some(Value::Array(configured)) = appearance.get(&Key::from("enabledControls")) {
                for (key, value) in configured.iter() {
                    enabled.insert(key.clone(), value.clone());
                }
            }
            appearance.insert("enabledControls", enabled);
            config.insert("appearance", appearance);
            if config.get(&Key::from("foreign_unique")).is_some_and(|v| !v.is_null())
                || config.get(&Key::from("foreign_selector")).is_some_and(|v| !v.is_null())
            {
                return Err(Error::unsupported(
                    "foreign_selector and foreign_unique of inline fields (IRRE)",
                ));
            }
            r.set(&["processedTca", "columns", &field, "config"], config);
        }
        if r.filled(&["inlineParentConfig", "readOnly"]) {
            for (column, _) in r.array(&["processedTca", "columns"]).iter() {
                r.set(
                    &[
                        "processedTca",
                        "columns",
                        &key_string(column),
                        "config",
                        "readOnly",
                    ],
                    true,
                );
            }
        }
        Ok(())
    }

    /// `TcaInline`.
    pub(super) fn tca_inline(&self, r: &mut FormData) -> Result<(), Error> {
        self.add_inline_first_pid(r)?;
        for (field, configuration) in r.array(&["processedTca", "columns"]).iter() {
            let Value::Array(configuration) = configuration else {
                continue;
            };
            if configuration
                .at(&["config", "type"])
                .map(to_string)
                .as_deref()
                != Some("inline")
            {
                continue;
            }
            let field = key_string(field);
            r.set(
                &["processedTca", "columns", &field, "children"],
                Array::new(),
            );
            let foreign_table = configuration
                .at(&["config", "foreign_table"])
                .map(to_string)
                .unwrap_or_default();
            if !self.user(|user| user.check("tables_modify", &foreign_table)) {
                continue;
            }
            if r.filled(&["inlineResolveExistingChildren"]) {
                self.resolve_related_records(r, &field)?;
                if r
                    .at(&[
                        "processedTca",
                        "columns",
                        &field,
                        "config",
                        "selectorOrUniqueConfiguration",
                    ])
                    .is_some_and(|value| matches!(value, Value::Array(_)))
                {
                    return Err(Error::unsupported(
                        "foreign_selector and foreign_unique of inline fields (IRRE)",
                    ));
                }
            }
        }
        Ok(())
    }

    /// `TcaInline::resolveRelatedRecords()` and `resolveRelatedRecordsOverlays()` up to the
    /// list of related uids: compiling inline children (IRRE) is not ported.
    fn resolve_related_records(&self, r: &mut FormData, field: &str) -> Result<(), Error> {
        let config = r.array(&["processedTca", "columns", field, "config"]);
        let overlay = r.at(&["defaultLanguageRow"]).is_some_and(|v| !v.is_null());
        let uids = if !overlay || r.command() == "edit" {
            let row = r.array(&["databaseRow"]);
            let value = r.string(&["databaseRow", field]);
            self.connected_record_uids(&config, &r.table(), &row, &value)?
        } else {
            Vec::new()
        };
        if r.filled(&["inlineCompileExistingChildren"]) && (overlay || !uids.is_empty()) {
            return Err(Error::unsupported("inline children (IRRE)"));
        }
        if self.user(|user| user.workspace) != 0 {
            return Err(Error::unsupported("inline relations in workspaces"));
        }
        r.set(
            &["databaseRow", field],
            uids.iter()
                .map(i64::to_string)
                .collect::<Vec<_>>()
                .join(","),
        );
        Ok(())
    }

    /// `TcaInline::resolveConnectedRecordUids()`.
    fn connected_record_uids(
        &self,
        config: &Array,
        parent_table: &str,
        parent_row: &Array,
        value: &str,
    ) -> Result<Vec<i64>, Error> {
        let direct = trim_explode(",", value, false);
        let mut parent_uid = parent_row.get(&Key::from("uid")).map(to_int).unwrap_or(0);
        let mm = string_of(config, "MM");
        let original = parent_row.get(&Key::from("t3ver_oid")).map(to_int).unwrap_or(0);
        if mm.is_empty() && original > 0 {
            parent_uid = original;
        }
        let foreign_table = string_of(config, "foreign_table");
        let uids = self.with_relation_handler(|handler| {
            handler.start(
                value,
                &foreign_table,
                &mm,
                &Value::Int(parent_uid),
                parent_table,
                config,
            )?;
            Ok(handler.value_array(false))
        })?;
        let by_relation = config
            .get(&Key::from("MM"))
            .filter(|v| !v.is_null())
            .or_else(|| config.get(&Key::from("foreign_field")).filter(|v| !v.is_null()))
            .is_some_and(Value::to_bool);
        let mut resolved = Vec::new();
        for uid in uids {
            let uid = to_int(&Value::from(uid.as_str()));
            if by_relation {
                resolved.push(uid);
            } else {
                for id in &direct {
                    if uid == to_int(&Value::from(id.as_str())) {
                        resolved.push(uid);
                    }
                }
            }
        }
        Ok(resolved)
    }

    /// `TcaInline::addInlineFirstPid()`: the page inline children of the record are stored on.
    fn add_inline_first_pid(&self, r: &mut FormData) -> Result<(), Error> {
        if r.at(&["inlineFirstPid"]).is_some_and(|v| !v.is_null()) {
            return Ok(());
        }
        let table = r.table();
        let row = r.array(&["databaseRow"]);
        let utility = &self.utility;
        let mut pid = if table == "pages" {
            let uid = row.get(&Key::from("uid")).cloned().unwrap_or(Value::Null);
            // getLiveVersionIdOfRecord(): only versioned records have a live version
            if self.shell.scope.instance.packages.is_active("workspaces")
                && typo3_backend_utility::php::can_be_interpreted_as_integer(&uid)
                && typo3_backend_utility::record::get_record(
                    utility,
                    "pages",
                    &uid,
                    "pid,t3ver_oid,t3ver_state",
                    "",
                    true,
                )?
                .is_some_and(|record| {
                    record.get(&Key::from("t3ver_oid")).map(to_int).unwrap_or(0) > 0
                        || record
                            .get(&Key::from("t3ver_state"))
                            .map(to_int)
                            .unwrap_or(0)
                            == 1
                })
            {
                return Err(Error::unsupported(
                    "the live version of versioned pages (workspaces)",
                ));
            }
            uid
        } else if row.get(&Key::from("pid")).map(to_int).unwrap_or(0) < 0 {
            let previous = typo3_backend_utility::record::get_record(
                utility,
                &table,
                &Value::Int(row.get(&Key::from("pid")).map(to_int).unwrap_or(0).abs()),
                "*",
                "",
                true,
            )?
            .unwrap_or_default();
            previous
                .get(&Key::from("pid"))
                .cloned()
                .unwrap_or(Value::Null)
        } else {
            row.get(&Key::from("pid")).cloned().unwrap_or(Value::Int(0))
        };
        if typo3_backend_utility::php::can_be_interpreted_as_integer(&pid) {
            if let Some(page) = typo3_backend_utility::record::get_record(
                utility,
                "pages",
                &Value::Int(to_int(&pid)),
                "*",
                "",
                true,
            )? && let Some(pointer) = utility
                .schema("pages")
                .and_then(|schema| schema.translation_origin_pointer_field())
                && page
                    .get(&Key::from(pointer.as_str()))
                    .map(to_int)
                    .unwrap_or(0)
                    > 0
            {
                pid = Value::Int(
                    page.get(&Key::from(pointer.as_str()))
                        .map(to_int)
                        .unwrap_or(0),
                );
            }
        } else if !to_string(&pid).starts_with("NEW") {
            return Err(Error::exception(
                "RuntimeException",
                1521220142,
                "inlineFirstPid should either be an integer or a \"NEW...\" string",
            ));
        }
        r.set(&["inlineFirstPid"], pid);
        Ok(())
    }

    /// `TcaFiles` for records without file references: resolving references needs FAL.
    pub(super) fn tca_files(&self, r: &mut FormData) -> Result<(), Error> {
        for (field, configuration) in r.array(&["processedTca", "columns"]).iter() {
            let Value::Array(configuration) = configuration else {
                continue;
            };
            if configuration
                .at(&["config", "type"])
                .map(to_string)
                .as_deref()
                != Some("file")
            {
                continue;
            }
            if !self.user(|user| user.check("tables_modify", "sys_file_reference")) {
                continue;
            }
            let field = key_string(field);
            r.set(
                &["processedTca", "columns", &field, "children"],
                Array::new(),
            );
            let mut config = r.array(&["processedTca", "columns", &field, "config"]);
            let minitems = match config.get(&Key::from("minitems")) {
                Some(value) if !value.is_null() => {
                    typo3_datahandler::php::force_integer_in_range(value, 0, 2_000_000_000, 0)
                }
                _ => 0,
            };
            let maxitems = match config.get(&Key::from("maxitems")) {
                Some(value) if !value.is_null() => {
                    typo3_datahandler::php::force_integer_in_range(value, 1, 2_000_000_000, 1)
                }
                _ => 99999,
            };
            config.insert("minitems", minitems);
            config.insert("maxitems", maxitems);
            let language_field = r.string(&["processedTca", "ctrl", "languageField"]);
            let reference_language_aware = self
                .utility
                .schema("sys_file_reference")
                .is_some_and(|s| s.is_language_aware());
            if !language_field.is_empty()
                && reference_language_aware
                && config
                    .at(&["inline", "parentSysLanguageUid"])
                    .is_none_or(Value::is_null)
                && r.isset(&["databaseRow", &language_field])
            {
                let language = match r.at(&["databaseRow", &language_field]) {
                    Some(Value::Array(values)) => values
                        .get(&Key::Int(0))
                        .map(crate::php::to_int)
                        .unwrap_or(0),
                    Some(value) => crate::php::to_int(value),
                    None => 0,
                };
                config.set_at(&["inline", "parentSysLanguageUid"], language);
            }
            config.set_at(
                &["inline", "parentRecordType"],
                r.at(&["recordTypeValue"]).cloned().unwrap_or(Value::Null),
            );
            let mut defaults = Array::new();
            defaults.insert("useSortable", true);
            defaults.set_at(&["headerThumbnail", "height"], "45m");
            for (control, enabled) in [
                ("edit", true),
                ("info", true),
                ("dragdrop", true),
                ("sort", false),
                ("hide", true),
                ("delete", true),
                ("localize", true),
            ] {
                defaults.set_at(&["enabledControls", control], enabled);
            }
            let appearance = array_of(&config, "appearance");
            config.insert(
                "appearance",
                typo3_php::standard::array_replace_recursive(&defaults, &appearance),
            );
            r.set(
                &["processedTca", "columns", &field, "config"],
                config.clone(),
            );
            if r.filled(&["inlineParentConfig", "readOnly"]) {
                for (column, _) in r.array(&["processedTca", "columns"]).iter() {
                    r.set(
                        &[
                            "processedTca",
                            "columns",
                            &key_string(column),
                            "config",
                            "readOnly",
                        ],
                        true,
                    );
                }
            }
            if !r.filled(&["inlineResolveExistingChildren"]) {
                continue;
            }
            if r.at(&["defaultLanguageRow"]).is_some_and(|v| !v.is_null()) {
                self.resolve_file_reference_overlays(r, &field)?;
            } else {
                self.resolve_file_references(r, &field)?;
            }
            if configuration
                .at(&["config", "selectorOrUniqueConfiguration"])
                .is_some_and(Value::to_bool)
            {
                return Err(Error::exception(
                    "RuntimeException",
                    1664380909,
                    "selectorOrUniqueConfiguration not implemented for TCA type \"file\"",
                ));
            }
        }
        Ok(())
    }

    /// `TcaFiles::resolveFileReferences()`.
    fn resolve_file_references(&self, r: &mut FormData, field: &str) -> Result<(), Error> {
        let config = r.array(&["processedTca", "columns", field, "config"]);
        let uid = r
            .at(&["databaseRow", "uid"])
            .cloned()
            .unwrap_or(Value::Null);
        let value = r
            .at(&["databaseRow", field])
            .cloned()
            .unwrap_or(Value::Null);
        let uids = self.file_reference_uids(&config, &r.table(), &uid, &value)?;
        r.set(
            &["databaseRow", field],
            uids.iter()
                .map(i64::to_string)
                .collect::<Vec<_>>()
                .join(","),
        );
        if r.filled(&["inlineCompileExistingChildren"]) {
            for child_uid in self.substituted_workspace_uids(uids)? {
                match self.compile_file_reference(r, field, child_uid, false) {
                    Ok(child) => {
                        let mut children =
                            r.array(&["processedTca", "columns", field, "children"]);
                        children.push(child.data);
                        r.set(&["processedTca", "columns", field, "children"], children);
                    }
                    Err(Error::Exception { class, .. })
                        if class == crate::form_engine::exception::DATABASE_RECORD => {}
                    Err(error) => return Err(error),
                }
            }
        }
        Ok(())
    }

    /// `TcaFiles::resolveFileReferenceOverlays()`: the references of a translated record, with
    /// the not yet translated references of its default language record if configured.
    fn resolve_file_reference_overlays(&self, r: &mut FormData, field: &str) -> Result<(), Error> {
        let config = r.array(&["processedTca", "columns", field, "config"]);
        let mut localized = Vec::new();
        if r.command() == "edit" {
            let uid = r
                .at(&["databaseRow", "uid"])
                .cloned()
                .unwrap_or(Value::Null);
            let value = r
                .at(&["databaseRow", field])
                .cloned()
                .unwrap_or(Value::Null);
            localized = self.file_reference_uids(&config, &r.table(), &uid, &value)?;
        }
        r.set(
            &["databaseRow", field],
            localized
                .iter()
                .map(i64::to_string)
                .collect::<Vec<_>>()
                .join(","),
        );
        let localized = self.substituted_workspace_uids(localized)?;
        if !r.filled(&["inlineCompileExistingChildren"]) {
            return Ok(());
        }
        let default_uid = r
            .at(&["defaultLanguageRow", "uid"])
            .cloned()
            .unwrap_or(Value::Null);
        let default_value = r
            .at(&["defaultLanguageRow", field])
            .cloned()
            .unwrap_or(Value::Null);
        let mut default_uids = self.substituted_workspace_uids(self.file_reference_uids(
            &config,
            &r.table(),
            &default_uid,
            &default_value,
        )?)?;
        let pointer = self
            .utility
            .schema("sys_file_reference")
            .and_then(|schema| schema.translation_origin_pointer_field())
            .unwrap_or_default();
        let show_possible = config
            .at(&["appearance", "showPossibleLocalizationRecords"])
            .is_some_and(Value::to_bool);
        for localized_uid in localized {
            let localized_record =
                match self.record_from_database("sys_file_reference", localized_uid) {
                    Ok(record) => record,
                    Err(Error::Exception { class, .. })
                        if class == crate::form_engine::exception::DATABASE_RECORD =>
                    {
                        continue;
                    }
                    Err(error) => return Err(error),
                };
            let child = self.compile_file_reference(r, field, localized_uid, false)?;
            let mut children = r.array(&["processedTca", "columns", field, "children"]);
            children.push(child.data);
            r.set(&["processedTca", "columns", field, "children"], children);
            if show_possible {
                let origin = localized_record
                    .get(&Key::from(pointer.as_str()))
                    .map(to_int)
                    .unwrap_or(0);
                default_uids.retain(|uid| *uid != origin);
                if let Some(workspace_uid) =
                    self.substituted_workspace_uids(vec![origin])?.first()
                {
                    let workspace_uid = *workspace_uid;
                    default_uids.retain(|uid| *uid != workspace_uid);
                }
            }
        }
        if show_possible {
            for default_uid in default_uids {
                match self.compile_file_reference(r, field, default_uid, true) {
                    Ok(child) => {
                        let mut children =
                            r.array(&["processedTca", "columns", field, "children"]);
                        children.push(child.data);
                        r.set(&["processedTca", "columns", field, "children"], children);
                    }
                    Err(Error::Exception { class, .. })
                        if class == crate::form_engine::exception::DATABASE_RECORD => {}
                    Err(error) => return Err(error),
                }
            }
        }
        Ok(())
    }

    /// `TcaFiles::resolveFileReferenceUids()` with the `RelationHandler`.
    fn file_reference_uids(
        &self,
        config: &Array,
        table: &str,
        uid: &Value,
        value: &Value,
    ) -> Result<Vec<i64>, Error> {
        // getLiveVersionIdOfRecord(): only versioned records have another live version
        if self
            .utility
            .schema(table)
            .is_some_and(|schema| schema.is_workspace_aware())
            && can_be_interpreted_as_integer(uid)
            && typo3_backend_utility::record::get_record(
                &self.utility,
                table,
                &Value::Int(to_int(uid)),
                "t3ver_oid",
                "",
                true,
            )?
            .is_some_and(|row| row.get(&Key::from("t3ver_oid")).map(to_int).unwrap_or(0) > 0)
        {
            return Err(Error::unsupported(
                "file references of workspace versions (getLiveVersionIdOfRecord)",
            ));
        }
        let value = to_string(value);
        let config = config.clone();
        let table = table.to_string();
        let uid = uid.clone();
        let uids = self.with_relation_handler(|handler| {
            handler.start(&value, "sys_file_reference", "", &uid, &table, &config)?;
            Ok(handler.value_array(false))
        })?;
        Ok(uids.iter().map(|uid| to_int(&Value::from(uid.as_str()))).collect())
    }

    /// `TcaFiles::getSubstitutedWorkspacedUids()` in the live workspace.
    fn substituted_workspace_uids(&self, uids: Vec<i64>) -> Result<Vec<i64>, Error> {
        if self.user(|user| user.workspace) != 0 {
            return Err(Error::unsupported(
                "file references in workspaces (getSubstitutedWorkspacedUids)",
            ));
        }
        Ok(uids)
    }

    /// `TcaFiles::compileFileReference()`: a `FormDataCompiler` run of the child.
    fn compile_file_reference(
        &self,
        r: &FormData,
        parent_field: &str,
        child_uid: i64,
        default_language_in_localized_parent: bool,
    ) -> Result<FormData, Error> {
        let top = crate::form_engine::inline::structure_level(&r.array(&["inlineStructure"]), 0)
            .unwrap_or_default();
        let top_value = |own: &str, key: &str| -> Value {
            match r.at(&[own]).filter(|v| v.to_bool()) {
                Some(value) => value.clone(),
                None => top
                    .get(&Key::from(key))
                    .cloned()
                    .unwrap_or_else(|| Value::from("")),
            }
        };
        let mut extra = Array::new();
        extra.insert("isInlineChild", true);
        extra.insert(
            "isInlineDefaultLanguageRecordInLocalizedParentContext",
            default_language_in_localized_parent,
        );
        for key in [
            "inlineStructure",
            "inlineExpandCollapseStateArray",
            "inlineFirstPid",
        ] {
            extra.insert(key, r.at(&[key]).cloned().unwrap_or(Value::Null));
        }
        extra.insert(
            "inlineParentConfig",
            r.array(&["processedTca", "columns", parent_field, "config"]),
        );
        extra.insert(
            "inlineParentUid",
            r.at(&["databaseRow", "uid"])
                .cloned()
                .unwrap_or(Value::Null),
        );
        extra.insert(
            "inlineParentRecordType",
            r.at(&["recordTypeValue"]).cloned().unwrap_or(Value::Null),
        );
        extra.insert("inlineParentTableName", r.table());
        extra.insert("inlineParentFieldName", parent_field);
        extra.insert(
            "inlineTopMostParentUid",
            top_value("inlineTopMostParentUid", "uid"),
        );
        extra.insert(
            "inlineTopMostParentTableName",
            top_value("inlineTopMostParentTableName", "table"),
        );
        extra.insert(
            "inlineTopMostParentFieldName",
            top_value("inlineTopMostParentFieldName", "field"),
        );
        self.compile(super::CompilerInput {
            table: "sys_file_reference".into(),
            vanilla_uid: Value::Int(child_uid),
            command: "edit".into(),
            return_url: r.at(&["returnUrl"]).filter(|v| !v.is_null()).map(to_string),
            default_values: None,
            override_values: None,
            extra,
        })
    }

    /// `TcaInputPlaceholders::getPlaceholderValue()`: a `__row|field|field...` placeholder
    /// resolved through the related records.
    fn placeholder_value(
        &self,
        names: &[String],
        r: &FormData,
        level: usize,
    ) -> Result<String, Error> {
        if level > 99 {
            return Ok(String::new());
        }
        let Some((name, rest)) = names.split_first() else {
            return Ok(String::new());
        };
        let row = r.array(&["databaseRow"]);
        let Some(value) = row.get(&Key::from(name.as_str())).cloned() else {
            return Ok(String::new());
        };
        let Some(Value::Array(config)) = r.at(&["processedTca", "columns", name, "config"]).cloned()
        else {
            return Ok(to_string(&value));
        };
        let (possible, foreign_table): (Array, String) = match string_of(&config, "type").as_str() {
            "select" | "category" => (
                match &value {
                    Value::Array(values) => values
                        .iter()
                        .filter(|(_, v)| v.to_bool())
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect(),
                    _ => Array::new(),
                },
                string_of(&config, "foreign_table"),
            ),
            "group" => {
                let allowed = trim_explode(",", &string_of(&config, "allowed"), true);
                if allowed.len() == 1 {
                    let uids = match &value {
                        Value::Array(items) => items
                            .values()
                            .map(|item| match item {
                                Value::Array(item) => {
                                    item.get(&Key::from("uid")).cloned().unwrap_or(Value::Null)
                                }
                                _ => Value::Null,
                            })
                            .collect(),
                        _ => Array::new(),
                    };
                    (uids, allowed[0].clone())
                } else {
                    (Array::new(), String::new())
                }
            }
            "inline" | "file" => (
                trim_explode(",", &to_string(&value), true)
                    .into_iter()
                    .filter(|uid| Value::from(uid.as_str()).to_bool())
                    .map(Value::from)
                    .collect(),
                string_of(&config, "foreign_table"),
            ),
            _ => (Array::new(), String::new()),
        };
        let mut value = value;
        if !possible.is_empty() && !rest.is_empty() {
            let mut possible = possible;
            let language_aware = |table: &str| {
                self.utility
                    .schema(table)
                    .is_some_and(|schema| schema.is_language_aware())
            };
            if possible.len() > 1
                && language_aware(&foreign_table)
                && r.isset(&["currentSysLanguage"])
            {
                possible = self.possible_uids_by_language(
                    &possible,
                    &foreign_table,
                    r.at(&["currentSysLanguage"]).cloned().unwrap_or(Value::Null),
                )?;
            }
            let uid = possible.get(&Key::Int(0)).map(to_int).unwrap_or(0);
            let mut columns = Array::new();
            columns.push(rest[0].as_str());
            let mut extra = Array::new();
            extra.insert("inlineCompileExistingChildren", false);
            extra.insert("columnsToProcess", columns);
            let mut related = self.compile_group(
                super::CompilerInput {
                    table: foreign_table.clone(),
                    vanilla_uid: Value::Int(uid),
                    command: "edit".into(),
                    return_url: None,
                    default_values: None,
                    override_values: None,
                    extra,
                },
                "tcaInputPlaceholderRecord",
            )?;
            let table = r.table();
            if language_aware(&table)
                && let Some(language_field) = self
                    .utility
                    .schema(&table)
                    .and_then(|schema| schema.language_field())
                && r.isset(&["databaseRow", &language_field])
            {
                related.set(
                    &["currentSysLanguage"],
                    r.at(&["databaseRow", &language_field])
                        .cloned()
                        .unwrap_or(Value::Null),
                );
            }
            value = Value::from(self.placeholder_value(rest, &related, level + 1)?);
        }
        Ok(match value {
            Value::Array(values) => values
                .values()
                .map(to_string)
                .collect::<Vec<_>>()
                .join(", "),
            value => to_string(&value),
        })
    }

    /// `TcaInputPlaceholders::getPossibleUidsByCurrentSysLanguage()`.
    fn possible_uids_by_language(
        &self,
        possible: &Array,
        table: &str,
        current_language: Value,
    ) -> Result<Array, Error> {
        let Some(language_field) = self
            .utility
            .schema(table)
            .and_then(|schema| schema.language_field())
        else {
            return Ok(possible.clone());
        };
        let current = to_int(&current_language);
        let mut query = self.fal()?.fal.query_default_with(&[]);
        let uids: Vec<i64> = possible.values().map(to_int).collect();
        let uid_parameter = query.create_named_parameter_array(uids);
        let language_parameter = query.create_named_parameter_array(vec![current, 0]);
        let condition = query.expr().and(vec![
            query.expr().in_list("uid", &uid_parameter),
            query.expr().in_list(&language_field, &language_parameter),
        ]);
        query
            .select(&["uid", &language_field])
            .from(table, None)
            .and_where(condition)
            .group_by(&[&language_field, "uid"]);
        let rows = query
            .fetch_all()
            .map_err(typo3_backend_utility::database_error)?;
        if rows.is_empty() {
            return Ok(possible.clone());
        }
        let column = |index: usize, name: &str| {
            rows.get(index)
                .and_then(|row| row.get(name))
                .map(typo3_database::Value::as_int)
                .unwrap_or(0)
        };
        let index = if rows.len() == 1 || column(0, &language_field) == current {
            0
        } else {
            1
        };
        Ok(crate::form_engine::list([Value::Int(column(index, "uid"))]))
    }

    /// `TcaInputPlaceholders`.
    pub(super) fn tca_input_placeholders(&self, r: &mut FormData) -> Result<(), Error> {
        for (field, configuration) in r.array(&["processedTca", "columns"]).iter() {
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
            let field = key_string(field);
            let placeholder_string = to_string(placeholder);
            if placeholder_string.starts_with("__row|") {
                let names = trim_explode("|", &placeholder_string, true);
                let value = self.placeholder_value(&names[1..], r, 0)?;
                r.set(
                    &["processedTca", "columns", &field, "config", "placeholder"],
                    value,
                );
            } else if placeholder.to_bool() {
                let translated = self.sl(&placeholder_string)?;
                r.set(
                    &["processedTca", "columns", &field, "config", "placeholder"],
                    translated,
                );
            }
            if !r.filled(&["processedTca", "columns", &field, "config", "placeholder"]) {
                r.unset(&["processedTca", "columns", &field, "config", "placeholder"]);
            }
        }
        Ok(())
    }
}
