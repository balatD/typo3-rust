//! `Utility\File\ExtendedFileUtility`: the file commands of `tce_file` (upload, new folder, new
//! file, rename, delete, copy, move, replace, edit) with their flash messages and `sys_log`
//! entries. The host writes the log entries (`BackendUserAuthentication::writelog()`); the flash
//! messages go to [`Fal::flash_messages`].

use std::rc::Rc;

use indexmap::IndexMap;
use typo3_database::Restriction;
use typo3_php::{Array, Key, Value};

use crate::events::FlashMessage;
use crate::factory::FileOrFolder;
use crate::file::{AnyFile, File};
use crate::folder::{FilterMode, Folder};
use crate::storage::{DuplicationBehavior, UploadedFile};
use crate::values::{int_at, string_at};
use crate::{Error, Fal, class};

/// `SysLog\Action\File`.
pub mod action {
    pub const UPLOAD: i64 = 1;
    pub const COPY: i64 = 2;
    pub const MOVE: i64 = 3;
    pub const DELETE: i64 = 4;
    pub const RENAME: i64 = 5;
    pub const NEW_FOLDER: i64 = 6;
    pub const NEW_FILE: i64 = 8;
    pub const EDIT: i64 = 9;
}

/// `SysLog\Error`.
pub mod log_error {
    pub const MESSAGE: i64 = 0;
    pub const USER_ERROR: i64 = 1;
    pub const SYSTEM_ERROR: i64 = 2;
}

/// `ContextualFeedbackSeverity`.
pub mod severity {
    pub const INFO: i64 = -1;
    pub const OK: i64 = 0;
    pub const WARNING: i64 = 1;
    pub const ERROR: i64 = 2;
}

/// The result of a file command: a resource, a list of uploaded files or a boolean (`null` for a
/// failed new file).
#[derive(Debug, Clone)]
pub enum CommandResult {
    Null,
    Bool(bool),
    File(AnyFile),
    Folder(Folder),
    Files(Vec<AnyFile>),
}

/// `BackendUserAuthentication::writelog(SystemLogType::FILE, $action, $error, null, $details,
/// $data)` of the host.
pub type WriteLog<'a> = Box<dyn Fn(i64, i64, &str, Array) -> Result<(), Error> + 'a>;

const FILE_MESSAGES: &str = "LLL:EXT:core/Resources/Private/Language/fileMessages.xlf:";
const CORE: &str = "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:";

pub struct ExtendedFileUtility<'u> {
    fal: &'u Fal<'u>,
    write_log: WriteLog<'u>,
    pub existing_files_conflict_mode: DuplicationBehavior,
    /// `$actionPerms`.
    pub action_perms: Vec<(String, bool)>,
    /// `$internalUploadMap`.
    pub internal_upload_map: IndexMap<String, String>,
    file_cmd_map: Array,
    uploaded_files: Vec<(String, UploadedFile)>,
}

fn context<const N: usize>(entries: [(&str, String); N]) -> Array {
    entries
        .into_iter()
        .map(|(key, value)| (key, Value::from(value)))
        .collect()
}

fn get(array: &Value, name: &str) -> Option<Value> {
    match array {
        Value::Array(array) => array.get(&Key::from(name)).cloned(),
        _ => None,
    }
}

fn string(value: Option<Value>) -> String {
    value
        .map(|value| crate::values::string(&value))
        .unwrap_or_default()
}

impl<'u> ExtendedFileUtility<'u> {
    pub fn new(fal: &'u Fal<'u>, write_log: WriteLog<'u>) -> Self {
        Self {
            fal,
            write_log,
            existing_files_conflict_mode: DuplicationBehavior::Cancel,
            action_perms: Vec::new(),
            internal_upload_map: IndexMap::new(),
            file_cmd_map: Array::new(),
            uploaded_files: Vec::new(),
        }
    }

    /// `start()`.
    pub fn start(&mut self, file_cmds: Array, uploaded_files: Vec<(String, UploadedFile)>) {
        self.file_cmd_map = file_cmds;
        self.uploaded_files = uploaded_files;
    }

    /// `setActionPermissions()` with the permissions of the user.
    pub fn set_action_permissions(&mut self) {
        self.action_perms = self
            .fal
            .user
            .as_ref()
            .map(|user| user.file_permissions.clone())
            .unwrap_or_default();
    }

    fn write_log(
        &self,
        action: i64,
        error: i64,
        message: &str,
        context: Array,
    ) -> Result<(), Error> {
        (self.write_log)(action, error, message, context)
    }

    fn sl(&self, label: &str) -> Result<String, Error> {
        let translate = self.fal.translate.as_ref().ok_or_else(|| {
            Error::unsupported("the messages of file commands without LanguageService")
        })?;
        Ok(translate(label))
    }

    fn add_flash_message(&self, message: String, title: String, severity: i64) {
        self.fal.flash_messages.borrow_mut().push(FlashMessage {
            message,
            title,
            severity,
            store_in_session: true,
        });
    }

    /// `addMessageToFlashMessageQueue()`: backend requests only.
    fn message(&self, key: &str, markers: &[String], severity: i64) -> Result<(), Error> {
        if !self.fal.is_backend_request() {
            return Ok(());
        }
        let label = self.sl(&format!("{FILE_MESSAGES}{key}"))?;
        let arguments: Vec<Value> = markers
            .iter()
            .map(|marker| Value::from(marker.as_str()))
            .collect();
        let message = typo3_php::format::sprintf(
            label.as_bytes(),
            &arguments,
            typo3_php::format::FormatArguments::Array,
            &mut typo3_php::Warnings(&mut Vec::new()),
        )
        .map_err(|error| Error::exception(&error.class, 0, error.message))?;
        self.add_flash_message(
            String::from_utf8_lossy(&message).into_owned(),
            String::new(),
            severity,
        );
        Ok(())
    }

    fn error(&self, key: &str, markers: &[String]) -> Result<(), Error> {
        self.message(key, markers, severity::ERROR)
    }

    /// `sprintf()` of a label of `locallang_core.xlf` with one string argument.
    fn core_message(&self, label: &str, argument: &str) -> Result<String, Error> {
        let format = self.sl(&format!("{CORE}{label}"))?;
        let message = typo3_php::format::sprintf(
            format.as_bytes(),
            &[Value::from(argument)],
            typo3_php::format::FormatArguments::Variadic,
            &mut typo3_php::Warnings(&mut Vec::new()),
        )
        .map_err(|error| Error::exception(&error.class, 0, error.message))?;
        Ok(String::from_utf8_lossy(&message).into_owned())
    }

    /// `addEvaluationResultHintsToFlashMessageQueue()`.
    fn result_hints(&self, error: &Error) -> Result<(), Error> {
        let (Error::Result { messages, .. }, true) = (error, self.fal.is_backend_request()) else {
            return Ok(());
        };
        let translate = self.fal.translate.as_ref().ok_or_else(|| {
            Error::unsupported("the messages of file commands without LanguageService")
        })?;
        for message in messages {
            let message = message.compile(&|label| translate(label));
            self.add_flash_message(message, String::new(), severity::ERROR);
        }
        Ok(())
    }

    /// `processData()`.
    pub fn process_data(&mut self) -> Result<IndexMap<String, Vec<CommandResult>>, Error> {
        let mut result = IndexMap::new();
        if self.file_cmd_map.is_empty() {
            return Ok(result);
        }
        if let Some(Value::Array(uploads)) = self.file_cmd_map.get(&Key::from("upload")).cloned()
            && !uploads.is_empty()
        {
            let mut remaining = uploads.clone();
            for upload in uploads.values() {
                let data = string(get(upload, "data"));
                if !self.uploaded_file_has_client_name(&format!("upload_{data}")) {
                    remaining.remove(&Key::from(data.as_str()));
                }
            }
            if remaining.is_empty() {
                self.write_log(
                    action::UPLOAD,
                    log_error::USER_ERROR,
                    "No file was uploaded",
                    Array::new(),
                )?;
                self.error("FileUtility.NoFileWasUploaded", &[])?;
            }
            self.file_cmd_map.insert("upload", Value::Array(remaining));
        }
        if let Some(Value::Array(folders)) = self.file_cmd_map.get(&Key::from("newfolder")).cloned()
            && !folders.is_empty()
        {
            let remaining: Array = folders
                .iter()
                .filter(|(_, command)| !string(get(command, "data")).is_empty())
                .map(|(key, command)| (key.clone(), command.clone()))
                .collect();
            if remaining.is_empty() {
                self.write_log(
                    action::NEW_FOLDER,
                    log_error::USER_ERROR,
                    "No name was provided for the new folder",
                    Array::new(),
                )?;
                self.error("FileUtility.NoNameForNewFolderGiven", &[])?;
            }
            self.file_cmd_map
                .insert("newfolder", Value::Array(remaining));
        }
        let commands = self.file_cmd_map.clone();
        for (action, data) in commands.iter() {
            let Value::Array(data) = data else {
                continue;
            };
            let action = crate::values::key_string(action);
            let mut results = Vec::new();
            for command in data.values() {
                if !matches!(command, Value::Array(_))
                    && [
                        "delete",
                        "copy",
                        "move",
                        "rename",
                        "newfolder",
                        "newfile",
                        "editfile",
                        "upload",
                        "replace",
                    ]
                    .contains(&action.as_str())
                {
                    return Err(Error::unsupported(format!(
                        "the file command {action} without arguments"
                    )));
                }
                let outcome = match action.as_str() {
                    "delete" => Some(self.func_delete(command)?),
                    "copy" => Some(self.func_copy(command)?),
                    "move" => Some(self.func_move(command)?),
                    "rename" => Some(self.func_rename(command)?),
                    "newfolder" => Some(self.func_newfolder(command)?),
                    "newfile" => Some(self.func_newfile(command)?),
                    "editfile" => Some(self.func_edit(command)?),
                    "upload" => Some(self.func_upload(command)?),
                    "replace" => Some(self.replace_file(command)?),
                    _ => None,
                };
                if let Some(outcome) = outcome {
                    results.push(outcome);
                }
            }
            result.insert(action, results);
        }
        Ok(result)
    }

    /// `getFileObject()`.
    fn file_object(&self, identifier: &str) -> Result<FileOrFolder, Error> {
        let object = crate::factory::retrieve_file_or_folder_object(self.fal, identifier)?
            .ok_or_else(|| {
                Error::exception(
                    class::INVALID_FILE,
                    1320122453,
                    format!("The item {identifier} was not a file or directory"),
                )
            })?;
        let storage = match &object {
            FileOrFolder::File(file) => file.storage(),
            FileOrFolder::Folder(folder) => folder.storage(),
        };
        if storage.is_fallback_storage() {
            return Err(Error::exception(
                class::INSUFFICIENT_FILE_ACCESS_PERMISSIONS,
                1375889830,
                "You are not allowed to access files outside your storages",
            ));
        }
        Ok(object)
    }

    /// `func_delete()`.
    fn func_delete(&self, command: &Value) -> Result<CommandResult, Error> {
        let data = string(get(command, "data"));
        let object = match self.file_object(&data) {
            Ok(object) => object,
            Err(error) if error.is(class::RESOURCE_DOES_NOT_EXIST) => {
                self.add_flash_message(
                    self.core_message("message.description.fileNotFound", &data)?,
                    self.sl(&format!("{CORE}message.header.fileNotFound"))?,
                    severity::ERROR,
                );
                return Ok(CommandResult::Bool(false));
            }
            Err(error) => return Err(error),
        };
        let mut result = CommandResult::Bool(false);
        match object {
            FileOrFolder::File(AnyFile::File(file)) => {
                let references = self.fal.connection.fetch_all(
                    "SELECT tablename, recuid, ref_uid FROM sys_refindex WHERE (ref_table = 'sys_file') AND (ref_uid = :uid) AND (tablename <> 'sys_file_metadata')",
                    &[(":uid".into(), typo3_database::Value::Int(file.uid()))],
                )?;
                let mut delete = true;
                if !references.is_empty() {
                    let mut shortcuts = Vec::new();
                    let mut broken = 0;
                    for reference in &references {
                        let reference = self.fal.row(reference);
                        if string_at(&reference, "tablename") == "sys_file_reference" {
                            match self
                                .file_reference_to_record_reference(int_at(&reference, "recuid"))?
                            {
                                None => broken += 1,
                                Some((table, uid)) => {
                                    if self.record_exists(&table, uid)? {
                                        shortcuts.push(format!("[record:{table}:{uid}]"));
                                    } else {
                                        broken += 1;
                                    }
                                }
                            }
                        } else {
                            shortcuts.push(format!(
                                "[record:{}:{}]",
                                string_at(&reference, "tablename"),
                                string_at(&reference, "recuid")
                            ));
                        }
                    }
                    if broken > 0 {
                        self.add_flash_message(
                            self.core_message(
                                "message.description.fileHasBrokenReferences",
                                &broken.to_string(),
                            )?,
                            self.sl(&format!("{CORE}message.header.fileHasBrokenReferences"))?,
                            severity::INFO,
                        );
                    }
                    if !shortcuts.is_empty() {
                        self.add_flash_message(
                            format!(
                                "{} {}",
                                self.core_message(
                                    "message.description.fileNotDeletedHasReferences",
                                    &file.name()
                                )?,
                                shortcuts.join(", ")
                            ),
                            self.sl(&format!("{CORE}message.header.fileNotDeletedHasReferences"))?,
                            severity::WARNING,
                        );
                        delete = false;
                    }
                }
                if delete {
                    let identifier = file.identifier();
                    match file.delete(self.fal) {
                        Ok(deleted) => {
                            result = CommandResult::Bool(deleted);
                            self.add_flash_message(
                                self.core_message("message.description.fileDeleted", &file.name())?,
                                self.sl(&format!("{CORE}message.header.fileDeleted"))?,
                                severity::OK,
                            );
                            // a file moved to a recycler folder has its new identifier
                            self.write_log(
                                action::DELETE,
                                log_error::MESSAGE,
                                "File \"{identifier}\" deleted",
                                context([("identifier", file.identifier())]),
                            )?;
                        }
                        Err(error) if error.is(class::INSUFFICIENT_FILE_ACCESS_PERMISSIONS) => {
                            self.write_log(
                                action::DELETE,
                                log_error::USER_ERROR,
                                "Access denied for file \"{identifier}\" due to insufficient permissions",
                                context([("identifier", identifier.clone())]),
                            )?;
                            self.error(
                                "FileUtility.YouAreNotAllowedToAccessTheFile",
                                &[identifier],
                            )?;
                        }
                        Err(error) if error.is(class::NOT_IN_MOUNT_POINT) => {
                            self.write_log(
                                action::DELETE,
                                log_error::USER_ERROR,
                                "The file or folder {destination} was not accessible within permitted mountpoints",
                                context([("identifier", identifier.clone())]),
                            )?;
                            self.error(
                                "FileUtility.TargetWasNotWithinYourMountpoints",
                                &[identifier],
                            )?;
                        }
                        Err(error) if error.is(class::RUNTIME) => {
                            self.write_log(
                                action::DELETE,
                                log_error::USER_ERROR,
                                "Delete failed for file \"{identifier}\": insufficient write permissions",
                                context([("identifier", identifier.clone())]),
                            )?;
                            self.error("FileUtility.CouldNotDeleteFile", &[identifier])?;
                        }
                        Err(error) => return Err(error),
                    }
                }
            }
            FileOrFolder::File(AnyFile::Processed(_)) => {
                return Err(Error::unsupported("deleting processed files with tce_file"));
            }
            FileOrFolder::Folder(folder) => {
                if !self.folder_has_files_in_use(&folder)? {
                    let identifier = folder.identifier().to_string();
                    match folder.delete(self.fal, true) {
                        Ok(deleted) => {
                            result = CommandResult::Bool(deleted);
                            if deleted {
                                self.add_flash_message(
                                    self.core_message(
                                        "message.description.folderDeleted",
                                        folder.name(),
                                    )?,
                                    self.sl(&format!("{CORE}message.header.folderDeleted"))?,
                                    severity::OK,
                                );
                                self.write_log(
                                    action::DELETE,
                                    log_error::MESSAGE,
                                    "Directory \"{identifier}\" deleted",
                                    context([("identifier", identifier)]),
                                )?;
                            }
                        }
                        Err(error) if error.is(class::INSUFFICIENT_USER_PERMISSIONS) => {
                            self.write_log(
                                action::DELETE,
                                log_error::USER_ERROR,
                                "Delete failed for directory \"{identifier}\": recursive deletion is not supported",
                                context([("identifier", identifier.clone())]),
                            )?;
                            self.error("FileUtility.CouldNotDeleteDirectory", &[identifier])?;
                        }
                        Err(error) if error.is(class::INSUFFICIENT_FOLDER_ACCESS_PERMISSIONS) => {
                            self.write_log(
                                action::DELETE,
                                log_error::USER_ERROR,
                                "Access denied for directory \"{identifier}\" due to insufficient permissions",
                                context([("identifier", identifier.clone())]),
                            )?;
                            self.error(
                                "FileUtility.YouAreNotAllowedToAccessTheDirectory",
                                &[identifier],
                            )?;
                        }
                        Err(error) if error.is(class::NOT_IN_MOUNT_POINT) => {
                            self.write_log(
                                action::DELETE,
                                log_error::USER_ERROR,
                                "The file or folder {destination} was not accessible within permitted mountpoints",
                                context([("identifier", identifier.clone())]),
                            )?;
                            self.error(
                                "FileUtility.TargetWasNotWithinYourMountpoints",
                                &[identifier],
                            )?;
                        }
                        Err(error) if error.is(class::FILE_OPERATION_ERROR) => {
                            self.write_log(
                                action::DELETE,
                                log_error::USER_ERROR,
                                "Delete failed for directory \"{identifier}\": insufficient write permissions",
                                context([("identifier", identifier.clone())]),
                            )?;
                            self.error("FileUtility.CouldNotDeleteDirectory", &[identifier])?;
                        }
                        Err(error) => return Err(error),
                    }
                }
            }
        }
        Ok(result)
    }

    /// `folderHasFilesInUse()`.
    fn folder_has_files_in_use(&self, folder: &Folder) -> Result<bool, Error> {
        let files = folder.files(
            self.fal,
            0,
            0,
            FilterMode::UseOwnAndStorageFilters,
            true,
            "",
            false,
        )?;
        if files.is_empty() {
            return Ok(false);
        }
        let uids: Vec<String> = files.values().map(|file| file.uid().to_string()).collect();
        let rows = self.fal.connection.fetch_all(
            &format!(
                "SELECT COUNT(hash) AS count FROM sys_refindex WHERE (ref_table = 'sys_file') AND (ref_uid IN ({})) AND (tablename <> 'sys_file_metadata')",
                uids.join(", ")
            ),
            &[],
        )?;
        let count = rows
            .first()
            .and_then(|row| row.get("count"))
            .map(typo3_database::Value::as_int)
            .unwrap_or(0);
        if count > 0 {
            self.add_flash_message(
                self.sl(&format!(
                    "{CORE}message.description.folderNotDeletedHasFilesWithReferences"
                ))?,
                self.sl(&format!(
                    "{CORE}message.header.folderNotDeletedHasFilesWithReferences"
                ))?,
                severity::WARNING,
            );
        }
        Ok(count > 0)
    }

    /// `transformFileReferenceToRecordReference()`: table and uid of the record of a reference.
    fn file_reference_to_record_reference(&self, uid: i64) -> Result<Option<(String, i64)>, Error> {
        let rows = self.fal.connection.fetch_all(
            "SELECT uid_foreign, tablenames FROM sys_file_reference WHERE uid = :uid",
            &[(":uid".into(), typo3_database::Value::Int(uid))],
        )?;
        Ok(rows.first().map(|row| {
            let row = self.fal.row(row);
            (string_at(&row, "tablenames"), int_at(&row, "uid_foreign"))
        }))
    }

    /// `BackendUtility::getRecord($table, $uid)` exists.
    fn record_exists(&self, table: &str, uid: i64) -> Result<bool, Error> {
        if self.fal.tca.ctrl(table).is_none() {
            return Ok(false);
        }
        let mut query = self.fal.query_with(&[Restriction::Deleted]);
        let parameter = query.create_named_parameter(uid);
        let condition = query.expr().eq("uid", &parameter);
        query
            .select(&["uid"])
            .from(table, None)
            .and_where(condition);
        Ok(query.fetch_one()?.is_some())
    }

    fn target_folder(
        &self,
        command: &Value,
    ) -> Result<(FileOrFolder, FileOrFolder, String), Error> {
        let source = self.file_object(&string(get(command, "data")))?;
        let target_identifier = string(get(command, "target"));
        let target = self.file_object(&target_identifier)?;
        Ok((source, target, target_identifier))
    }

    /// `func_copy()`.
    fn func_copy(&self, command: &Value) -> Result<CommandResult, Error> {
        let (source, target, target_identifier) = self.target_folder(command)?;
        let FileOrFolder::Folder(target) = target else {
            self.write_log(
                action::COPY,
                log_error::SYSTEM_ERROR,
                "Destination \"{identifier}\" was not a directory",
                context([("identifier", target_identifier.clone())]),
            )?;
            self.error(
                "FileUtility.DestinationWasNotADirectory",
                &[target_identifier],
            )?;
            return Ok(CommandResult::Bool(false));
        };
        let conflict = if string(get(command, "altName")).is_empty() {
            DuplicationBehavior::Cancel
        } else {
            DuplicationBehavior::Rename
        };
        let target_name = target.identifier().to_string();
        match source {
            FileOrFolder::File(AnyFile::File(file)) => {
                let identifier = file.identifier();
                let both = || [identifier.clone(), target_name.clone()];
                let both_context = || {
                    context([
                        ("identifier", identifier.clone()),
                        ("destination", target_name.clone()),
                    ])
                };
                match file.copy_to(self.fal, &target, None, conflict) {
                    Ok(copy) => {
                        self.write_log(
                            action::COPY,
                            log_error::MESSAGE,
                            "File \"{identifier}\" copied to \"{destination}\"",
                            context([
                                ("identifier", identifier.clone()),
                                ("destination", copy.identifier()),
                            ]),
                        )?;
                        self.message(
                            "FileUtility.FileCopiedTo",
                            &[identifier, copy.identifier()],
                            severity::OK,
                        )?;
                        Ok(CommandResult::File(AnyFile::File(copy)))
                    }
                    Err(error) if error.is(class::INSUFFICIENT_USER_PERMISSIONS) => {
                        self.write_log(
                            action::COPY,
                            log_error::USER_ERROR,
                            "File copy denied due to insufficient permissions",
                            Array::new(),
                        )?;
                        self.error("FileUtility.YouAreNotAllowedToCopyFiles", &[])?;
                        Ok(CommandResult::Null)
                    }
                    Err(error) if error.is(class::INSUFFICIENT_FILE_ACCESS_PERMISSIONS) => {
                        self.write_log(
                            action::COPY,
                            log_error::USER_ERROR,
                            "Resource access failed: source \"{identifier}\" or destination {\"destination}\" file is outside the configured mountpoints",
                            both_context(),
                        )?;
                        self.error("FileUtility.CouldNotAccessAllNecessaryResources", &both())?;
                        Ok(CommandResult::Null)
                    }
                    Err(error) if error.is(class::ILLEGAL_FILE_EXTENSION) => {
                        self.write_log(
                            action::COPY,
                            log_error::USER_ERROR,
                            "Extension of file name \"{identifier}\" is not allowed in \"{destination}\"",
                            both_context(),
                        )?;
                        self.error("FileUtility.ExtensionOfFileNameIsNotAllowedIn", &both())?;
                        Ok(CommandResult::Null)
                    }
                    Err(error) if error.is(class::EXISTING_TARGET_FILE_NAME) => {
                        self.write_log(
                            action::COPY,
                            log_error::USER_ERROR,
                            "File \"{identifier}\" already exists in directory \"{destination}\"",
                            both_context(),
                        )?;
                        self.error("FileUtility.FileAlreadyExistsInFolder", &both())?;
                        Ok(CommandResult::Null)
                    }
                    Err(error) if error.is(class::NOT_IMPLEMENTED_METHOD) => {
                        self.write_log(
                            action::MOVE,
                            log_error::USER_ERROR,
                            "The function to copy a file between storages is not yet implemented",
                            Array::new(),
                        )?;
                        self.error(
                            "FileUtility.TheFunctionToCopyAFileBetweenStoragesIsNotYetImplemented",
                            &[],
                        )?;
                        Ok(CommandResult::Null)
                    }
                    Err(error) if error.is(class::RUNTIME) => {
                        self.write_log(
                            action::COPY,
                            log_error::SYSTEM_ERROR,
                            "Copy failed for file \"{identifier}\" in \"{destination}\": insufficient write permissions",
                            both_context(),
                        )?;
                        self.error("FileUtility.FileWasNotCopiedTo", &both())?;
                        Ok(CommandResult::Null)
                    }
                    Err(error) => Err(error),
                }
            }
            FileOrFolder::File(AnyFile::Processed(_)) => {
                Err(Error::unsupported("copying processed files"))
            }
            FileOrFolder::Folder(folder) => {
                let identifier = folder.identifier().to_string();
                let both = || [identifier.clone(), target_name.clone()];
                let both_context = || {
                    context([
                        ("identifier", identifier.clone()),
                        ("destination", target_name.clone()),
                    ])
                };
                if folder.storage().is_within_folder(
                    self.fal,
                    &folder,
                    target.identifier(),
                    &target.storage(),
                )? {
                    self.write_log(
                        action::COPY,
                        log_error::USER_ERROR,
                        "Copy failed: destination \"{destination}\" is the directory \"{identifier}\" to be copied or within it",
                        both_context(),
                    )?;
                    self.error("FileUtility.CannotCopyFolderIntoItsOwnSubfolder", &both())?;
                    return Ok(CommandResult::Bool(false));
                }
                match folder.copy_to(self.fal, &target, None, conflict) {
                    Ok(copy) => {
                        self.write_log(
                            action::COPY,
                            log_error::MESSAGE,
                            "Directory \"{identifier}\" copied to \"{destination}\"",
                            both_context(),
                        )?;
                        self.message("FileUtility.DirectoryCopiedTo", &both(), severity::OK)?;
                        Ok(CommandResult::Folder(copy))
                    }
                    Err(error) => {
                        self.folder_transfer_error(&error, action::COPY, &folder, &target)?;
                        Ok(CommandResult::Null)
                    }
                }
            }
        }
    }

    /// The `catch` blocks of copying and moving folders.
    fn folder_transfer_error(
        &self,
        error: &Error,
        kind: i64,
        folder: &Folder,
        target: &Folder,
    ) -> Result<(), Error> {
        let copy = kind == action::COPY;
        let identifier = folder.identifier().to_string();
        let destination = target.identifier().to_string();
        let both = [identifier.clone(), destination.clone()];
        let both_context = || {
            context([
                ("identifier", identifier.clone()),
                ("destination", destination.clone()),
            ])
        };
        if error.is(class::INSUFFICIENT_USER_PERMISSIONS) {
            self.write_log(
                kind,
                log_error::USER_ERROR,
                if copy {
                    "Directory copy denied due to insufficient permissions"
                } else {
                    "Directory moving denied due to insufficient permissions"
                },
                Array::new(),
            )?;
            self.error(
                if copy {
                    "FileUtility.YouAreNotAllowedToCopyDirectories"
                } else {
                    "FileUtility.YouAreNotAllowedToMoveDirectories"
                },
                &[],
            )
        } else if error.is(class::INSUFFICIENT_FILE_ACCESS_PERMISSIONS) {
            self.write_log(
                kind,
                log_error::USER_ERROR,
                if copy {
                    "Resource access failed: source \"{identifier}\" or destination {\"destination}\" file is outside the configured mountpoints"
                } else {
                    "Resource access failed: source folder \"{identifier}\" or destination {\"destination}\" directory is outside the configured mountpoints"
                },
                both_context(),
            )?;
            self.error("FileUtility.CouldNotAccessAllNecessaryResources", &both)
        } else if error.is(class::INSUFFICIENT_FOLDER_ACCESS_PERMISSIONS) {
            self.write_log(
                kind,
                log_error::USER_ERROR,
                if copy {
                    "Access denied: insufficient permissions for destination directory \"{destination}\""
                } else {
                    "You don't have full access to the destination directory \"{destination}\""
                },
                context([("destination", destination.clone())]),
            )?;
            self.error(
                "FileUtility.YouDontHaveFullAccessToTheDestinationDirectory",
                &[destination],
            )
        } else if error.is(class::INVALID_TARGET_FOLDER) {
            if copy {
                self.write_log(
                    kind,
                    log_error::USER_ERROR,
                    "Copy failed: destination \"{destination}\" already contains a file or directory with the same name \"{name}\"",
                    context([("name", folder.name().to_string()), ("destination", destination.clone())]),
                )?;
                self.error(
                    "FileUtility.CannotCopyFolderIntoTargetFolderBecauseTheTargetFolderIsAlreadyWithinTheFolderToBeCopied",
                    &[folder.name().to_string(), destination],
                )
            } else {
                self.write_log(
                    kind,
                    log_error::USER_ERROR,
                    "Move failed: destination \"{destination}\" is located within the source directory \"{identifier}\"",
                    context([("identifier", folder.name().to_string()), ("destination", target.name().to_string())]),
                )?;
                self.error(
                    "FileUtility.CannotMoveFolderIntoTargetFolderBecauseTheTargetFolderIsAlreadyWithinTheFolderToBeMoved",
                    &[folder.name().to_string(), target.name().to_string()],
                )
            }
        } else if error.is(class::EXISTING_TARGET_FOLDER) {
            self.write_log(
                kind,
                log_error::USER_ERROR,
                "Target \"{destination}\" already exists",
                context([("destination", destination.clone())]),
            )?;
            self.error("FileUtility.TargetAlreadyExists", &[destination])
        } else if error.is(class::NOT_IMPLEMENTED_METHOD) {
            self.write_log(
                action::MOVE,
                log_error::USER_ERROR,
                if copy {
                    "The function to copy a folder between storages is not yet implemented"
                } else {
                    "The function to move a folder between storages is not yet implemented"
                },
                Array::new(),
            )?;
            self.error(
                if copy {
                    "FileUtility.TheFunctionToCopyAFolderBetweenStoragesIsNotYetImplemented"
                } else {
                    "FileUtility.TheFunctionToMoveAFolderBetweenStoragesIsNotYetImplemented"
                },
                &[],
            )
        } else if error.is(class::RUNTIME) {
            self.write_log(
                kind,
                log_error::SYSTEM_ERROR,
                if copy {
                    "Copy failed for directory \"{identifier}\" in \"{destination}\": insufficient write permissions"
                } else {
                    "Move failed for directory \"{identifier}\" in \"{destination}\": insufficient write permissions"
                },
                both_context(),
            )?;
            self.error(
                if copy {
                    "FileUtility.DirectoryWasNotCopiedTo"
                } else {
                    "FileUtility.DirectoryWasNotMovedTo"
                },
                &both,
            )
        } else {
            Err(error.clone())
        }
    }

    /// `func_move()`.
    fn func_move(&self, command: &Value) -> Result<CommandResult, Error> {
        let (source, target, target_identifier) = self.target_folder(command)?;
        let FileOrFolder::Folder(target) = target else {
            self.write_log(
                action::MOVE,
                log_error::SYSTEM_ERROR,
                "Destination \"{destination}\" was not a directory",
                context([("destination", target_identifier.clone())]),
            )?;
            self.error(
                "FileUtility.DestinationWasNotADirectory",
                &[target_identifier],
            )?;
            return Ok(CommandResult::Bool(false));
        };
        let alternative = string(get(command, "altName"));
        let target_name = target.identifier().to_string();
        match source {
            FileOrFolder::File(AnyFile::File(file)) => {
                let identifier = file.identifier();
                let both = || [identifier.clone(), target_name.clone()];
                let both_context = || {
                    context([
                        ("identifier", identifier.clone()),
                        ("destination", target_name.clone()),
                    ])
                };
                let moved = if alternative.is_empty() {
                    file.move_to(self.fal, &target, None, DuplicationBehavior::Cancel)
                } else {
                    file.move_to(
                        self.fal,
                        &target,
                        Some(&alternative),
                        DuplicationBehavior::Rename,
                    )
                };
                match moved {
                    Ok(moved) => {
                        self.write_log(
                            action::MOVE,
                            log_error::MESSAGE,
                            "File \"{identifier}\" moved to \"{destination}\"",
                            context([
                                ("identifier", identifier.clone()),
                                ("destination", moved.identifier()),
                            ]),
                        )?;
                        self.message(
                            "FileUtility.FileMovedTo",
                            &[identifier, moved.identifier()],
                            severity::OK,
                        )?;
                        Ok(CommandResult::File(moved))
                    }
                    Err(error) if error.is(class::INSUFFICIENT_USER_PERMISSIONS) => {
                        self.write_log(
                            action::MOVE,
                            log_error::USER_ERROR,
                            "File moving denied due to insufficient permissions",
                            Array::new(),
                        )?;
                        self.error("FileUtility.YouAreNotAllowedToMoveFiles", &[])?;
                        Ok(CommandResult::Null)
                    }
                    Err(error) if error.is(class::INSUFFICIENT_FILE_ACCESS_PERMISSIONS) => {
                        self.write_log(
                            action::MOVE,
                            log_error::USER_ERROR,
                            "Resource access failed: source \"{identifier}\" or destination {\"destination}\" file is outside the configured mountpoints",
                            both_context(),
                        )?;
                        self.error("FileUtility.CouldNotAccessAllNecessaryResources", &both())?;
                        Ok(CommandResult::Null)
                    }
                    Err(error) if error.is(class::ILLEGAL_FILE_EXTENSION) => {
                        self.write_log(
                            action::MOVE,
                            log_error::USER_ERROR,
                            "Extension of file name \"{identifier}\" is not allowed in \"{destination}\"",
                            both_context(),
                        )?;
                        self.error("FileUtility.ExtensionOfFileNameIsNotAllowedIn", &both())?;
                        Ok(CommandResult::Null)
                    }
                    Err(error) if error.is(class::EXISTING_TARGET_FILE_NAME) => {
                        self.write_log(
                            action::MOVE,
                            log_error::USER_ERROR,
                            "File \"{identifier}\" already exists in directory \"{destination}\"",
                            both_context(),
                        )?;
                        self.error("FileUtility.FileAlreadyExistsInFolder", &both())?;
                        Ok(CommandResult::Null)
                    }
                    Err(error) if error.is(class::NOT_IMPLEMENTED_METHOD) => {
                        self.write_log(
                            action::MOVE,
                            log_error::USER_ERROR,
                            "The function to move a file between storages is not yet implemented",
                            Array::new(),
                        )?;
                        self.error(
                            "FileUtility.TheFunctionToMoveAFileBetweenStoragesIsNotYetImplemented",
                            &[],
                        )?;
                        Ok(CommandResult::Null)
                    }
                    Err(error) if error.is(class::RUNTIME) => {
                        self.write_log(
                            action::MOVE,
                            log_error::SYSTEM_ERROR,
                            "Copy failed for file \"{identifier}\" in \"{destination}\": insufficient write permissions",
                            both_context(),
                        )?;
                        self.error("FileUtility.FileWasNotCopiedTo", &both())?;
                        Ok(CommandResult::Null)
                    }
                    Err(error) => Err(error),
                }
            }
            FileOrFolder::File(AnyFile::Processed(_)) => {
                Err(Error::unsupported("moving processed files"))
            }
            FileOrFolder::Folder(folder) => {
                let identifier = folder.identifier().to_string();
                let moved = if alternative.is_empty() {
                    folder.move_to(self.fal, &target, None, DuplicationBehavior::Rename)
                } else {
                    folder.move_to(
                        self.fal,
                        &target,
                        Some(&alternative),
                        DuplicationBehavior::Rename,
                    )
                };
                match moved {
                    Ok(moved) => {
                        self.write_log(
                            action::MOVE,
                            log_error::MESSAGE,
                            "Directory \"{identifier}\" moved to \"{destination}\"",
                            context([
                                ("identifier", identifier.clone()),
                                ("destination", target_name.clone()),
                            ]),
                        )?;
                        self.message(
                            "FileUtility.DirectoryMovedTo",
                            &[identifier, target_name],
                            severity::OK,
                        )?;
                        Ok(CommandResult::Folder(moved))
                    }
                    Err(error) => {
                        self.folder_transfer_error(&error, action::MOVE, &folder, &target)?;
                        Ok(CommandResult::Null)
                    }
                }
            }
        }
    }

    /// `func_rename()`.
    fn func_rename(&self, command: &Value) -> Result<CommandResult, Error> {
        let source = self.file_object(&string(get(command, "data")))?;
        let target = string(get(command, "target"));
        match source {
            FileOrFolder::File(AnyFile::File(file)) => {
                let source_name = file.name();
                let names = || {
                    context([
                        ("identifier", source_name.clone()),
                        ("destination", target.clone()),
                    ])
                };
                match file.rename(self.fal, &target, self.existing_files_conflict_mode) {
                    Ok(renamed) => {
                        if renamed.name() != target {
                            self.write_log(
                                action::RENAME,
                                log_error::USER_ERROR,
                                "File renamed from \"{identifier}\" to \"{destination}\": unsupported characters were replaced",
                                names(),
                            )?;
                            self.message(
                                "FileUtility.FileNameSanitized",
                                &[target.clone(), renamed.name()],
                                severity::WARNING,
                            )?;
                        } else {
                            self.write_log(
                                action::RENAME,
                                log_error::MESSAGE,
                                "File renamed from \"{identifier}\" to \"{destination}\"",
                                names(),
                            )?;
                        }
                        if source_name == renamed.name() {
                            self.message(
                                "FileUtility.FileRenamedSameName",
                                std::slice::from_ref(&source_name),
                                severity::INFO,
                            )?;
                        } else {
                            self.message(
                                "FileUtility.FileRenamedFromTo",
                                &[source_name.clone(), renamed.name()],
                                severity::OK,
                            )?;
                        }
                        Ok(CommandResult::File(renamed))
                    }
                    Err(error) => {
                        if error.is(class::INSUFFICIENT_USER_PERMISSIONS) {
                            self.write_log(
                                action::RENAME,
                                log_error::USER_ERROR,
                                "File renaming denied due to insufficient permissions",
                                Array::new(),
                            )?;
                            self.error("FileUtility.YouAreNotAllowedToRenameFiles", &[])?;
                        } else if error.is(class::ILLEGAL_FILE_EXTENSION) {
                            self.write_log(
                                action::RENAME,
                                log_error::USER_ERROR,
                                "Operation failed due to illegal file extension on \"{identifier}\" or \"{destination}\"",
                                names(),
                            )?;
                            self.error(
                                "FileUtility.ExtensionOfFileNameOrWasNotAllowed",
                                &[source_name.clone(), target.clone()],
                            )?;
                        } else if error.is(class::EXISTING_TARGET_FILE_NAME) {
                            self.write_log(
                                action::RENAME,
                                log_error::USER_ERROR,
                                "Rename failed because the destination file \"{destination}\" already exists",
                                context([("destination", target.clone())]),
                            )?;
                            self.error(
                                "FileUtility.DestinationExistedAlready",
                                std::slice::from_ref(&target),
                            )?;
                        } else if error.is(class::NOT_IN_MOUNT_POINT) {
                            self.write_log(
                                action::RENAME,
                                log_error::USER_ERROR,
                                "Destination path \"{destination}\" is outside the configured mountpoints",
                                context([("destination", target.clone())]),
                            )?;
                            self.error(
                                "FileUtility.DestinationPathWasNotWithinYourMountpoints",
                                std::slice::from_ref(&target),
                            )?;
                        } else if error.is(class::RESULT) {
                            self.write_log(
                                action::RENAME,
                                log_error::USER_ERROR,
                                "File {identifier} was not renamed to {destination}",
                                names(),
                            )?;
                            self.result_hints(&error)?;
                        } else if error.is(class::RUNTIME) {
                            self.write_log(
                                action::RENAME,
                                log_error::USER_ERROR,
                                "Rename failed for file \"{identifier}\" in \"{destination}\": insufficient write permissions",
                                names(),
                            )?;
                            self.error(
                                "FileUtility.FileWasNotRenamed",
                                &[source_name.clone(), target.clone()],
                            )?;
                        } else {
                            return Err(error);
                        }
                        Ok(CommandResult::Null)
                    }
                }
            }
            FileOrFolder::File(AnyFile::Processed(_)) => {
                Err(Error::unsupported("renaming processed files"))
            }
            FileOrFolder::Folder(folder) => {
                let source_name = folder.name().to_string();
                let names = || {
                    context([
                        ("identifier", source_name.clone()),
                        ("destination", target.clone()),
                    ])
                };
                match folder.rename(self.fal, &target) {
                    Ok(renamed) => {
                        let new_name = renamed.name().to_string();
                        self.write_log(
                            action::RENAME,
                            log_error::MESSAGE,
                            "Directory renamed from \"{identifier}\" to \"{destination}\"",
                            names(),
                        )?;
                        if source_name == new_name {
                            self.message(
                                "FileUtility.DirectoryRenamedSameName",
                                std::slice::from_ref(&source_name),
                                severity::INFO,
                            )?;
                        } else if new_name == target {
                            self.message(
                                "FileUtility.DirectoryRenamedFromTo",
                                &[source_name.clone(), new_name],
                                severity::OK,
                            )?;
                        } else {
                            self.message(
                                "FileUtility.DirectoryRenamedFromToCharReplaced",
                                &[source_name.clone(), new_name],
                                severity::WARNING,
                            )?;
                        }
                        Ok(CommandResult::Folder(renamed))
                    }
                    Err(error) => {
                        if error.is(class::INSUFFICIENT_USER_PERMISSIONS) {
                            self.write_log(
                                action::RENAME,
                                log_error::USER_ERROR,
                                "Directory renaming denied due to insufficient permissions",
                                Array::new(),
                            )?;
                            self.error("FileUtility.YouAreNotAllowedToRenameDirectories", &[])?;
                        } else if error.is(class::EXISTING_TARGET_FILE_NAME) {
                            self.write_log(
                                action::RENAME,
                                log_error::USER_ERROR,
                                "Rename failed because the destination folder \"{destination}\" already exists",
                                context([("destination", target.clone())]),
                            )?;
                            self.error(
                                "FileUtility.DestinationExistedAlready",
                                std::slice::from_ref(&target),
                            )?;
                        } else if error.is(class::NOT_IN_MOUNT_POINT) {
                            self.write_log(
                                action::RENAME,
                                log_error::USER_ERROR,
                                "Destination path \"{destination}\" is outside the configured mountpoints",
                                context([("destination", target.clone())]),
                            )?;
                            self.error(
                                "FileUtility.DestinationPathWasNotWithinYourMountpoints",
                                std::slice::from_ref(&target),
                            )?;
                        } else if error.is(class::RESULT) {
                            self.write_log(
                                action::RENAME,
                                log_error::USER_ERROR,
                                "File {identifier} was not renamed to {destination}",
                                names(),
                            )?;
                            self.result_hints(&error)?;
                        } else if error.is(class::RUNTIME) {
                            self.write_log(
                                action::RENAME,
                                log_error::USER_ERROR,
                                "Rename failed for directory \"{identifier}\" in \"{destination}\": insufficient write permissions",
                                names(),
                            )?;
                            self.error(
                                "FileUtility.DirectoryWasNotRenamed",
                                &[source_name.clone(), target.clone()],
                            )?;
                        } else {
                            return Err(error);
                        }
                        Ok(CommandResult::Null)
                    }
                }
            }
        }
    }

    /// `func_newfolder()`.
    fn func_newfolder(&self, command: &Value) -> Result<CommandResult, Error> {
        let target_identifier = string(get(command, "target"));
        let FileOrFolder::Folder(target) = self.file_object(&target_identifier)? else {
            self.write_log(
                action::NEW_FOLDER,
                log_error::SYSTEM_ERROR,
                "Destination \"{destination}\" was not a directory",
                context([("destination", target_identifier.clone())]),
            )?;
            self.error(
                "FileUtility.DestinationWasNotADirectory",
                &[target_identifier],
            )?;
            return Ok(CommandResult::Bool(false));
        };
        let name = string(get(command, "data"));
        let destination = target.identifier().to_string();
        match target.create_folder(self.fal, &name) {
            Ok(folder) => {
                self.write_log(
                    action::NEW_FOLDER,
                    log_error::MESSAGE,
                    "Directory \"{identifier}\" created in \"{destination}\"",
                    context([
                        ("identifier", name.clone()),
                        ("destination", destination.clone()),
                    ]),
                )?;
                self.message(
                    "FileUtility.DirectoryCreatedIn",
                    &[name, destination],
                    severity::OK,
                )?;
                Ok(CommandResult::Folder(folder))
            }
            Err(error) => {
                if error.is(class::INVALID_FILE_NAME) {
                    self.write_log(
                        action::NEW_FOLDER,
                        log_error::USER_ERROR,
                        "Invalid folder name \"{identifier}\"",
                        context([("identifier", name.clone())]),
                    )?;
                    self.error("FileUtility.InvalidFolderName", &[name])?;
                } else if error.is(class::INSUFFICIENT_FOLDER_WRITE_PERMISSIONS) {
                    self.write_log(
                        action::NEW_FOLDER,
                        log_error::USER_ERROR,
                        "Directory creation denied due to insufficient permissions",
                        Array::new(),
                    )?;
                    self.error("FileUtility.YouAreNotAllowedToCreateDirectories", &[])?;
                } else if error.is(class::NOT_IN_MOUNT_POINT) {
                    self.write_log(
                        action::NEW_FOLDER,
                        log_error::USER_ERROR,
                        "Destination path \"{destination}\" is outside the configured mountpoints",
                        context([("destination", destination.clone())]),
                    )?;
                    self.error(
                        "FileUtility.DestinationPathWasNotWithinYourMountpoints",
                        &[destination],
                    )?;
                } else if error.is(class::EXISTING_TARGET_FOLDER) {
                    self.write_log(
                        action::NEW_FOLDER,
                        log_error::USER_ERROR,
                        "File or directory \"{identifier}\" already exists",
                        context([("identifier", name.clone())]),
                    )?;
                    self.error("FileUtility.FileOrDirectoryExistedAlready", &[name])?;
                } else if error.is(class::RUNTIME) {
                    self.write_log(
                        action::NEW_FOLDER,
                        log_error::USER_ERROR,
                        "Creation failed for directory \"{identifier}\" in \"{destination}\": insufficient write permissions",
                        context([("identifier", name.clone()), ("destination", destination.clone())]),
                    )?;
                    self.error("FileUtility.DirectoryNotCreated", &[name, destination])?;
                } else {
                    return Err(error);
                }
                Ok(CommandResult::Bool(false))
            }
        }
    }

    /// `func_newfile()`.
    fn func_newfile(&self, command: &Value) -> Result<CommandResult, Error> {
        let target_identifier = string(get(command, "target"));
        let FileOrFolder::Folder(target) = self.file_object(&target_identifier)? else {
            self.write_log(
                action::NEW_FILE,
                log_error::SYSTEM_ERROR,
                "Destination \"{destination}\" was not a directory",
                context([("destination", target_identifier.clone())]),
            )?;
            self.error(
                "FileUtility.DestinationWasNotADirectory",
                &[target_identifier],
            )?;
            return Ok(CommandResult::Bool(false));
        };
        let name = string(get(command, "data"));
        let destination = target.identifier().to_string();
        match target.create_file(self.fal, &name) {
            Ok(Some(file)) => {
                self.write_log(
                    action::NEW_FILE,
                    log_error::MESSAGE,
                    "File \"{identifier}\" created",
                    context([("identifier", name.clone())]),
                )?;
                if file.name() != name {
                    self.message(
                        "FileUtility.FileNameSanitized",
                        &[name, file.name()],
                        severity::WARNING,
                    )?;
                }
                self.message("FileUtility.FileCreated", &[file.name()], severity::OK)?;
                Ok(CommandResult::File(file))
            }
            Ok(None) => Err(Error::unsupported("a new file without file object")),
            Err(error) => {
                if error.is(class::ILLEGAL_FILE_EXTENSION) {
                    self.write_log(
                        action::NEW_FILE,
                        log_error::USER_ERROR,
                        "Extension of file \"{identifier}\" was not allowed",
                        context([("identifier", name.clone())]),
                    )?;
                    self.error("FileUtility.ExtensionOfFileWasNotAllowed", &[name])?;
                } else if error.is(class::INSUFFICIENT_FOLDER_WRITE_PERMISSIONS) {
                    self.write_log(
                        action::NEW_FILE,
                        log_error::USER_ERROR,
                        "File creation denied due to insufficient permissions",
                        Array::new(),
                    )?;
                    self.error("FileUtility.YouAreNotAllowedToCreateFiles", &[])?;
                } else if error.is(class::NOT_IN_MOUNT_POINT) {
                    self.write_log(
                        action::NEW_FILE,
                        log_error::USER_ERROR,
                        "Destination path \"{destination}\" is outside the configured mountpoints",
                        context([("destination", destination.clone())]),
                    )?;
                    self.error(
                        "FileUtility.DestinationPathWasNotWithinYourMountpoints",
                        &[destination],
                    )?;
                } else if error.is(class::EXISTING_TARGET_FILE_NAME) {
                    self.write_log(
                        action::NEW_FILE,
                        log_error::USER_ERROR,
                        "File existed already in \"{destination}\"",
                        context([("destination", destination.clone())]),
                    )?;
                    self.error("FileUtility.FileExistedAlreadyIn", &[destination])?;
                } else if error.is(class::INVALID_FILE_NAME) {
                    self.write_log(
                        action::NEW_FILE,
                        log_error::USER_ERROR,
                        "File name \"{identifier}\" was not allowed",
                        context([("identifier", name.clone())]),
                    )?;
                    self.error("FileUtility.FileNameWasNotAllowed", &[name])?;
                } else if error.is(class::RUNTIME) {
                    self.write_log(
                        action::NEW_FILE,
                        log_error::USER_ERROR,
                        "Creation failed for file \"{identifier}\" in \"{destination}\": insufficient write permissions",
                        context([("identifier", name.clone()), ("destination", destination.clone())]),
                    )?;
                    self.error("FileUtility.FileWasNotCreated", &[name, destination])?;
                } else {
                    return Err(error);
                }
                Ok(CommandResult::Null)
            }
        }
    }

    /// `func_edit()`.
    fn func_edit(&self, command: &Value) -> Result<CommandResult, Error> {
        let identifier = string(get(command, "target"));
        let FileOrFolder::File(AnyFile::File(file)) = self.file_object(&identifier)? else {
            self.write_log(
                action::EDIT,
                log_error::SYSTEM_ERROR,
                "Target \"{destination}\" was not a file",
                context([("destination", identifier.clone())]),
            )?;
            self.error("FileUtility.TargetWasNotAFile", &[identifier])?;
            return Ok(CommandResult::Bool(false));
        };
        if !file.is_text_file(self.fal) {
            let extensions = self.fal.configuration.textfile_ext.clone();
            self.write_log(
                action::EDIT,
                log_error::USER_ERROR,
                "Unsupported text file extension \"{extension}\" (allowed: {allowedExtensions})",
                context([
                    ("extension", file.extension()),
                    ("allowedExtensions", extensions.clone()),
                ]),
            )?;
            self.error(
                "FileUtility.FileExtensionIsNotATextfileFormat",
                &[file.extension(), extensions],
            )?;
            return Ok(CommandResult::Bool(false));
        }
        let content = string(get(command, "data"));
        let identifier = file.identifier();
        match file.set_contents(self.fal, content.as_bytes()) {
            Ok(()) => {
                let size = file.size(self.fal)?;
                self.write_log(
                    action::EDIT,
                    log_error::MESSAGE,
                    "File saved to \"{identifier}\", bytes: {size}",
                    [
                        ("identifier", Value::from(identifier.as_str())),
                        ("size", Value::Int(size)),
                    ]
                    .into_iter()
                    .collect(),
                )?;
                self.message("FileUtility.FileSavedTo", &[identifier], severity::OK)?;
                Ok(CommandResult::Bool(true))
            }
            Err(error) => {
                if error.is(class::INSUFFICIENT_USER_PERMISSIONS) {
                    self.write_log(
                        action::EDIT,
                        log_error::USER_ERROR,
                        "File editing denied due to insufficient permissions",
                        Array::new(),
                    )?;
                    self.error("FileUtility.YouAreNotAllowedToEditFiles", &[])?;
                } else if error.is(class::INSUFFICIENT_FILE_WRITE_PERMISSIONS) {
                    self.write_log(
                        action::EDIT,
                        log_error::USER_ERROR,
                        "Save failed for file \"{identifier}\": insufficient write permissions",
                        context([("identifier", identifier.clone())]),
                    )?;
                    self.error("FileUtility.FileWasNotSaved", &[identifier])?;
                } else if error.is(class::ILLEGAL_FILE_EXTENSION) || error.is(class::RUNTIME) {
                    self.write_log(
                        action::EDIT,
                        log_error::USER_ERROR,
                        "Save failed for file \"{identifier}\": file extension rejected",
                        context([("identifier", identifier.clone())]),
                    )?;
                    self.error("FileUtility.FileWasNotSaved", &[identifier])?;
                } else {
                    return Err(error);
                }
                Ok(CommandResult::Bool(false))
            }
        }
    }

    fn uploaded_file(&self, field: &str) -> Option<&UploadedFile> {
        self.uploaded_files
            .iter()
            .find(|(name, _)| name == field)
            .map(|(_, file)| file)
    }

    /// `uploadedFileHasClientName()`.
    fn uploaded_file_has_client_name(&self, field: &str) -> bool {
        self.uploaded_file(field)
            .is_some_and(|file| !file.client_filename.is_empty() && file.client_filename != "0")
    }

    /// `func_upload()`.
    fn func_upload(&mut self, command: &Value) -> Result<CommandResult, Error> {
        let position = string(get(command, "data"));
        let field = format!("upload_{position}");
        if !self.uploaded_file_has_client_name(&field) {
            self.write_log(
                action::UPLOAD,
                log_error::SYSTEM_ERROR,
                "No file was uploaded",
                Array::new(),
            )?;
            self.error("FileUtility.NoFileWasUploaded", &[])?;
            return Ok(CommandResult::Bool(false));
        }
        let target_identifier = string(get(command, "target"));
        let target = match self.file_object(&target_identifier)? {
            FileOrFolder::Folder(folder) => folder,
            FileOrFolder::File(_) => {
                return Err(Error::exception(
                    "Error",
                    0,
                    "Call to undefined method TYPO3\\CMS\\Core\\Resource\\File::addUploadedFile()",
                ));
            }
        };
        let upload = self.uploaded_file(&field).cloned().expect("uploaded file");
        let destination = target.identifier().to_string();
        let name = upload.client_filename.clone();
        let mut results = Vec::new();
        match target.add_uploaded_file(self.fal, &upload, self.existing_files_conflict_mode) {
            Ok(file) => {
                if self.existing_files_conflict_mode == DuplicationBehavior::Replace
                    && let AnyFile::File(file) = &file
                {
                    crate::index::indexer::update_index_entry(
                        self.fal,
                        &file.storage(),
                        file,
                        false,
                    )?;
                }
                self.internal_upload_map
                    .insert(position.clone(), file.combined_identifier());
                if file.name() != name {
                    self.message(
                        "FileUtility.FileNameSanitized",
                        &[name.clone(), file.name()],
                        severity::WARNING,
                    )?;
                }
                self.write_log(
                    action::UPLOAD,
                    log_error::MESSAGE,
                    "File \"{identifier}\" uploaded to \"{destination}\"",
                    context([
                        ("identifier", name.clone()),
                        ("destination", destination.clone()),
                    ]),
                )?;
                self.message(
                    "FileUtility.UploadingFileTo",
                    &[name, destination],
                    severity::OK,
                )?;
                results.push(file);
            }
            Err(error) => self.upload_error(&error, &name, &destination, false)?,
        }
        Ok(CommandResult::Files(results))
    }

    /// The `catch` blocks of uploading and replacing files.
    fn upload_error(
        &self,
        error: &Error,
        name: &str,
        destination: &str,
        replace: bool,
    ) -> Result<(), Error> {
        let name = name.to_string();
        let destination = destination.to_string();
        if error.is(class::INSUFFICIENT_FILE_WRITE_PERMISSIONS) {
            if replace {
                self.write_log(
                    action::UPLOAD,
                    log_error::USER_ERROR,
                    "Overwrite denied for \"{destination}\" due to insufficient permissions",
                    context([("destination", name.clone())]),
                )?;
            } else {
                self.write_log(
                    action::UPLOAD,
                    log_error::USER_ERROR,
                    "Overwrite denied for \"{identifier}\" due to insufficient permissions",
                    context([("identifier", name.clone())]),
                )?;
            }
            self.error("FileUtility.YouAreNotAllowedToOverride", &[name])
        } else if error.is(class::UPLOAD) {
            self.write_log(
                action::UPLOAD,
                log_error::SYSTEM_ERROR,
                "Upload failed because no file was provided",
                Array::new(),
            )?;
            self.error("FileUtility.TheUploadHasFailedNoUploadedFileFound", &[])
        } else if error.is(class::INSUFFICIENT_USER_PERMISSIONS) {
            self.write_log(
                action::UPLOAD,
                log_error::USER_ERROR,
                "File uploading denied due to insufficient permissions",
                Array::new(),
            )?;
            self.error("FileUtility.YouAreNotAllowedToUploadFiles", &[])
        } else if error.is(class::UPLOAD_SIZE) {
            self.write_log(
                action::UPLOAD,
                log_error::USER_ERROR,
                "Upload failed: file \"{identifier}\" exceeds the configured size limit",
                context([("identifier", name.clone())]),
            )?;
            self.error("FileUtility.TheUploadedFileExceedsTheSize-limit", &[name])
        } else if error.is(class::INSUFFICIENT_FOLDER_WRITE_PERMISSIONS) {
            self.write_log(
                action::UPLOAD,
                log_error::USER_ERROR,
                "Destination path \"{destination}\" is outside the configured mountpoints",
                context([("destination", destination.clone())]),
            )?;
            self.error(
                "FileUtility.DestinationPathWasNotWithinYourMountpoints",
                &[destination],
            )
        } else if error.is(class::ILLEGAL_FILE_EXTENSION) {
            self.write_log(
                action::UPLOAD,
                log_error::USER_ERROR,
                "Extension of file name \"{identifier}\" is not allowed in \"{destination}\"",
                context([
                    ("identifier", name.clone()),
                    ("destination", destination.clone()),
                ]),
            )?;
            self.error(
                "FileUtility.ExtensionOfFileNameIsNotAllowedIn",
                &[name, destination],
            )
        } else if error.is(class::EXISTING_TARGET_FILE_NAME) {
            self.write_log(
                action::UPLOAD,
                log_error::USER_ERROR,
                "No unique filename available in \"{destination}\"",
                context([("destination", destination.clone())]),
            )?;
            self.error("FileUtility.NoUniqueFilenameAvailableIn", &[destination])
        } else if error.is(class::RESULT) {
            self.write_log(
                action::UPLOAD,
                log_error::USER_ERROR,
                if replace {
                    "Replacing file \"{identifier}\" to \"{destination}\" failed"
                } else {
                    "Uploading file \"{identifier}\" to \"{destination}\" failed"
                },
                context([("identifier", name), ("destination", destination)]),
            )?;
            self.result_hints(error)
        } else if error.is(class::RUNTIME) && !replace {
            self.write_log(
                action::UPLOAD,
                log_error::USER_ERROR,
                "Move failed for the uploaded file in \"{destination}\": insufficient write permissions. Error: {error}",
                context([("destination", destination.clone()), ("error", error.message().to_string())]),
            )?;
            self.error("FileUtility.UploadedFileCouldNotBeMoved", &[destination])
        } else {
            Err(error.clone())
        }
    }

    /// `replaceFile()`.
    fn replace_file(&mut self, command: &Value) -> Result<CommandResult, Error> {
        let position = string(get(command, "data"));
        let upload = self
            .uploaded_file(&format!("replace_{position}"))
            .filter(|upload| !upload.client_filename.is_empty() && upload.client_filename != "0")
            .cloned();
        let Some(upload) = upload.filter(|_| !position.is_empty()) else {
            self.write_log(
                action::UPLOAD,
                log_error::SYSTEM_ERROR,
                "No file was uploaded for replacement",
                Array::new(),
            )?;
            self.error("FileUtility.NoFileWasUploadedForReplacing", &[])?;
            return Ok(CommandResult::Bool(false));
        };
        let keep_file_name = get(command, "keepFilename").is_some_and(|value| value.to_bool());
        let identifier = string(get(command, "uid"));
        let object = self.file_object(&identifier)?;
        let FileOrFolder::File(AnyFile::File(original)) = object else {
            return Err(Error::unsupported("replacing a folder"));
        };
        let name = upload.client_filename.clone();
        let outcome = (|| -> Result<AnyFile, Error> {
            let folder = original.parent_folder(self.fal)?;
            let storage = original.storage();
            let extension = typo3_php::standard::pathinfo(&name)
                .extension
                .unwrap_or_default();
            if !keep_file_name {
                storage.replace_and_rename_uploaded_file(
                    self.fal,
                    &upload,
                    &AnyFile::File(original.clone()),
                    None,
                )
            } else if extension != original.extension() {
                let base = typo3_php::standard::pathinfo(&original.name()).filename;
                storage.replace_and_rename_uploaded_file(
                    self.fal,
                    &upload,
                    &AnyFile::File(original.clone()),
                    Some(&format!("{base}.{extension}")),
                )
            } else {
                storage.add_uploaded_file(
                    self.fal,
                    &upload,
                    Some(&folder),
                    Some(&original.name()),
                    DuplicationBehavior::Replace,
                )
            }
        })();
        // renaming changed it
        let destination = original.identifier();
        match outcome {
            Ok(file) => {
                self.internal_upload_map
                    .insert(position, file.combined_identifier());
                self.write_log(
                    action::UPLOAD,
                    log_error::MESSAGE,
                    "File \"{identifier}\" replaced with \"{destination}\"",
                    context([
                        ("identifier", name.clone()),
                        ("destination", destination.clone()),
                    ]),
                )?;
                self.message(
                    "FileUtility.ReplacingFileTo",
                    &[name, destination],
                    severity::OK,
                )?;
                Ok(CommandResult::Files(vec![file]))
            }
            Err(error) => {
                self.upload_error(&error, &name, &destination, true)?;
                Ok(CommandResult::Files(Vec::new()))
            }
        }
    }
}

/// A file of a result, for hosts that need the `File` (`$fileData['newfile'][0]`).
pub fn file_of(result: &CommandResult) -> Option<Rc<File>> {
    match result {
        CommandResult::File(AnyFile::File(file)) => Some(file.clone()),
        _ => None,
    }
}
