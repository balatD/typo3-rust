//! The relation providers: `TcaGroup`, `TcaFolder`, `TcaInlineConfiguration`, `TcaInline`,
//! `TcaFiles` and `TcaInputPlaceholders`. Inline children (IRRE) and existing file references
//! (FAL) are not ported.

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
        for (_, configuration) in r.array(&["processedTca", "columns"]).iter() {
            if let Value::Array(configuration) = configuration
                && configuration
                    .at(&["config", "type"])
                    .map(to_string)
                    .as_deref()
                    == Some("inline")
            {
                return Err(Error::unsupported("inline relations (IRRE) in FormEngine"));
            }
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
        if r.filled(&["isInlineChild"]) {
            return Err(Error::unsupported("inline children (IRRE)"));
        }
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
                return Err(Error::unsupported("inline fields (IRRE)"));
            }
        }
        Ok(())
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
                && !config
                    .at(&["inline", "parentSysLanguageUid"])
                    .is_some_and(|v| !v.is_null())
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
            if r.at(&["defaultLanguageRow"]).is_some_and(|v| !v.is_null()) && r.command() != "edit"
            {
                r.set(&["databaseRow", &field], "");
                continue;
            }
            let table = r.table();
            let uid = r
                .at(&["databaseRow", "uid"])
                .cloned()
                .unwrap_or(Value::Null);
            let value = r.string(&["databaseRow", &field]);
            let uids = self.with_relation_handler(|handler| {
                handler.start(&value, "sys_file_reference", "", &uid, &table, &config)?;
                Ok(handler.value_array(false))
            })?;
            if !uids.is_empty() {
                return Err(Error::unsupported("file references in FormEngine (FAL)"));
            }
            r.set(&["databaseRow", &field], "");
        }
        Ok(())
    }

    /// `TcaInputPlaceholders` for placeholders of labels; `__row|` references to related
    /// records are not ported.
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
                if names.len() > 2 {
                    return Err(Error::unsupported(
                        "placeholders of related records (__row|...)",
                    ));
                }
                let value = match names.get(1) {
                    Some(name) => match r.at(&["databaseRow", name]) {
                        Some(Value::Array(values)) => values
                            .values()
                            .map(to_string)
                            .collect::<Vec<_>>()
                            .join(", "),
                        Some(value) => to_string(value),
                        None => String::new(),
                    },
                    None => String::new(),
                };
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
