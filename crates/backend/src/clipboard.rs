//! `Clipboard` of the backend user: the pads in the module data (`clipboard`), the current pad,
//! the commands (`setCmd()`), the elements of a table, the access check of the current pad, the
//! selection and paste URLs, the confirmation messages and the data of the clipboard panel
//! (`getClipboardData()`) for records and files (`_FILE`); `ClipboardController` and
//! `ContextMenuController::clipboardAction()`.

use std::collections::HashSet;

use typo3_fluid_typo3::icon::IconSize;
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::php::{htmlspecialchars, key_string, path, to_int, to_string};
use crate::shell::Shell;

const CORE: &str = "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:";

/// `JsConfirmation::COPY_MOVE_PASTE`.
const COPY_MOVE_PASTE: i64 = 2;

/// `CountMode` of `confirmMsgText()`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CountMode {
    Current,
    All,
}

/// `Clipboard` after `initializeClipboard()`.
pub(crate) struct Clipboard {
    /// `$this->clipData`.
    pub clip_data: Array,
    /// `$this->current`.
    pub current: String,
    pub number_of_pads: i64,
    /// `$this->lockToNormal`.
    pub lock_to_normal: bool,
    /// `$this->changed`.
    pub changed: bool,
    /// The tables `TcaSchemaFactory::has()` knows.
    tables: HashSet<String>,
}

/// `explode('|', $reference)` into table and uid.
fn split_reference(reference: &str) -> (String, String) {
    let mut parts = reference.split('|');
    (
        parts.next().unwrap_or_default().to_string(),
        parts.next().unwrap_or_default().to_string(),
    )
}

impl Clipboard {
    /// `initializeClipboard()`.
    pub fn initialize(shell: &Shell<'_, '_>) -> Result<Self, Error> {
        let ts_config = shell.ts_config()?;
        let save = path(&ts_config, &["options.", "saveClipboard"]).is_some_and(Value::to_bool);
        let stored = {
            let user = shell.scope.user.borrow();
            let user = user.as_ref().expect("backend user");
            user.module_data(
                &shell.scope.auth(),
                "clipboard",
                if save { "" } else { "ses" },
            )
        };
        let mut data = match stored {
            Some(Value::Array(data)) => data,
            _ => Array::new(),
        };
        if data.get(&Key::from("normal")).is_none() {
            data.insert("normal", Array::new());
        }
        let number_of_pads = path(&ts_config, &["options.", "clipboardNumberPads"])
            .map(to_int)
            .unwrap_or(3)
            .clamp(0, 20);
        let mut clip_data = Array::new();
        clip_data.insert(
            "normal",
            match data.get(&Key::from("normal")) {
                Some(Value::Array(normal)) => Value::Array(normal.clone()),
                _ => Value::Array(Array::new()),
            },
        );
        for pad in 1..=number_of_pads {
            let index = format!("tab_{pad}");
            let value = match data.get(&Key::from(index.as_str())) {
                Some(Value::Array(pad)) => Value::Array(pad.clone()),
                _ => Value::Array(Array::new()),
            };
            clip_data.insert(index.as_str(), value);
        }
        let current = data
            .get(&Key::from("current"))
            .map(to_string)
            .unwrap_or_default();
        let current = if clip_data.get(&Key::from(current.as_str())).is_some() {
            current
        } else {
            "normal".to_string()
        };
        clip_data.insert("current", current.as_str());
        Ok(Self {
            clip_data,
            current,
            number_of_pads,
            lock_to_normal: false,
            changed: false,
            tables: shell
                .scope
                .instance
                .tca
                .table_names()
                .iter()
                .map(|table| table.to_string())
                .collect(),
        })
    }

    /// `lockToNormal()`: the context menu works on the normal pad only.
    pub fn lock_to_normal(&mut self) {
        self.lock_to_normal = true;
        self.current = "normal".to_string();
    }

    /// `hasElements()`.
    pub fn has_elements(&self) -> bool {
        self.clip_data.values().any(|pad| match pad {
            Value::Array(pad) => matches!(pad.get(&Key::from("el")), Some(Value::Array(elements)) if !elements.is_empty()),
            _ => false,
        })
    }

    fn pad(&self, identifier: &str) -> Option<&Array> {
        match self.clip_data.get(&Key::from(identifier)) {
            Some(Value::Array(pad)) => Some(pad),
            _ => None,
        }
    }

    /// `$this->clipData[$pad]['el']`, if it is an array.
    fn elements(&self, identifier: &str) -> Option<&Array> {
        match self.pad(identifier)?.get(&Key::from("el")) {
            Some(Value::Array(elements)) => Some(elements),
            _ => None,
        }
    }

    /// `$this->clipData[$pad][$name] = $value`.
    fn set_pad_entry(&mut self, identifier: &str, name: &str, value: Value) {
        let mut pad = self.pad(identifier).cloned().unwrap_or_default();
        pad.insert(name, value);
        self.clip_data.insert(identifier, Value::Array(pad));
    }

    /// `elFromTable($matchTable, $padIdentifier)`: the references of the pad (the current one
    /// for an empty identifier) with their values, uids on numeric pads.
    pub fn el_from_table_of_pad(&self, match_table: &str, pad: &str) -> Vec<(String, Value)> {
        let pad = if pad.is_empty() || pad == "0" {
            self.current.as_str()
        } else {
            pad
        };
        let Some(elements) = self.elements(pad) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for (reference, value) in elements.iter() {
            if !value.to_bool() {
                continue;
            }
            let reference = key_string(reference);
            let (table, uid) = split_reference(&reference);
            if table != "_FILE" {
                if (match_table.is_empty() || table == match_table) && self.tables.contains(&table)
                {
                    let value = if pad == "normal" {
                        value.clone()
                    } else {
                        Value::from(uid)
                    };
                    out.push((reference, value));
                }
            } else if table == match_table {
                out.push((reference, value.clone()));
            }
        }
        out
    }

    /// `elFromTable($table)` of the current pad.
    pub fn el_from_table(&self, table: &str) -> Vec<(String, Value)> {
        self.el_from_table_of_pad(table, "")
    }

    /// `isElements()`.
    fn is_elements(&self) -> bool {
        self.elements(&self.current)
            .is_some_and(|elements| !elements.is_empty())
    }

    /// `setCmd()`.
    pub fn set_cmd(&mut self, command: &Array) -> Result<(), Error> {
        let elements = match command.get(&Key::from("el")) {
            Some(Value::Array(elements)) => elements.clone(),
            _ => Array::new(),
        };
        for (key, value) in elements.iter() {
            if self.current == "normal" {
                self.clip_data.remove(&Key::from("normal"));
            }
            if value.to_bool() {
                let current = self.current.clone();
                let mut pad = self.pad(&current).cloned().unwrap_or_default();
                let mut list = match pad.get(&Key::from("el")) {
                    Some(Value::Array(list)) => list.clone(),
                    _ => Array::new(),
                };
                list.insert(key.clone(), value.clone());
                pad.insert("el", Value::Array(list));
                self.clip_data.insert(current.as_str(), Value::Array(pad));
            } else {
                self.remove_element(&key_string(key));
            }
            self.changed = true;
        }
        if let Some(pad) = command
            .get(&Key::from("setP"))
            .filter(|pad| pad.to_bool())
            .map(to_string)
        {
            self.set_current_pad(&pad);
        }
        if let Some(reference) = command
            .get(&Key::from("remove"))
            .filter(|reference| reference.to_bool())
            .map(to_string)
        {
            self.remove_element(&reference);
            self.changed = true;
        }
        if let Some(pad) = command
            .get(&Key::from("removeAll"))
            .filter(|pad| pad.to_bool())
            .map(to_string)
        {
            self.clip_data.insert(pad.as_str(), Array::new());
            self.changed = true;
        }
        if let Some(mode) = command
            .get(&Key::from("setCopyMode"))
            .filter(|mode| !mode.is_null())
        {
            let mode = if mode.to_bool() { "copy" } else { "" };
            let current = self.current.clone();
            self.set_pad_entry(&current, "mode", Value::from(mode));
            self.changed = true;
        }
        Ok(())
    }

    /// `setCurrentPad()`.
    pub fn set_current_pad(&mut self, identifier: &str) {
        if !self.lock_to_normal && self.current != identifier {
            if self.clip_data.get(&Key::from(identifier)).is_some() {
                self.current = identifier.to_string();
                self.clip_data.insert("current", identifier);
            }
            if self.current != "normal" || !self.is_elements() {
                let current = self.current.clone();
                self.set_pad_entry(&current, "mode", Value::from(""));
            }
            self.changed = true;
        }
    }

    /// `cleanUpCBC()`: the selected references of a table.
    pub fn clean_up_cbc(&self, cbc: &Array, table: &str, remove_deselected: bool) -> Array {
        cbc.iter()
            .filter(|(reference, value)| {
                let (reference_table, _) = split_reference(&key_string(reference));
                reference_table == table && (!remove_deselected || value.to_bool())
            })
            .map(|(reference, value)| (reference.clone(), value.clone()))
            .collect()
    }

    /// `removeElement()`: removes an element of the current pad.
    pub fn remove_element(&mut self, key: &str) {
        let current = self.current.clone();
        if let Some(mut elements) = self.elements(&current).cloned() {
            elements.remove(&Key::from(key));
            self.set_pad_entry(&current, "el", Value::Array(elements));
        }
        self.changed = true;
    }

    /// `cleanCurrent()`: removes the elements of the current pad which no longer exist or the
    /// user may not see.
    pub fn clean_current(&mut self, shell: &Shell<'_, '_>) -> Result<(), Error> {
        let Some(elements) = self.elements(&self.current).cloned() else {
            return Ok(());
        };
        for (reference, value) in elements.iter() {
            let reference = key_string(reference);
            let (table, uid) = split_reference(&reference);
            let unset = if !value.to_bool() {
                true
            } else if table == "_FILE" {
                let fal = crate::fal::fal(shell)?;
                match typo3_resource::factory::retrieve_file_or_folder_object(
                    &fal.fal,
                    &to_string(value),
                ) {
                    Ok(Some(typo3_resource::factory::FileOrFolder::File(
                        typo3_resource::AnyFile::File(file),
                    ))) => !file
                        .check_action_permission(&fal.fal, "read")
                        .map_err(crate::fal::fal_error)?,
                    Ok(Some(typo3_resource::factory::FileOrFolder::Folder(folder))) => !folder
                        .check_action_permission(&fal.fal, "read")
                        .map_err(crate::fal::fal_error)?,
                    Ok(_) => false,
                    Err(error)
                        if error
                            .is(typo3_resource::class::INSUFFICIENT_FOLDER_ACCESS_PERMISSIONS)
                            || error.is(typo3_resource::class::RESOURCE_DOES_NOT_EXIST) =>
                    {
                        true
                    }
                    Err(error) => return Err(crate::fal::fal_error(error)),
                }
            } else {
                !is_record_access_allowed(shell, &table, to_int(&Value::from(uid)))?
            };
            if unset {
                self.remove_element(&reference);
            }
        }
        Ok(())
    }

    /// `endClipboard()`: saves a changed clipboard to the module data.
    pub fn end_clipboard(&mut self, shell: &Shell<'_, '_>) -> Result<(), Error> {
        if self.changed {
            let scope = shell.scope;
            let ctx = scope.auth();
            let mut user = scope.user.borrow_mut();
            let user = user.as_mut().expect("backend user");
            user.push_module_data(
                &ctx,
                "clipboard",
                Value::Array(self.clip_data.clone()),
                false,
            )?;
        }
        self.changed = false;
        Ok(())
    }

    /// `currentMode()`.
    pub fn current_mode(&self) -> &'static str {
        match self
            .pad(&self.current)
            .and_then(|pad| pad.get(&Key::from("mode")))
            .map(to_string)
        {
            Some(mode) if mode == "copy" => "copy",
            _ => "cut",
        }
    }

    /// `isSelected($table, $uid)`: the mode of a selected record, empty otherwise.
    pub fn is_selected(&self, table: &str, uid: &str) -> String {
        let key = format!("{table}|{uid}");
        let selected = self
            .elements(&self.current)
            .and_then(|elements| elements.get(&Key::from(key.as_str())))
            .is_some_and(Value::to_bool);
        if !selected {
            return String::new();
        }
        if self.current == "normal" {
            self.current_mode().to_string()
        } else {
            "any".to_string()
        }
    }

    /// `getSelectedRecord()`: the first element of the current pad with `_RECORD_TITLE`.
    pub fn selected_record(&self, shell: &Shell<'_, '_>) -> Result<Array, Error> {
        let elements = self.el_from_table("");
        let reference = elements
            .first()
            .map(|(reference, _)| reference.clone())
            .unwrap_or_default();
        let (table, uid) = split_reference(&reference);
        let uid = to_int(&Value::from(uid));
        if self.is_selected(&table, &uid.to_string()).is_empty() {
            return Ok(Array::new());
        }
        let utility = shell.utility();
        let mut record =
            typo3_backend_utility::record::get_record_wsol(&utility, &table, uid, "*")?
                .ok_or_else(|| Error::unsupported("a deleted record selected on the clipboard"))?;
        let title = typo3_backend_utility::record::get_record_title(
            &utility, &table, &record, false, true,
        )?;
        record.insert("_RECORD_TITLE", title);
        Ok(record)
    }

    /// `buildUrl()`: the current route with the request's query parameters and `parameters`.
    fn build_url(&self, shell: &Shell<'_, '_>, parameters: Array) -> Result<String, Error> {
        let mut query = shell.request.query.clone();
        for (key, value) in parameters.iter() {
            query.insert(key.clone(), value.clone());
        }
        let route = shell
            .request
            .route
            .as_ref()
            .map(|result| result.route.identifier.clone())
            .unwrap_or_default();
        shell.uri(&route, &query)
    }

    /// `selUrlDB()`: the URL of the current route selecting (or deselecting) a record.
    pub fn sel_url_db(
        &self,
        shell: &Shell<'_, '_>,
        table: &str,
        uid: i64,
        copy: bool,
        deselect: bool,
    ) -> Result<String, Error> {
        let mut elements = Array::new();
        elements.insert(
            format!("{table}|{uid}").as_str(),
            if deselect { 0 } else { 1 },
        );
        let command: Array = [
            ("el", Value::Array(elements)),
            ("setCopyMode", Value::Int(i64::from(copy))),
        ]
        .into_iter()
        .collect();
        self.build_url(shell, [("CB", Value::Array(command))].into_iter().collect())
    }

    /// `selUrlFile()`: the URL of the current route selecting (or deselecting) a file or folder.
    pub fn sel_url_file(
        &self,
        shell: &Shell<'_, '_>,
        path: &str,
        copy: bool,
        deselect: bool,
    ) -> Result<String, Error> {
        let mut elements = Array::new();
        elements.insert(
            format!("_FILE|{}", crate::file_list::md5(path)).as_str(),
            if deselect { "" } else { path },
        );
        let command: Array = [
            ("el", Value::Array(elements)),
            ("setCopyMode", Value::Int(i64::from(copy))),
        ]
        .into_iter()
        .collect();
        self.build_url(shell, [("CB", Value::Array(command))].into_iter().collect())
    }

    /// `pasteUrl()`: `tce_db` (`tce_file` for files) pasting the elements of the current pad into
    /// (positive) or after (negative) the target.
    pub fn paste_url(
        &self,
        shell: &Shell<'_, '_>,
        table: &str,
        identifier: &str,
        set_redirect: bool,
        update: Option<Array>,
    ) -> Result<String, Error> {
        let mut command: Array = [
            ("paste", Value::from(format!("{table}|{identifier}"))),
            ("pad", Value::from(self.current.as_str())),
        ]
        .into_iter()
        .collect();
        let mut parameters = Array::new();
        if set_redirect {
            let redirect = self.build_url(
                shell,
                [("CB", Value::Array(Array::new()))].into_iter().collect(),
            )?;
            parameters.insert("redirect", redirect);
        }
        if let Some(update) = update {
            command.insert("update", Value::Array(update));
        }
        let mut url_parameters: Array = [("CB", Value::Array(command))].into_iter().collect();
        for (key, value) in parameters.iter() {
            url_parameters.insert(key.clone(), value.clone());
        }
        shell.uri(
            if table == "_FILE" {
                "tce_file"
            } else {
                "tce_db"
            },
            &url_parameters,
        )
    }

    /// `confirmMsgText('_FILE', $path, $type)`: the confirmation message of pasting files.
    pub fn confirm_msg_text_file(
        &self,
        shell: &Shell<'_, '_>,
        reference: &str,
        kind: &str,
    ) -> Result<String, Error> {
        let confirm = {
            let scope = shell.scope;
            let mut user = scope.user.borrow_mut();
            let user = user.as_mut().expect("backend user");
            user.js_confirmation(&scope.auth(), COPY_MOVE_PASTE)?
        };
        if !confirm {
            return Ok(String::new());
        }
        let selected = self.el_from_table("_FILE");
        let label = format!(
            "{CORE}mess.{}{}_{kind}",
            if self.current_mode() == "copy" {
                "copy"
            } else {
                "move"
            },
            if self.current == "normal" { "" } else { "cb" }
        );
        let message = shell.sl(&label)?;
        let record_title = typo3_php::standard::basename(reference).to_string();
        let selected_title = if self.current == "normal" {
            selected
                .first()
                .map(|(_, value)| typo3_php::standard::basename(&to_string(value)).to_string())
                .unwrap_or_default()
        } else {
            selected.len().to_string()
        };
        Ok(typo3_backend_utility::php::sprintf(
            &message,
            &[
                &typo3_backend_utility::php::fixed_lgd_cs(&selected_title, 30),
                &typo3_backend_utility::php::fixed_lgd_cs(&record_title, 30),
            ],
        ))
    }

    /// `confirmMsgText()`: the confirmation message of pasting into or after a record.
    pub fn confirm_msg_text(
        &self,
        shell: &Shell<'_, '_>,
        table: &str,
        reference: Option<&Array>,
        kind: &str,
        count_mode: CountMode,
    ) -> Result<String, Error> {
        let confirm = {
            let scope = shell.scope;
            let mut user = scope.user.borrow_mut();
            let user = user.as_mut().expect("backend user");
            user.js_confirmation(&scope.auth(), COPY_MOVE_PASTE)?
        };
        if !confirm {
            return Ok(String::new());
        }
        let selected = match count_mode {
            CountMode::Current => self.el_from_table(table),
            CountMode::All => self.el_from_table(""),
        };
        let label = format!(
            "{CORE}mess.{}{}_{kind}",
            if self.current_mode() == "copy" {
                "copy"
            } else {
                "move"
            },
            if self.current == "normal" { "" } else { "cb" }
        );
        let message = shell.sl(&label)?;
        if table == "_FILE" {
            return Err(Error::unsupported(
                "confirming the paste of files into records",
            ));
        }
        let utility = shell.utility();
        let record_title = match reference {
            None if table == "pages" => crate::page::sitename(shell.scope),
            Some(reference) => typo3_backend_utility::record::get_record_title(
                &utility, table, reference, false, true,
            )?,
            None => {
                return Err(Error::engine(
                    "getRecordTitle(): Argument #2 ($row) must be of type array",
                ));
            }
        };
        let selected_title = if self.current == "normal" {
            let record = self.selected_record(shell)?;
            record
                .get(&Key::from("_RECORD_TITLE"))
                .map(to_string)
                .unwrap_or_default()
        } else {
            selected.len().to_string()
        };
        Ok(typo3_backend_utility::php::sprintf(
            &message,
            &[
                &typo3_backend_utility::php::fixed_lgd_cs(&selected_title, 30),
                &typo3_backend_utility::php::fixed_lgd_cs(&record_title, 30),
            ],
        ))
    }

    /// `getTabInfo()`: the copy mode of the normal pad or the element count of a numeric pad.
    fn tab_info(&self, shell: &Shell<'_, '_>, pad: &str, table: &str) -> Result<String, Error> {
        let count = self.el_from_table_of_pad(table, pad).len();
        if count == 0 {
            return Ok(String::new());
        }
        let mode = self
            .pad("normal")
            .and_then(|normal| normal.get(&Key::from("mode")))
            .map(to_string)
            .unwrap_or_default();
        let label = htmlspecialchars(&shell.sl(&format!(
            "{CORE}{}",
            if mode == "copy" { "cm.copy" } else { "cm.cut" }
        ))?);
        Ok(format!(
            " ({})",
            if pad == "normal" {
                label
            } else {
                htmlspecialchars(&count.to_string())
            }
        ))
    }

    /// `getTabItems()`: the records of a pad with their translations; records which no longer
    /// exist are removed.
    fn tab_items(
        &mut self,
        shell: &Shell<'_, '_>,
        pad: &str,
        current_table: &str,
    ) -> Result<Vec<Value>, Error> {
        let Some(elements) = self.elements(pad).cloned() else {
            return Ok(Vec::new());
        };
        let mut records = Vec::new();
        for (reference, value) in elements.iter() {
            if !value.to_bool() {
                continue;
            }
            let reference_key = reference.clone();
            let (table, uid) = split_reference(&key_string(reference));
            if table == "_FILE" {
                match self.file_item(shell, &to_string(value), current_table == "_FILE")? {
                    Some(item) => records.push(item),
                    None => {
                        if let Some(mut list) = self.elements(pad).cloned() {
                            list.remove(&reference_key);
                            self.set_pad_entry(pad, "el", Value::Array(list));
                        }
                        self.changed = true;
                    }
                }
                continue;
            }
            let uid = to_int(&Value::from(uid));
            let utility = shell.utility();
            let record = if utility.schema(&table).is_some() {
                typo3_backend_utility::record::get_record_wsol(&utility, &table, uid, "*")?
            } else {
                None
            };
            let Some(record) = record else {
                if let Some(mut list) = self.elements(pad).cloned() {
                    list.remove(&reference_key);
                    self.set_pad_entry(pad, "el", Value::Array(list));
                }
                self.changed = true;
                continue;
            };
            let requested = current_table != "_FILE";
            let title = typo3_backend_utility::record::get_record_title(
                &utility, &table, &record, false, true,
            )?;
            let title = htmlspecialchars(&typo3_backend_utility::record::crop_to_title_length(
                &utility, &title, 0,
            ));
            records.push(Value::Array(
                [
                    ("identifier", Value::from(format!("{table}|{uid}"))),
                    ("icon", Value::from(record_icon(shell, &table, &record)?)),
                    (
                        "title",
                        Value::from(link_item_text(shell, &title, &record, requested)?),
                    ),
                    ("infoDataDispatch", info_data_dispatch(&table, uid)),
                ]
                .into_iter()
                .collect(),
            ));
            records.extend(localizations(shell, &table, &record, requested)?);
        }
        self.end_clipboard(shell)?;
        Ok(records)
    }

    /// The item of a file or folder of `getTabItems()`, `None` when it does not exist.
    fn file_item(
        &self,
        shell: &Shell<'_, '_>,
        path: &str,
        requested: bool,
    ) -> Result<Option<Value>, Error> {
        let fal = crate::fal::fal(shell)?;
        let fal_error = crate::fal::fal_error;
        let resource = typo3_resource::factory::retrieve_file_or_folder_object(&fal.fal, path)
            .map_err(fal_error)?;
        let (identifiers, name, size, parent) = match resource {
            Some(typo3_resource::factory::FileOrFolder::Folder(folder)) => (
                crate::fal::folder_icon_identifiers(&fal.fal, &folder, false, false)?,
                folder.name().to_string(),
                String::new(),
                folder.parent_folder(&fal.fal).map_err(fal_error)?,
            ),
            Some(typo3_resource::factory::FileOrFolder::File(typo3_resource::AnyFile::File(
                file,
            ))) => {
                if file.is_image(&fal.fal).map_err(fal_error)?
                    || file.is_media_file(&fal.fal).map_err(fal_error)?
                {
                    return Err(Error::unsupported("thumbnails of images on the clipboard"));
                }
                (
                    crate::fal::file_icon_identifiers(shell, &fal.fal, &file)?,
                    file.name(),
                    format!(
                        "({}bytes)",
                        crate::file_list::format_size(file.size(&fal.fal).map_err(fal_error)?, "")
                    ),
                    file.parent_folder(&fal.fal).map_err(fal_error)?,
                )
            }
            _ => return Ok(None),
        };
        let icon = crate::fal::icon(shell, &identifiers, IconSize::Small)?;
        icon.set_title(Some(&format!("{name} {size}")));
        let text = htmlspecialchars(&typo3_backend_utility::record::crop_to_title_length(
            &shell.utility(),
            &name,
            0,
        ));
        let title = if requested {
            let parameters: Array = [("id", Value::from(parent.combined_identifier()))]
                .into_iter()
                .collect();
            format!(
                "<a href=\"{}\">{text}</a>",
                htmlspecialchars(&shell.uri("media_management", &parameters)?)
            )
        } else {
            format!("<span class=\"text-variant\">{text}</span>")
        };
        let arguments: Array = [Value::from("_FILE"), Value::from(path)]
            .into_iter()
            .collect();
        Ok(Some(Value::Array(
            [
                (
                    "identifier",
                    Value::from(format!("_FILE|{}", crate::file_list::md5(path))),
                ),
                (
                    "icon",
                    Value::from(icon.render(None).map_err(crate::view::fluid_error)?),
                ),
                ("title", Value::from(title)),
                ("thumb", Value::from("")),
                (
                    "infoDataDispatch",
                    Value::Array(
                        [
                            ("action", Value::from("TYPO3.InfoWindow.showItem")),
                            (
                                "args",
                                Value::from(crate::shell::json_for_html_attribute(&Value::Array(
                                    arguments,
                                ))),
                            ),
                        ]
                        .into_iter()
                        .collect(),
                    ),
                ),
            ]
            .into_iter()
            .collect(),
        )))
    }

    /// `getClipboardData($table)`: the pads with the items of the current one.
    pub fn clipboard_data(&mut self, shell: &Shell<'_, '_>, table: &str) -> Result<Array, Error> {
        let mut data: Array = [
            ("current", Value::from(self.current.as_str())),
            ("copyMode", Value::from(self.current_mode())),
            (
                "elementCount",
                Value::Int(self.el_from_table(table).len() as i64),
            ),
        ]
        .into_iter()
        .collect();
        let mut tabs = Array::new();
        let mut pads = vec![(
            "normal".to_string(),
            shell.sl(&format!("{CORE}labels.normal"))?,
            shell.sl(&format!("{CORE}labels.normal-description"))?,
        )];
        for pad in 1..=self.number_of_pads {
            pads.push((
                format!("tab_{pad}"),
                typo3_backend_utility::php::sprintf(
                    &shell.sl(&format!("{CORE}labels.cliptabs-name"))?,
                    &[&pad.to_string()],
                ),
                shell.sl(&format!("{CORE}labels.cliptabs-description"))?,
            ));
        }
        for (identifier, title, description) in pads {
            let info = self.tab_info(shell, &identifier, table)?;
            let items = if self.current == identifier {
                self.tab_items(shell, &identifier, table)?
            } else {
                Vec::new()
            };
            tabs.push(Value::Array(
                [
                    ("identifier", Value::from(identifier)),
                    ("info", Value::from(info)),
                    ("title", Value::from(title)),
                    ("description", Value::from(description)),
                    ("items", Value::Array(items.into_iter().collect())),
                ]
                .into_iter()
                .collect(),
            ));
        }
        data.insert("tabs", Value::Array(tabs));
        Ok(data)
    }
}

/// The small icon of a record as markup.
fn record_icon(shell: &Shell<'_, '_>, table: &str, record: &Array) -> Result<String, Error> {
    shell
        .scope
        .backend
        .icon_factory
        .get_icon_for_record(table, record, IconSize::Small)
        .and_then(|icon| icon.render(None))
        .map_err(crate::view::fluid_error)
}

/// `['action' => 'TYPO3.InfoWindow.showItem', 'args' => ...]` of a clipboard item.
fn info_data_dispatch(table: &str, uid: i64) -> Value {
    let arguments: Array = [Value::from(table), Value::Int(uid)].into_iter().collect();
    Value::Array(
        [
            ("action", Value::from("TYPO3.InfoWindow.showItem")),
            (
                "args",
                Value::from(crate::shell::json_for_html_attribute(&Value::Array(
                    arguments,
                ))),
            ),
        ]
        .into_iter()
        .collect(),
    )
}

/// `linkItemText()` of a record: a link to its page in the List module.
fn link_item_text(
    shell: &Shell<'_, '_>,
    text: &str,
    record: &Array,
    requested: bool,
) -> Result<String, Error> {
    if !requested {
        return Ok(format!("<span class=\"text-variant\">{text}</span>"));
    }
    let parameters: Array = [(
        "id",
        record
            .get(&Key::from("pid"))
            .cloned()
            .unwrap_or(Value::Null),
    )]
    .into_iter()
    .collect();
    Ok(format!(
        "<a href=\"{}\">{text}</a>",
        htmlspecialchars(&shell.uri("records", &parameters)?)
    ))
}

/// `getLocalizations()`: the translations of a record on the clipboard.
fn localizations(
    shell: &Shell<'_, '_>,
    table: &str,
    record: &Array,
    requested: bool,
) -> Result<Vec<Value>, Error> {
    let utility = shell.utility();
    let Some(schema) = utility.schema(table) else {
        return Ok(Vec::new());
    };
    let (Some(language_field), Some(pointer_field)) = (
        schema.language_field(),
        schema.translation_origin_pointer_field(),
    ) else {
        return Ok(Vec::new());
    };
    let workspace = shell
        .scope
        .user
        .borrow()
        .as_ref()
        .map(|user| user.workspace)
        .unwrap_or(0);
    let mut restrictions = typo3_database::Restrictions::default();
    restrictions.add(typo3_database::Restriction::Deleted);
    restrictions.add(typo3_database::Restriction::Workspace {
        workspace_id: workspace,
        include_all_versioned_records: false,
    });
    let mut query = shell.scope.database.query_builder(restrictions);
    let uid = query.create_named_parameter(record.get(&Key::from("uid")).map(to_int).unwrap_or(0));
    let default_language = query.create_named_parameter(0);
    let expression = query.expr();
    let pointer = expression.eq(&pointer_field, &uid);
    let language = expression.neq(&language_field, &default_language);
    query
        .select_literal(vec!["*".into()])
        .from(table, None)
        .and_where(pointer)
        .and_where(language)
        .order_by(&language_field, typo3_database::Order::Asc);
    let rows = query
        .fetch_all()
        .map_err(typo3_backend_utility::database_error)?;
    let mut records = Vec::new();
    for row in rows {
        let row = typo3_authentication::row_to_array(&row);
        let title =
            typo3_backend_utility::record::get_record_title(&utility, table, &row, false, true)?;
        let mut title = htmlspecialchars(&typo3_backend_utility::record::crop_to_title_length(
            &utility, &title, 0,
        ));
        if !requested {
            title = format!("<span class=\"text-variant\">{title}</span>");
        }
        records.push(Value::Array(
            [
                ("icon", Value::from(record_icon(shell, table, &row)?)),
                ("title", Value::from(title)),
                (
                    "infoDataDispatch",
                    info_data_dispatch(table, row.get(&Key::from("uid")).map(to_int).unwrap_or(0)),
                ),
            ]
            .into_iter()
            .collect(),
        ));
    }
    Ok(records)
}

/// `isRecordAccessAllowed()`: the record exists, its table may be read and its page shown.
fn is_record_access_allowed(shell: &Shell<'_, '_>, table: &str, uid: i64) -> Result<bool, Error> {
    let utility = shell.utility();
    let Some(row) = typo3_backend_utility::record::get_record(
        &utility,
        table,
        &Value::Int(uid),
        "uid,pid",
        "",
        true,
    )?
    else {
        return Ok(false);
    };
    let scope = shell.scope;
    let user = scope.user.borrow();
    let user = user.as_ref().expect("backend user");
    if !user.check("tables_select", table) {
        return Ok(false);
    }
    let schema = utility
        .schema(table)
        .ok_or_else(|| Error::unsupported("clipboard elements of tables without TCA"))?;
    let field = |name: &str| row.get(&Key::from(name)).map(to_int).unwrap_or(0);
    let pid = if table == "pages" {
        field("uid")
    } else {
        field("pid")
    };
    if pid == 0 {
        return Ok(user.is_admin()
            || schema.root_level() == 0
            || schema.ignores_root_level_restriction());
    }
    let Some(page) = typo3_backend_utility::record::get_record(
        &utility,
        "pages",
        &Value::Int(pid),
        "*",
        "",
        true,
    )?
    else {
        return Ok(false);
    };
    user.does_user_have_access(
        &scope.auth(),
        &page,
        typo3_authentication::user::Permission::PAGE_SHOW,
    )
}

/// `ClipboardController::processRequest()`.
pub(crate) fn process_request(
    scope: &crate::application::Scope<'_>,
    request: &crate::application::BackendRequest,
) -> Result<typo3_frontend::Response, Error> {
    let shell = Shell::new(scope, request)?;
    let mut clipboard = Clipboard::initialize(&shell)?;
    let command = match request
        .body
        .as_ref()
        .and_then(|body| body.get(&Key::from("CB")))
    {
        Some(Value::Array(command)) => command.clone(),
        None | Some(Value::Null) => Array::new(),
        Some(other) => [other.clone()].into_iter().collect(),
    };
    if !command.is_empty() {
        clipboard.set_cmd(&command)?;
    }
    clipboard.clean_current(&shell)?;
    clipboard.end_clipboard(&shell)?;
    let action = request
        .query
        .get(&Key::from("action"))
        .map(to_string)
        .unwrap_or_default();
    let data = if action == "getClipboardData" {
        let table = request
            .body
            .as_ref()
            .and_then(|body| body.get(&Key::from("table")))
            .map(to_string)
            .unwrap_or_default();
        let mut data = clipboard.clipboard_data(&shell, &table)?;
        let success = !data.is_empty();
        let misc = "LLL:EXT:core/Resources/Private/Language/locallang_misc.xlf:";
        let mut labels = Array::new();
        for (name, label) in [
            ("clipboard", format!("{CORE}buttons.clipboard")),
            ("copyElements", format!("{misc}copyElements")),
            ("moveElements", format!("{misc}moveElements")),
            ("copy", format!("{CORE}cm.copy")),
            ("cut", format!("{CORE}cm.cut")),
            ("info", format!("{CORE}cm.info")),
            ("removeAll", format!("{CORE}buttons.removeAll")),
            ("removeItem", format!("{CORE}labels.removeItem")),
            ("element", format!("{CORE}labels.clipboardElement")),
            ("control", format!("{CORE}labels._CONTROL_")),
        ] {
            labels.insert(name, shell.sl(&label)?);
        }
        data.insert("labels", Value::Array(labels));
        [
            ("success", Value::Bool(success)),
            ("data", Value::Array(data)),
        ]
        .into_iter()
        .collect::<Array>()
    } else {
        [
            ("success", Value::Bool(true)),
            ("data", Value::Array(Array::new())),
        ]
        .into_iter()
        .collect::<Array>()
    };
    let mut response = typo3_frontend::Response::new(200);
    response.headers.set(
        "Content-Type",
        vec!["application/json; charset=utf-8".into()],
    );
    response.body = crate::shell::json(&Value::Array(data), 0);
    Ok(response)
}

/// `ContextMenuController::clipboardAction()`: selects or releases a record on the normal pad.
pub(crate) fn context_menu_clipboard_action(
    scope: &crate::application::Scope<'_>,
    request: &crate::application::BackendRequest,
) -> Result<typo3_frontend::Response, Error> {
    let shell = Shell::new(scope, request)?;
    let mut clipboard = Clipboard::initialize(&shell)?;
    clipboard.lock_to_normal();
    let query = match request.query.get(&Key::from("CB")) {
        Some(Value::Array(command)) => command.clone(),
        _ => Array::new(),
    };
    let body = match request
        .body
        .as_ref()
        .and_then(|body| body.get(&Key::from("CB")))
    {
        Some(Value::Array(command)) => command.clone(),
        _ => Array::new(),
    };
    let mut command = typo3_php::standard::array_replace_recursive(&query, &body);
    if let Some(Value::Array(elements)) = command.get(&Key::from("el")).cloned() {
        let decoded: Array = elements
            .iter()
            .map(|(key, value)| {
                let key = String::from_utf8_lossy(&typo3_routing::php::urldecode(
                    key_string(key).as_bytes(),
                ))
                .into_owned();
                (Key::from(key.as_str()), value.clone())
            })
            .collect();
        command.insert("el", Value::Array(decoded));
    }
    clipboard.set_cmd(&command)?;
    clipboard.clean_current(&shell)?;
    clipboard.end_clipboard(&shell)?;
    Ok(crate::tree::json_response(&Value::Array(Array::new())))
}
