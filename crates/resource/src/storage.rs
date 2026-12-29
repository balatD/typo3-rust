//! `ResourceStorage`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use indexmap::IndexMap;
use typo3_core::CoreEvent;
use typo3_php::standard::{basename, pathinfo};
use typo3_php::{Array, Value};

use crate::driver::{Capabilities, Driver};
use crate::event::*;
use crate::file::{AnyFile, File};
use crate::filter::NameFilter;
use crate::folder::Folder;
use crate::processing::ProcessedFile;
use crate::values::{self, get, int_at, string_at};
use crate::{Error, Fal, class, events, factory, folder_role, index, storage_repository};

pub const PROCESSING_FOLDER_LEVELS: usize = 2;
const TEMPORARY_OFFLINE_LIFETIME: i64 = 300;
pub const DEFAULT_PROCESSING_FOLDER: &str = "_processed_";

/// `DuplicationBehavior`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DuplicationBehavior {
    Rename,
    Replace,
    Cancel,
}

impl DuplicationBehavior {
    pub fn value(self) -> &'static str {
        match self {
            DuplicationBehavior::Rename => "rename",
            DuplicationBehavior::Replace => "replace",
            DuplicationBehavior::Cancel => "cancel",
        }
    }

    pub fn try_from_value(value: &str) -> Option<Self> {
        match value {
            "rename" => Some(DuplicationBehavior::Rename),
            "replace" => Some(DuplicationBehavior::Replace),
            "cancel" => Some(DuplicationBehavior::Cancel),
            _ => None,
        }
    }
}

/// A file mount of a storage: the row (`sys_filemounts` and the additional data) and its folder.
#[derive(Debug, Clone)]
pub struct FileMount {
    pub data: Array,
    pub folder: Folder,
}

impl FileMount {
    pub fn read_only(&self) -> bool {
        values::truthy_at(&self.data, "read_only")
    }
}

/// An uploaded file: `UploadedFile` or an entry of `$_FILES`.
#[derive(Debug, Clone)]
pub struct UploadedFile {
    /// `getTemporaryFileName()` / `tmp_name`.
    pub temporary_path: String,
    pub size: i64,
    pub error: i64,
    /// `getClientFilename()` / `name`.
    pub client_filename: String,
    pub client_media_type: String,
    /// Whether this is a `$_FILES` entry (the name is normalized) rather than an `UploadedFile`.
    pub is_array: bool,
}

/// A resource whose public URL is asked for.
#[derive(Clone, Copy)]
pub enum UrlResource<'r> {
    File(&'r Rc<File>),
    Processed(&'r Rc<ProcessedFile>),
    Folder(&'r Folder),
}

impl UrlResource<'_> {
    fn identifier(&self) -> String {
        match self {
            UrlResource::File(file) => file.identifier(),
            UrlResource::Processed(file) => file.identifier(),
            UrlResource::Folder(folder) => folder.identifier().to_string(),
        }
    }
}

pub struct ResourceStorage {
    driver: RefCell<Rc<dyn Driver>>,
    record: RefCell<Array>,
    configuration: RefCell<Array>,
    capabilities: RefCell<Capabilities>,
    evaluate_permissions: Cell<bool>,
    file_mounts: RefCell<IndexMap<String, FileMount>>,
    user_permissions: RefCell<Array>,
    processing_folder: RefCell<Option<Folder>>,
    processing_folders: RefCell<Option<Vec<Folder>>>,
    is_online: Cell<Option<bool>>,
    is_default: Cell<bool>,
    filters: RefCell<Vec<NameFilter>>,
    /// Whether the core listeners get the events of this storage (not with a `NoopEventDispatcher`).
    listeners: Cell<bool>,
    me: std::rc::Weak<ResourceStorage>,
}

impl std::fmt::Debug for ResourceStorage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ResourceStorage({})", self.uid())
    }
}

/// The default filters (`$GLOBALS['TYPO3_CONF_VARS']['SYS']['fal']['defaultFilterCallbacks']`).
pub fn default_filters() -> Vec<NameFilter> {
    vec![NameFilter::HiddenFilesAndFolders]
}

impl ResourceStorage {
    /// `new ResourceStorage($driver, $storageRecord)`: the configuration is the array in the
    /// record or the converted flex form of it.
    pub fn new(fal: &Fal, driver: Rc<dyn Driver>, record: Array) -> Result<Rc<Self>, Error> {
        if get(&record, "uid").is_none_or(Value::is_null) {
            return Err(Error::exception(
                class::INVALID_ARGUMENT,
                1688920972,
                "$storageRecord['uid'] is unexpectedly not set",
            ));
        }
        let configuration = match get(&record, "configuration") {
            Some(Value::Array(configuration)) => configuration.clone(),
            Some(value) if value.to_bool() => {
                crate::flexform::convert_flex_form_content_to_array(&values::string(value))?
            }
            _ => Array::new(),
        };
        let mut bits = 0;
        if values::truthy_at(&record, "is_browsable") {
            bits += Capabilities::BROWSABLE;
        }
        if values::truthy_at(&record, "is_public") {
            bits += Capabilities::PUBLIC;
        }
        if values::truthy_at(&record, "is_writable") {
            bits += Capabilities::WRITABLE;
        }
        bits += Capabilities::HIERARCHICAL_IDENTIFIERS;
        let capabilities = Capabilities::new(bits);
        let storage = Rc::new_cyclic(|me| Self {
            driver: RefCell::new(driver.clone()),
            record: RefCell::new(record.clone()),
            configuration: RefCell::new(configuration),
            capabilities: RefCell::new(capabilities.clone()),
            evaluate_permissions: Cell::new(false),
            file_mounts: RefCell::new(IndexMap::new()),
            user_permissions: RefCell::new(Array::new()),
            processing_folder: RefCell::new(None),
            processing_folders: RefCell::new(None),
            is_online: Cell::new(None),
            is_default: Cell::new(false),
            filters: RefCell::new(default_filters()),
            listeners: Cell::new(true),
            me: me.clone(),
        });
        driver.set_storage_uid(int_at(&record, "uid"));
        driver.merge_configuration_capabilities(&capabilities);
        match driver.process_configuration(fal) {
            Ok(()) => {}
            Err(error) if error.is(class::INVALID_CONFIGURATION) => {
                storage.is_online.set(Some(false))
            }
            Err(error) => return Err(error),
        }
        driver.initialize();
        *storage.capabilities.borrow_mut() = driver.capabilities();
        storage
            .is_default
            .set(get(&record, "is_default").is_some_and(|value| {
                values::int(value) == 1 && !matches!(value, Value::String(s) if s.is_empty())
            }));
        Ok(storage)
    }

    /// Dispatches the events of this storage to no listeners (`NoopEventDispatcher`).
    pub fn without_event_listeners(&self) {
        self.listeners.set(false);
    }

    fn rc(&self) -> Rc<ResourceStorage> {
        self.me.upgrade().expect("storage is alive")
    }

    pub fn configuration(&self) -> Array {
        self.configuration.borrow().clone()
    }

    pub fn set_configuration(&self, configuration: Array) {
        *self.configuration.borrow_mut() = configuration;
    }

    pub fn storage_record(&self) -> Array {
        self.record.borrow().clone()
    }

    pub fn set_driver(&self, driver: Rc<dyn Driver>) {
        *self.driver.borrow_mut() = driver;
    }

    pub fn driver(&self) -> Rc<dyn Driver> {
        self.driver.borrow().clone()
    }

    pub fn name(&self) -> String {
        string_at(&self.record.borrow(), "name")
    }

    pub fn uid(&self) -> i64 {
        int_at(&self.record.borrow(), "uid")
    }

    pub fn has_children(&self) -> bool {
        true
    }

    pub fn is_fallback_storage(&self) -> bool {
        self.uid() == 0
    }

    pub fn capabilities(&self) -> Capabilities {
        self.capabilities.borrow().clone()
    }

    pub fn has_capability(&self, capability: i64) -> bool {
        self.capabilities.borrow().has_capability(capability)
    }

    pub fn is_public(&self) -> bool {
        self.has_capability(Capabilities::PUBLIC)
    }

    pub fn is_writable(&self) -> bool {
        self.has_capability(Capabilities::WRITABLE)
    }

    pub fn is_browsable(&self, fal: &Fal) -> bool {
        self.is_online(fal) && self.has_capability(Capabilities::BROWSABLE)
    }

    pub fn has_hierarchical_identifiers(&self) -> bool {
        self.has_capability(Capabilities::HIERARCHICAL_IDENTIFIERS)
    }

    pub fn uses_case_sensitive_identifiers(&self) -> bool {
        self.driver().is_case_sensitive_file_system()
    }

    pub fn is_online(&self, fal: &Fal) -> bool {
        if self.is_online.get().is_none() {
            if self.uid() == 0 {
                self.is_online.set(Some(true));
            }
            let is_online_field = get(&self.record.borrow(), "is_online")
                .cloned()
                .unwrap_or(Value::Null);
            if typo3_php::compare::equals(
                &is_online_field,
                &Value::Int(0),
                &mut typo3_php::Warnings(&mut Vec::new()),
            ) {
                self.is_online.set(Some(false));
            }
            if self.is_online.get() != Some(false) {
                if fal.is_frontend_request() {
                    self.is_online.set(Some(true));
                } else {
                    self.is_online.set(Some(
                        !fal.hash_cache_has(&self.offline_state_cache_identifier()),
                    ));
                }
            }
        }
        self.is_online.get().unwrap_or(false)
    }

    pub fn auto_extract_metadata_enabled(&self) -> bool {
        values::truthy_at(&self.record.borrow(), "auto_extract_metadata")
    }

    pub fn mark_as_permanently_offline(&self, fal: &Fal) -> Result<(), Error> {
        if self.uid() > 0 {
            let mut data = typo3_database::Row::new();
            data.insert("is_online".into(), 0i64.into());
            let mut identifiers = typo3_database::Row::new();
            identifiers.insert("uid".into(), self.uid().into());
            fal.connection
                .update("sys_file_storage", &data, &identifiers)?;
        }
        self.record.borrow_mut().insert("is_online", 0);
        self.is_online.set(Some(false));
        Ok(())
    }

    pub fn mark_as_temporary_offline(&self, fal: &Fal) {
        fal.hash_cache_set(
            &self.offline_state_cache_identifier(),
            TEMPORARY_OFFLINE_LIFETIME,
        );
        self.record.borrow_mut().insert("is_online", 0);
        self.is_online.set(Some(false));
    }

    fn offline_state_cache_identifier(&self) -> String {
        format!("offline-{}", self.uid())
    }

    /// `addFileMount()`; `additional_data` empty or `None` for a mount without row.
    pub fn add_file_mount(
        &self,
        fal: &Fal,
        identifier: &str,
        additional_data: Option<Array>,
    ) -> Result<(), Error> {
        let driver = self.driver();
        if !driver.folder_exists(fal, identifier)? {
            return Err(Error::exception(
                class::FOLDER_DOES_NOT_EXIST,
                1334427099,
                format!("Folder for file mount {identifier} does not exist."),
            ));
        }
        let data = driver.folder_info_by_identifier(fal, identifier)?;
        let folder =
            self.create_folder_object(&string_at(&data, "identifier"), &string_at(&data, "name"));
        let identifier = folder.identifier().to_string();
        let additional_data = additional_data.unwrap_or_default();
        if let Some(existing) = self.file_mounts.borrow().get(&identifier)
            && !existing.data.is_empty()
            && !existing.read_only()
            && values::truthy_at(&additional_data, "read_only")
        {
            return Ok(());
        }
        let mut data = additional_data;
        if data.is_empty() {
            data.insert("path", identifier.as_str());
            data.insert("title", identifier.as_str());
        } else if get(&data, "title").is_none_or(Value::is_null) {
            data.insert("title", identifier.as_str());
        }
        self.file_mounts
            .borrow_mut()
            .insert(identifier, FileMount { data, folder });
        Ok(())
    }

    pub fn file_mounts(&self) -> IndexMap<String, FileMount> {
        self.file_mounts.borrow().clone()
    }

    pub fn is_file_mount_folder(&self, folder: &Folder) -> bool {
        self.file_mounts
            .borrow()
            .values()
            .any(|mount| mount.folder.combined_identifier() == folder.combined_identifier())
    }

    /// `isWithinFileMountBoundaries()` for a resource identifier.
    pub fn is_within_file_mount_boundaries(
        &self,
        fal: &Fal,
        identifier: &str,
        check_write_access: bool,
    ) -> Result<bool, Error> {
        if !self.evaluate_permissions.get() {
            return Ok(true);
        }
        if self.is_within_processing_folder(fal, identifier)? {
            return Ok(true);
        }
        let mut is_within = false;
        let mut writable = false;
        let driver = self.driver();
        let mounts = self.file_mounts.borrow().clone();
        for mount in mounts.values() {
            if driver.is_within(mount.folder.identifier(), identifier)? {
                is_within = true;
                if !check_write_access {
                    break;
                }
                if !mount.read_only() {
                    writable = true;
                    break;
                }
            }
        }
        Ok(if check_write_access {
            writable
        } else {
            is_within
        })
    }

    pub fn set_evaluate_permissions(&self, evaluate: bool) {
        self.evaluate_permissions.set(evaluate);
    }

    pub fn evaluate_permissions(&self) -> bool {
        self.evaluate_permissions.get()
    }

    pub fn set_user_permissions(&self, permissions: Array) {
        *self.user_permissions.borrow_mut() = permissions;
    }

    pub fn check_user_action_permission(&self, action: &str, kind: &str) -> bool {
        if !self.evaluate_permissions.get() {
            return true;
        }
        let kind = kind.to_ascii_lowercase();
        let mut chars = kind.chars();
        let ucfirst = chars
            .next()
            .map(|first| first.to_ascii_uppercase().to_string() + chars.as_str())
            .unwrap_or_default();
        let key = format!("{}{ucfirst}", action.to_ascii_lowercase());
        values::truthy_at(&self.user_permissions.borrow(), &key)
    }

    pub fn check_file_action_permission(
        &self,
        fal: &Fal,
        action: &str,
        file: &AnyFile,
    ) -> Result<bool, Error> {
        let is_processed = matches!(file, AnyFile::Processed(_));
        if action == "editMeta" {
            return Ok(!is_processed
                && self.is_within_file_mount_boundaries(fal, &file.identifier(), true)?);
        }
        if !is_processed && !self.check_user_action_permission(action, "File") {
            return Ok(false);
        }
        if !self.check_valid_file_extension(fal, file) {
            return Ok(false);
        }
        let is_read_check = ["read", "copy", "move", "replace"].contains(&action);
        let is_write_check =
            ["add", "write", "move", "rename", "replace", "delete"].contains(&action);
        if !is_processed
            && !self.is_within_file_mount_boundaries(fal, &file.identifier(), is_write_check)?
        {
            return Ok(false);
        }
        let mut is_missing = false;
        if let AnyFile::File(file) = file {
            is_missing = file.is_missing(fal)?;
        }
        let driver = self.driver();
        if !driver.file_exists(fal, &file.identifier())?
            && let AnyFile::File(file) = file
        {
            file.set_missing(fal, true)?;
            is_missing = true;
        }
        if is_write_check && (is_missing || !self.is_writable()) {
            return Ok(false);
        }
        if !is_missing {
            let (read, write) = driver.permissions(fal, &file.identifier())?;
            if is_read_check && !read {
                return Ok(false);
            }
            if is_write_check && !write {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub fn check_folder_action_permission(
        &self,
        fal: &Fal,
        action: &str,
        folder: Option<&Folder>,
    ) -> Result<bool, Error> {
        if !self.check_user_action_permission(action, "Folder") {
            return Ok(false);
        }
        let Some(folder) = folder else {
            return Ok(true);
        };
        let is_read_check = ["read", "copy"].contains(&action);
        let is_write_check = ["add", "move", "write", "delete", "rename"].contains(&action);
        if !self.is_within_file_mount_boundaries(fal, folder.identifier(), is_write_check)? {
            return Ok(false);
        }
        if is_read_check && !self.is_browsable(fal) {
            return Ok(false);
        }
        if is_write_check && !self.is_writable() {
            return Ok(false);
        }
        let (read, write) = self.driver().permissions(fal, folder.identifier())?;
        if is_read_check && !read {
            return Ok(false);
        }
        if is_write_check && !write {
            return Ok(false);
        }
        if !self.is_allowed_action_on_mount_folder(action, folder) {
            return Ok(false);
        }
        Ok(true)
    }

    fn is_allowed_action_on_mount_folder(&self, action: &str, folder: &Folder) -> bool {
        if !self.is_file_mount_folder(folder) {
            return true;
        }
        !["move", "delete", "rename"].contains(&action)
    }

    fn check_file_extension_permission(&self, fal: &Fal, file_name: &str) -> Result<bool, Error> {
        let file_name = self.driver().sanitize_file_name(fal, file_name)?;
        Ok(crate::file_name_validator(fal).is_valid(&file_name))
    }

    pub fn check_valid_file_extension(&self, fal: &Fal, file: &AnyFile) -> bool {
        let validator = crate::file_name_validator(fal);
        validator.is_valid(&file.name()) && validator.is_valid(basename(&file.identifier()))
    }

    fn assure_folder_read_permission(
        &self,
        fal: &Fal,
        folder: Option<&Folder>,
    ) -> Result<(), Error> {
        if !self.check_folder_action_permission(fal, "read", folder)? {
            return Err(match folder {
                None => Error::exception(
                    class::INSUFFICIENT_FOLDER_ACCESS_PERMISSIONS,
                    1430657869,
                    "You are not allowed to read folders",
                ),
                Some(folder) => Error::exception(
                    class::INSUFFICIENT_FOLDER_ACCESS_PERMISSIONS,
                    1375955684,
                    format!(
                        "You are not allowed to access the given folder: \"{}\"",
                        folder.name()
                    ),
                ),
            });
        }
        Ok(())
    }

    fn assure_folder_delete_permission(
        &self,
        fal: &Fal,
        folder: &Folder,
        check_recursively: bool,
    ) -> Result<(), Error> {
        if check_recursively && !self.check_user_action_permission("recursivedelete", "Folder") {
            return Err(Error::exception(
                class::INSUFFICIENT_USER_PERMISSIONS,
                1377779423,
                "You are not allowed to delete folders recursively",
            ));
        }
        if !self.check_folder_action_permission(fal, "delete", Some(folder))? {
            return Err(Error::exception(
                class::INSUFFICIENT_FOLDER_ACCESS_PERMISSIONS,
                1377779039,
                format!(
                    "You are not allowed to delete the given folder: \"{}\"",
                    folder.name()
                ),
            ));
        }
        if !self.check_user_action_permission("write", "Folder") {
            return Err(Error::exception(
                class::INSUFFICIENT_FOLDER_WRITE_PERMISSIONS,
                1377779111,
                "Writing to folders is not allowed.",
            ));
        }
        Ok(())
    }

    fn assure_file_read_permission(&self, fal: &Fal, file: &AnyFile) -> Result<(), Error> {
        if !self.check_file_action_permission(fal, "read", file)? {
            return Err(Error::exception(
                class::INSUFFICIENT_FILE_ACCESS_PERMISSIONS,
                1375955429,
                format!(
                    "You are not allowed to access that file: \"{}\"",
                    file.name()
                ),
            ));
        }
        if !self.check_valid_file_extension(fal, file) {
            return Err(Error::exception(
                class::ILLEGAL_FILE_EXTENSION,
                1375955430,
                format!(
                    "You are not allowed to use that file extension. File: \"{}\"",
                    file.name()
                ),
            ));
        }
        Ok(())
    }

    fn assure_file_write_permissions(&self, fal: &Fal, file: &AnyFile) -> Result<(), Error> {
        if !self.check_file_action_permission(fal, "write", file)? {
            return Err(Error::exception(
                class::INSUFFICIENT_FILE_WRITE_PERMISSIONS,
                1330121088,
                format!("Writing to file \"{}\" is not allowed.", file.identifier()),
            ));
        }
        if !self.check_valid_file_extension(fal, file) {
            return Err(Error::exception(
                class::ILLEGAL_FILE_EXTENSION,
                1366711933,
                format!(
                    "You are not allowed to edit a file with extension \"{}\"",
                    file.extension()
                ),
            ));
        }
        Ok(())
    }

    fn assure_file_replace_permissions(&self, fal: &Fal, file: &AnyFile) -> Result<(), Error> {
        if !self.check_file_action_permission(fal, "replace", file)? {
            return Err(Error::exception(
                class::INSUFFICIENT_FILE_WRITE_PERMISSIONS,
                1436899571,
                format!("Replacing file \"{}\" is not allowed.", file.identifier()),
            ));
        }
        let parent = file.parent_folder(fal)?;
        if !self.check_folder_action_permission(fal, "write", Some(&parent))? {
            return Err(Error::exception(
                class::INSUFFICIENT_FOLDER_WRITE_PERMISSIONS,
                1436899572,
                format!(
                    "You are not allowed to write to the target folder \"{}\"",
                    file.identifier()
                ),
            ));
        }
        Ok(())
    }

    fn assure_file_delete_permissions(&self, fal: &Fal, file: &AnyFile) -> Result<(), Error> {
        if !self.check_valid_file_extension(fal, file) {
            return Err(Error::exception(
                class::ILLEGAL_FILE_EXTENSION,
                1377778916,
                format!(
                    "You are not allowed to delete a file with extension \"{}\"",
                    file.extension()
                ),
            ));
        }
        if let AnyFile::File(original) = file {
            if !self.check_file_action_permission(fal, "delete", file)? {
                if original.is_missing(fal)? {
                    return Ok(());
                }
                return Err(Error::exception(
                    class::INSUFFICIENT_FILE_WRITE_PERMISSIONS,
                    1319550425,
                    format!(
                        "You are not allowed to delete the file \"{}\"",
                        file.identifier()
                    ),
                ));
            }
            if !self.check_user_action_permission("write", "Folder") {
                return Err(Error::exception(
                    class::INSUFFICIENT_FOLDER_WRITE_PERMISSIONS,
                    1377778702,
                    "Writing to folders is not allowed.",
                ));
            }
        }
        Ok(())
    }

    fn assure_file_add_permissions(
        &self,
        fal: &Fal,
        target_folder: &Folder,
        target_file_name: &str,
    ) -> Result<(), Error> {
        if !self.check_file_extension_permission(fal, target_file_name)? {
            return Err(Error::exception(
                class::ILLEGAL_FILE_EXTENSION,
                1322120271,
                format!("Extension of file name is not allowed in \"{target_file_name}\"!"),
            ));
        }
        if !self.check_user_action_permission("add", "File") {
            return Err(Error::exception(
                class::INSUFFICIENT_USER_PERMISSIONS,
                1376992145,
                format!(
                    "You are not allowed to add files to this storage \"{}\"",
                    self.uid()
                ),
            ));
        }
        if !self.check_folder_action_permission(fal, "write", Some(target_folder))? {
            return Err(Error::exception(
                class::INSUFFICIENT_FOLDER_WRITE_PERMISSIONS,
                1322120356,
                format!(
                    "You are not allowed to write to the target folder \"{}\"",
                    target_folder.identifier()
                ),
            ));
        }
        Ok(())
    }

    fn assure_file_upload_permissions(
        &self,
        fal: &Fal,
        upload: &UploadedFile,
        target_folder: &Folder,
        target_file_name: &str,
        size: i64,
    ) -> Result<(), Error> {
        let local_path = upload.temporary_path.clone();
        let max = fal.configuration.max_upload_file_size * 1024;
        if max > 0 && size >= max {
            fal.fs().unlink(&local_path);
            return Err(Error::exception(
                class::UPLOAD_SIZE,
                1322110041,
                format!("The uploaded file exceeds the size-limit of {max} bytes"),
            ));
        }
        self.assure_file_add_permissions(fal, target_folder, target_file_name)
    }

    fn assure_file_move_permissions(
        &self,
        fal: &Fal,
        file: &AnyFile,
        target_folder: &Folder,
        target_file_name: &str,
    ) -> Result<(), Error> {
        if self.uid() != target_folder.storage().uid() {
            return Err(Error::exception(
                class::RUNTIME,
                1422553107,
                format!(
                    "The target folder is not in the same storage. Target folder given: \"{}\"",
                    target_folder.identifier()
                ),
            ));
        }
        if !self.check_file_extension_permission(fal, target_file_name)? {
            return Err(Error::exception(
                class::ILLEGAL_FILE_EXTENSION,
                1378243279,
                format!("Extension of file name is not allowed in \"{target_file_name}\"!"),
            ));
        }
        if !file
            .storage()
            .check_file_action_permission(fal, "move", file)?
        {
            return Err(Error::exception(
                class::INSUFFICIENT_USER_PERMISSIONS,
                1319219349,
                format!(
                    "You are not allowed to move files to storage \"{}\"",
                    self.uid()
                ),
            ));
        }
        if !self.check_folder_action_permission(fal, "write", Some(target_folder))? {
            return Err(Error::exception(
                class::INSUFFICIENT_FOLDER_ACCESS_PERMISSIONS,
                1319219350,
                format!(
                    "You are not allowed to write to the target folder \"{}\"",
                    target_folder.identifier()
                ),
            ));
        }
        Ok(())
    }

    fn assure_file_rename_permissions(
        &self,
        fal: &Fal,
        file: &AnyFile,
        target_file_name: &str,
    ) -> Result<(), Error> {
        if !self.check_file_extension_permission(fal, target_file_name)?
            || !self.check_valid_file_extension(fal, file)
        {
            return Err(Error::exception(
                class::ILLEGAL_FILE_EXTENSION,
                1371466663,
                format!(
                    "You are not allowed to rename a file with this extension. File given: \"{}\"",
                    file.name()
                ),
            ));
        }
        if !self.check_file_action_permission(fal, "rename", file)? {
            return Err(Error::exception(
                class::INSUFFICIENT_USER_PERMISSIONS,
                1319219351,
                format!(
                    "You are not allowed to rename files. File given: \"{}\"",
                    file.name()
                ),
            ));
        }
        if !self.check_folder_action_permission(fal, "write", None)? {
            return Err(Error::exception(
                class::INSUFFICIENT_FILE_WRITE_PERMISSIONS,
                1319219352,
                "You are not allowed to write to folders",
            ));
        }
        Ok(())
    }

    fn assure_file_copy_permissions(
        &self,
        fal: &Fal,
        file: &AnyFile,
        target_folder: &Folder,
        target_file_name: &str,
    ) -> Result<(), Error> {
        if self.uid() != target_folder.storage().uid() {
            return Err(Error::exception(
                class::RESOURCE,
                1319550405,
                format!(
                    "The operation of the folder cannot be called by this storage \"{}\"",
                    self.uid()
                ),
            ));
        }
        if !file
            .storage()
            .check_file_action_permission(fal, "copy", file)?
        {
            return Err(Error::exception(
                class::INSUFFICIENT_FILE_READ_PERMISSIONS,
                1319550426,
                format!(
                    "You are not allowed to copy the file \"{}\"",
                    file.identifier()
                ),
            ));
        }
        if !self.check_folder_action_permission(fal, "write", Some(target_folder))? {
            return Err(Error::exception(
                class::INSUFFICIENT_FOLDER_WRITE_PERMISSIONS,
                1319550435,
                format!(
                    "You are not allowed to write to the target folder \"{}\"",
                    target_folder.identifier()
                ),
            ));
        }
        if !self.check_file_extension_permission(fal, target_file_name)?
            || !self.check_valid_file_extension(fal, file)
        {
            return Err(Error::exception(
                class::ILLEGAL_FILE_EXTENSION,
                1319553317,
                "You are not allowed to copy a file of that type.",
            ));
        }
        Ok(())
    }

    fn assure_folder_copy_permissions(
        &self,
        fal: &Fal,
        folder: &Folder,
        target_parent: &Folder,
    ) -> Result<(), Error> {
        if self.uid() != target_parent.storage().uid() {
            return Err(Error::exception(
                class::RESOURCE,
                1377777624,
                format!(
                    "The operation of the folder cannot be called by this storage \"{}\"",
                    self.uid()
                ),
            ));
        }
        if !folder
            .storage()
            .check_folder_action_permission(fal, "copy", Some(folder))?
        {
            return Err(Error::exception(
                class::INSUFFICIENT_FILE_READ_PERMISSIONS,
                1377777629,
                format!(
                    "You are not allowed to copy the folder \"{}\"",
                    folder.identifier()
                ),
            ));
        }
        if !self.check_folder_action_permission(fal, "write", Some(target_parent))? {
            return Err(Error::exception(
                class::INSUFFICIENT_FOLDER_WRITE_PERMISSIONS,
                1377777635,
                format!(
                    "You are not allowed to write to the target folder \"{}\"",
                    target_parent.identifier()
                ),
            ));
        }
        Ok(())
    }

    fn assure_folder_move_permissions(
        &self,
        fal: &Fal,
        folder: &Folder,
        target_parent: &Folder,
    ) -> Result<(), Error> {
        if self.uid() != target_parent.storage().uid() {
            return Err(Error::exception(
                class::INVALID_ARGUMENT,
                1325777289,
                "Cannot move a folder into a folder that does not belong to this storage.",
            ));
        }
        if !folder
            .storage()
            .check_folder_action_permission(fal, "move", Some(folder))?
        {
            return Err(Error::exception(
                class::INSUFFICIENT_FILE_READ_PERMISSIONS,
                1377778045,
                format!(
                    "You are not allowed to copy the folder \"{}\"",
                    folder.identifier()
                ),
            ));
        }
        if !self.check_folder_action_permission(fal, "write", Some(target_parent))? {
            return Err(Error::exception(
                class::INSUFFICIENT_FOLDER_WRITE_PERMISSIONS,
                1377778049,
                format!(
                    "You are not allowed to write to the target folder \"{}\"",
                    target_parent.identifier()
                ),
            ));
        }
        Ok(())
    }

    /// `ResourceConsistencyService::validate()` for a local file or a file object.
    fn assure_resource_consistency(
        &self,
        fal: &Fal,
        resource: Consistency<'_>,
        file_name: &str,
    ) -> Result<(), Error> {
        crate::mime::validate(fal, &self.rc(), resource, file_name)
    }

    /// `sanitizeFileName()`; `SanitizeFileNameEvent` has no core listeners.
    pub fn sanitize_file_name(
        &self,
        fal: &Fal,
        file_name: &str,
        target_folder: Option<&Folder>,
    ) -> Result<String, Error> {
        if target_folder.is_none() {
            self.default_folder(fal)?;
        }
        self.driver().sanitize_file_name(fal, file_name)
    }

    pub fn add_file(
        &self,
        fal: &Fal,
        local_file_path: &str,
        target_folder: &Folder,
        target_file_name: &str,
        conflict_mode: DuplicationBehavior,
        remove_original: bool,
    ) -> Result<Rc<File>, Error> {
        let local_file_path = typo3_core::path::canonical_path(local_file_path);
        if !fal.fs().file_exists(&local_file_path) {
            return Err(Error::exception(
                class::INVALID_ARGUMENT,
                1319552745,
                format!("File \"{local_file_path}\" does not exist."),
            ));
        }
        let name = if target_file_name.is_empty() {
            basename(&local_file_path)
        } else {
            target_file_name
        };
        let mut target_file_name = self.sanitize_file_name(fal, name, Some(target_folder))?;
        if self.listeners.get() {
            events::before_file_added(fal, &local_file_path)?;
        }
        let event = self.dispatch(fal, || BeforeFileAddedEvent {
            file_name: target_file_name.clone(),
            source_file_path: local_file_path.clone(),
            target_folder: target_folder.clone(),
            storage: self.rc(),
        })?;
        if let Some(event) = event {
            target_file_name = event.file_name;
        }
        self.assure_file_add_permissions(fal, target_folder, &target_file_name)?;
        self.assure_resource_consistency(
            fal,
            Consistency::Path(&local_file_path),
            &target_file_name,
        )?;
        let driver = self.driver();
        let mut replace_existing = false;
        if conflict_mode == DuplicationBehavior::Cancel
            && driver.file_exists_in_folder(fal, &target_file_name, target_folder.identifier())?
        {
            return Err(Error::exception(
                class::EXISTING_TARGET_FILE_NAME,
                1322121068,
                format!(
                    "File \"{target_file_name}\" already exists in folder {}",
                    target_folder.identifier()
                ),
            ));
        }
        if conflict_mode == DuplicationBehavior::Rename {
            target_file_name = self.unique_name(fal, target_folder, &target_file_name, false)?;
        } else if conflict_mode == DuplicationBehavior::Replace
            && driver.file_exists_in_folder(fal, &target_file_name, target_folder.identifier())?
        {
            replace_existing = true;
        }
        let identifier = driver.add_file(
            fal,
            &local_file_path,
            target_folder.identifier(),
            &target_file_name,
            remove_original,
        )?;
        let file = self
            .file_by_identifier(fal, &identifier)?
            .and_then(AnyFile::into_file)
            .ok_or_else(|| {
                Error::exception(
                    class::RUNTIME,
                    0,
                    format!("No file object for {identifier}"),
                )
            })?;
        if replace_existing {
            index::indexer::update_index_entry(fal, &self.rc(), &file, false)?;
        }
        if self.listeners.get() {
            events::after_file_added(fal, &file)?;
        }
        self.dispatch(fal, || AfterFileAddedEvent {
            file: file.clone(),
            folder: target_folder.clone(),
        })?;
        Ok(file)
    }

    /// `updateProcessedFile()`.
    pub fn update_processed_file(
        &self,
        fal: &Fal,
        local_file_path: &str,
        processed_file: &Rc<ProcessedFile>,
        processing_folder: Option<Folder>,
    ) -> Result<(), Error> {
        if !fal.fs().file_exists(local_file_path) {
            return Err(Error::exception(
                class::INVALID_ARGUMENT,
                1319552746,
                format!("File \"{local_file_path}\" does not exist."),
            ));
        }
        let processing_folder = match processing_folder {
            Some(folder) => folder,
            None => self.processing_folder(fal, Some(&processed_file.original_file()))?,
        };
        let identifier = self.driver().add_file(
            fal,
            local_file_path,
            processing_folder.identifier(),
            &processed_file.name(),
            true,
        )?;
        processed_file.set_identifier(&identifier);
        Ok(())
    }

    pub fn hash_file(&self, fal: &Fal, file: &AnyFile, algorithm: &str) -> Result<String, Error> {
        self.hash_file_by_identifier(fal, &file.identifier(), algorithm)
    }

    pub fn hash_file_by_identifier(
        &self,
        fal: &Fal,
        identifier: &str,
        algorithm: &str,
    ) -> Result<String, Error> {
        let hash = self.driver().hash(fal, identifier, algorithm)?;
        if hash.is_empty() {
            return Err(Error::exception(
                class::INVALID_HASH,
                1551950301,
                "Hash has to be non-empty string.",
            ));
        }
        Ok(hash)
    }

    pub fn hash_file_identifier(&self, identifier: &str) -> Result<String, Error> {
        self.driver().hash_identifier(identifier)
    }

    /// Dispatches an event to the listeners of the extensions.
    fn dispatch<E: CoreEvent>(
        &self,
        fal: &Fal,
        event: impl FnOnce() -> E,
    ) -> Result<Option<E>, Error> {
        if !self.listeners.get() {
            return Ok(None);
        }
        Ok(fal.events.dispatch(event)?)
    }

    /// `getPublicUrl()`.
    pub fn public_url(
        &self,
        fal: &Fal,
        resource: UrlResource<'_>,
    ) -> Result<Option<String>, Error> {
        if !self.is_online(fal) {
            return Ok(None);
        }
        let event = self.dispatch(fal, || GeneratePublicUrlForResourceEvent {
            resource: resource.into(),
            storage: self.rc(),
            public_url: None,
        })?;
        let mut public_url = event.and_then(|event| event.public_url);
        if let Some(prefix) = fal.url_prefix.as_deref()
            && !fal.url_prefix_active.get()
            && self.driver_type() == "Local"
        {
            fal.url_prefix_active.set(true);
            let original = self.public_url(fal, resource);
            fal.url_prefix_active.set(false);
            if let Some(original) = original?
                && !original.is_empty()
                && !(original.starts_with("//")
                    || original.find("://").is_some_and(|position| position > 0))
            {
                public_url = Some(format!("{prefix}{original}"));
            }
        }
        let identifier = resource.identifier();
        let is_streamed = matches!(resource, UrlResource::File(_) | UrlResource::Processed(_))
            && self.driver_type() == "Local"
            && fal.is_streamed(&identifier);
        if public_url.is_none()
            && !is_streamed
            && let UrlResource::File(file) = resource
        {
            public_url = crate::online_media::public_url(fal, file)?;
        }
        if public_url.is_none() {
            if self.has_capability(Capabilities::PUBLIC) && !is_streamed {
                public_url = self.driver().public_url(&identifier);
            }
            if public_url.is_none()
                && !matches!(resource, UrlResource::Folder(_))
                && let Some(request) = &fal.request
            {
                let (kind, key, uid) = match resource {
                    UrlResource::File(file) => ("f", "f", file.uid()),
                    UrlResource::Processed(file) => ("p", "p", file.uid()),
                    UrlResource::Folder(_) => unreachable!(),
                };
                let parameters = [
                    ("eID", "dumpFile".to_string()),
                    ("t", kind.to_string()),
                    (key, uid.to_string()),
                ];
                let data = format!("dumpFile|{kind}|{uid}");
                let token = crate::hash::hmac_sha3_256(
                    &format!(
                        "{}resourceStorageDumpFile",
                        fal.configuration.encryption_key
                    ),
                    &data,
                );
                let mut query: Vec<String> = parameters
                    .iter()
                    .map(|(name, value)| {
                        format!(
                            "{name}={}",
                            String::from_utf8_lossy(&typo3_php::string::rawurlencode(
                                value.as_bytes()
                            ))
                        )
                    })
                    .collect();
                query.push(format!("token={token}"));
                public_url = Some(format!("{}?{}", request.entry_script_url, query.join("&")));
            }
        }
        if let Some(add_cache_tag) = &fal.add_cache_tag
            && fal.configuration.auto_tagging
        {
            let file = match resource {
                UrlResource::File(file) => Some((*file).clone()),
                UrlResource::Processed(file) => Some(file.original_file()),
                UrlResource::Folder(_) => None,
            };
            if let Some(file) = file {
                add_cache_tag(&format!("sys_file_{}", file.uid()));
                if let Some(uid) = file.metadata(fal)?.get(&values::key("uid")) {
                    add_cache_tag(&format!("sys_file_metadata_{}", values::string(uid)));
                }
            }
        }
        Ok(public_url)
    }

    /// `processFile()`.
    pub fn process_file(
        &self,
        fal: &Fal,
        file: &Rc<File>,
        task_type: &str,
        configuration: &Array,
    ) -> Result<Rc<ProcessedFile>, Error> {
        if !Rc::ptr_eq(&file.storage(), &self.rc()) {
            return Err(Error::exception(
                class::INVALID_ARGUMENT,
                1353401835,
                "Cannot process files of foreign storage",
            ));
        }
        crate::processing::process_file(fal, file, task_type, configuration)
    }

    pub fn file_for_local_processing(
        &self,
        fal: &Fal,
        file: &AnyFile,
        writable: bool,
    ) -> Result<String, Error> {
        self.driver()
            .file_for_local_processing(fal, &file.identifier(), writable)
    }

    /// `getFile()`: the file, marked as missing if the driver does not find it.
    pub fn get_file(&self, fal: &Fal, identifier: &str) -> Result<Option<AnyFile>, Error> {
        let file = self.file_by_identifier(fal, identifier)?;
        if let Some(AnyFile::File(file)) = &file
            && !self.driver().file_exists(fal, identifier)?
        {
            file.set_missing(fal, true)?;
        }
        Ok(file)
    }

    /// `getFileByIdentifier()`: indexes unknown files.
    pub fn file_by_identifier(
        &self,
        fal: &Fal,
        identifier: &str,
    ) -> Result<Option<AnyFile>, Error> {
        if !self.is_within_processing_folder(fal, identifier)? {
            let row = index::file_index_repository::find_one_by_storage_and_identifier(
                fal, self, identifier,
            )?;
            return match row {
                None => Ok(Some(AnyFile::File(index::indexer::create_index_entry(
                    fal,
                    &self.rc(),
                    identifier,
                )?))),
                Some(row) => Ok(Some(AnyFile::File(factory::get_file_object(
                    fal,
                    int_at(&row, "uid"),
                    Some(row),
                )?))),
            };
        }
        Ok(
            crate::processing::repository::find_by_storage_and_identifier(
                fal,
                &self.rc(),
                identifier,
            )?
            .map(AnyFile::Processed),
        )
    }

    pub fn file_info(&self, fal: &Fal, file: &AnyFile) -> Result<Array, Error> {
        self.file_info_by_identifier(fal, &file.identifier(), &[])
    }

    pub fn file_info_by_identifier(
        &self,
        fal: &Fal,
        identifier: &str,
        properties: &[&str],
    ) -> Result<Array, Error> {
        self.driver()
            .file_info_by_identifier(fal, identifier, properties)
    }

    pub fn unset_file_and_folder_name_filters(&self) {
        self.filters.borrow_mut().clear();
    }

    pub fn reset_file_and_folder_name_filters_to_default(&self) {
        *self.filters.borrow_mut() = default_filters();
    }

    /// `getFileAndFolderNameFilters()`: the filters and the import/export filter.
    pub fn file_and_folder_name_filters(&self) -> Vec<NameFilter> {
        let mut filters = self.filters.borrow().clone();
        filters.push(NameFilter::ImportExport);
        filters
    }

    pub fn set_file_and_folder_name_filters(&self, filters: Vec<NameFilter>) {
        *self.filters.borrow_mut() = filters;
    }

    pub fn add_file_and_folder_name_filter(&self, filter: NameFilter) {
        self.filters.borrow_mut().push(filter);
    }

    pub fn folder_identifier_from_file_identifier(
        &self,
        identifier: &str,
    ) -> Result<String, Error> {
        self.driver()
            .parent_folder_identifier_of_identifier(identifier)
    }

    pub fn file_in_folder(
        &self,
        fal: &Fal,
        name: &str,
        folder: &Folder,
    ) -> Result<Option<AnyFile>, Error> {
        let identifier = self.driver().file_in_folder(name, folder.identifier())?;
        self.file_by_identifier(fal, &identifier)
    }

    /// `getFilesInFolder()`: files by name (duplicates get a "z" appended to the key).
    #[allow(clippy::too_many_arguments)]
    pub fn files_in_folder(
        &self,
        fal: &Fal,
        folder: &Folder,
        start: i64,
        count: i64,
        use_filters: bool,
        recursive: bool,
        sort: &str,
        sort_rev: bool,
    ) -> Result<IndexMap<String, Rc<File>>, Error> {
        self.assure_folder_read_permission(fal, Some(folder))?;
        let rows = index::file_index_repository::find_by_folder(fal, folder)?;
        let filters = if use_filters {
            self.file_and_folder_name_filters()
        } else {
            Vec::new()
        };
        let identifiers = self.driver().files_in_folder(
            fal,
            folder.identifier(),
            start,
            count,
            recursive,
            &filters,
            sort,
            sort_rev,
        )?;
        let mut items: IndexMap<String, Rc<File>> = IndexMap::new();
        for identifier in identifiers {
            let file = match rows
                .iter()
                .find(|(row_identifier, _)| *row_identifier == identifier)
            {
                Some((_, row)) => Some(AnyFile::File(factory::get_file_object(
                    fal,
                    int_at(row, "uid"),
                    Some(row.clone()),
                )?)),
                None => self.file_by_identifier(fal, &identifier)?,
            };
            let Some(AnyFile::File(file)) = file else {
                continue;
            };
            let mut key = file.name();
            while items.contains_key(&key) {
                key.push('z');
            }
            items.insert(key, file);
        }
        Ok(items)
    }

    pub fn file_identifiers_in_folder(
        &self,
        fal: &Fal,
        folder_identifier: &str,
        use_filters: bool,
        recursive: bool,
    ) -> Result<Vec<String>, Error> {
        let filters = if use_filters {
            self.file_and_folder_name_filters()
        } else {
            Vec::new()
        };
        self.driver()
            .files_in_folder(fal, folder_identifier, 0, 0, recursive, &filters, "", false)
    }

    pub fn count_files_in_folder(
        &self,
        fal: &Fal,
        folder: &Folder,
        use_filters: bool,
        recursive: bool,
    ) -> Result<i64, Error> {
        self.assure_folder_read_permission(fal, Some(folder))?;
        let filters = if use_filters {
            self.file_and_folder_name_filters()
        } else {
            Vec::new()
        };
        self.driver()
            .count_files_in_folder(fal, folder.identifier(), recursive, &filters)
    }

    pub fn folder_identifiers_in_folder(
        &self,
        fal: &Fal,
        folder_identifier: &str,
        use_filters: bool,
        recursive: bool,
    ) -> Result<Vec<String>, Error> {
        let filters = if use_filters {
            self.file_and_folder_name_filters()
        } else {
            Vec::new()
        };
        self.driver().folders_in_folder(
            fal,
            folder_identifier,
            0,
            0,
            recursive,
            &filters,
            "",
            false,
        )
    }

    pub fn has_file(&self, fal: &Fal, identifier: &str) -> Result<bool, Error> {
        if !self.is_within_processing_folder(fal, identifier)? {
            self.assure_folder_read_permission(fal, None)?;
        }
        self.driver().file_exists(fal, identifier)
    }

    /// `getProcessingFolders()`: the processing folder and the folders of other storages that
    /// process into this storage.
    pub fn processing_folders(&self, fal: &Fal) -> Result<Vec<Folder>, Error> {
        if let Some(folders) = self.processing_folders.borrow().as_ref() {
            return Ok(folders.clone());
        }
        *self.processing_folders.borrow_mut() = Some(Vec::new());
        let own = match self.processing_folder(fal, None) {
            Ok(folder) => folder,
            Err(error) => {
                *self.processing_folders.borrow_mut() = None;
                return Err(error);
            }
        };
        let mut folders = vec![own.clone()];
        for storage in storage_repository::find_all(fal)? {
            let processing = string_at(&storage.storage_record(), "processingfolder");
            let parts = typo3_core::php::trim_explode(":", &processing, false);
            let (storage_uid, folder_identifier) =
                (parts.first().copied().unwrap_or(""), parts.get(1).copied());
            let Some(folder_identifier) =
                folder_identifier.filter(|identifier| !identifier.is_empty() && *identifier != "0")
            else {
                continue;
            };
            if values::int(&Value::from(storage_uid)) != self.uid() {
                continue;
            }
            let potential = self.create_folder_object(folder_identifier, folder_identifier);
            if potential.identifier() != own.identifier() {
                folders.push(potential);
            }
        }
        *self.processing_folders.borrow_mut() = Some(folders.clone());
        Ok(folders)
    }

    pub fn is_processing_folder(&self, fal: &Fal, folder: &Folder) -> Result<bool, Error> {
        Ok(self
            .processing_folders(fal)?
            .iter()
            .any(|processing| processing.combined_identifier() == folder.combined_identifier()))
    }

    pub fn has_file_in_folder(
        &self,
        fal: &Fal,
        name: &str,
        folder: &Folder,
    ) -> Result<bool, Error> {
        self.assure_folder_read_permission(fal, Some(folder))?;
        self.driver()
            .file_exists_in_folder(fal, name, folder.identifier())
    }

    pub fn file_contents(&self, fal: &Fal, file: &AnyFile) -> Result<Vec<u8>, Error> {
        self.assure_file_read_permission(fal, file)?;
        self.driver().file_contents(fal, &file.identifier())
    }

    /// The headers and the file of `streamFile()`: `Content-Disposition`, `Content-Type`,
    /// `Content-Length`, `Last-Modified`.
    pub fn stream_file(
        &self,
        fal: &Fal,
        file: &AnyFile,
        as_download: bool,
        alternative_filename: Option<&str>,
        override_mime_type: Option<&str>,
    ) -> Result<(Vec<(String, String)>, String), Error> {
        self.assure_file_read_permission(fal, file)?;
        let driver = self.driver();
        let info = driver.file_info_by_identifier(
            fal,
            &file.identifier(),
            &["name", "mimetype", "mtime", "size"],
        )?;
        let download_name =
            alternative_filename.map_or_else(|| string_at(&info, "name"), str::to_string);
        let mime_type =
            override_mime_type.map_or_else(|| string_at(&info, "mimetype"), str::to_string);
        let disposition = if as_download { "attachment" } else { "inline" };
        let path = driver.file_for_local_processing(fal, &file.identifier(), false)?;
        Ok((
            vec![
                (
                    "Content-Disposition".into(),
                    format!("{disposition}; filename=\"{download_name}\""),
                ),
                ("Content-Type".into(), mime_type),
                ("Content-Length".into(), string_at(&info, "size")),
                (
                    "Last-Modified".into(),
                    format!("{} GMT", crate::hash::gmdate_rfc(int_at(&info, "mtime"))),
                ),
            ],
            path,
        ))
    }

    pub fn set_file_contents(
        &self,
        fal: &Fal,
        file: &AnyFile,
        contents: &[u8],
    ) -> Result<i64, Error> {
        self.assure_file_write_permissions(fal, file)?;
        self.dispatch(fal, || BeforeFileContentsSetEvent {
            file: file.clone(),
            content: contents.to_vec(),
        })?;
        if self.listeners.get() {
            events::check_contents(fal, file, contents)?;
        }
        let result = self
            .driver()
            .set_file_contents(fal, &file.identifier(), contents)?;
        if let AnyFile::File(file) = file {
            index::indexer::update_index_entry(fal, &self.rc(), file, false)?;
        }
        if self.listeners.get() {
            events::after_file_contents_set(fal, file, contents)?;
        }
        Ok(result)
    }

    pub fn create_file(
        &self,
        fal: &Fal,
        file_name: &str,
        target_folder: &Folder,
    ) -> Result<Option<AnyFile>, Error> {
        self.assure_file_add_permissions(fal, target_folder, file_name)?;
        self.dispatch(fal, || BeforeFileCreatedEvent {
            file_name: file_name.to_string(),
            folder: target_folder.clone(),
        })?;
        let identifier = self
            .driver()
            .create_file(fal, file_name, target_folder.identifier())?;
        self.file_by_identifier(fal, &identifier)
    }

    pub fn delete_file(&self, fal: &Fal, file: &AnyFile) -> Result<bool, Error> {
        self.assure_file_delete_permissions(fal, file)?;
        self.dispatch(fal, || BeforeFileDeletedEvent { file: file.clone() })?;
        let mut deleted = true;
        let driver = self.driver();
        if driver.file_exists(fal, &file.identifier())? {
            let current = self.evaluate_permissions.get();
            self.evaluate_permissions.set(false);
            let outcome = (|| -> Result<bool, Error> {
                match self.nearest_recycler_folder(fal, Recyclable::File(file))? {
                    None => driver.delete_file(fal, &file.identifier()),
                    Some(recycler) => {
                        self.move_file(fal, file, &recycler, None, DuplicationBehavior::Rename)?;
                        deleted = false;
                        Ok(true)
                    }
                }
            })();
            self.evaluate_permissions.set(current);
            if !outcome? {
                return Err(Error::exception(
                    class::FILE_OPERATION_ERROR,
                    1329831691,
                    format!("Deleting the file \"{}' failed.", file.identifier()),
                ));
            }
        }
        if deleted {
            file.set_deleted();
        }
        if self.listeners.get() {
            events::after_file_deleted(fal, file)?;
        }
        Ok(true)
    }

    pub fn copy_file(
        &self,
        fal: &Fal,
        file: &AnyFile,
        target_folder: &Folder,
        target_file_name: Option<&str>,
        conflict_mode: DuplicationBehavior,
    ) -> Result<Rc<File>, Error> {
        let target_file_name = target_file_name.map_or_else(|| file.name(), str::to_string);
        let driver = self.driver();
        let mut sanitized = driver.sanitize_file_name(fal, &target_file_name)?;
        self.assure_file_copy_permissions(fal, file, target_folder, &sanitized)?;
        self.dispatch(fal, || BeforeFileCopiedEvent {
            file: file.clone(),
            folder: target_folder.clone(),
        })?;
        if conflict_mode == DuplicationBehavior::Cancel
            && target_folder.has_file(fal, &sanitized)?
        {
            return Err(Error::exception(
                class::EXISTING_TARGET_FILE_NAME,
                1320291064,
                "The target file already exists.",
            ));
        }
        if conflict_mode == DuplicationBehavior::Rename
            && target_folder.has_file(fal, &sanitized)?
        {
            sanitized = self.unique_name(fal, target_folder, &sanitized, false)?;
        }
        let source_storage = file.storage();
        let new_identifier = if Rc::ptr_eq(&source_storage, &self.rc()) {
            driver.copy_file_within_storage(
                fal,
                &file.identifier(),
                target_folder.identifier(),
                &sanitized,
            )?
        } else {
            let temporary = file.for_local_processing(fal, true)?;
            driver.add_file(
                fal,
                &temporary,
                target_folder.identifier(),
                &sanitized,
                true,
            )?
        };
        let new_file = self
            .file_by_identifier(fal, &new_identifier)?
            .and_then(AnyFile::into_file)
            .ok_or_else(|| {
                Error::exception(
                    class::RUNTIME,
                    0,
                    format!("No file object for {new_identifier}"),
                )
            })?;
        if let AnyFile::File(source) = file {
            let metadata = values::without(
                &source.metadata(fal)?,
                &[
                    "sys_language_uid",
                    "l10n_parent",
                    "t3ver_oid",
                    "t3ver_wsid",
                    "t3ver_state",
                    "t3ver_stage",
                ],
            );
            let target_metadata = new_file.metadata(fal)?;
            let mut replaced = metadata;
            for (key, value) in target_metadata.iter() {
                replaced.insert(key.clone(), value.clone());
            }
            new_file.metadata_add(replaced);
            new_file.metadata_save(fal)?;
            index::metadata_repository::copy_translations(fal, source.uid(), new_file.uid())?;
        }
        Ok(new_file)
    }

    pub fn move_file(
        &self,
        fal: &Fal,
        file: &AnyFile,
        target_folder: &Folder,
        target_file_name: Option<&str>,
        conflict_mode: DuplicationBehavior,
    ) -> Result<AnyFile, Error> {
        let target_file_name = target_file_name.map_or_else(|| file.name(), str::to_string);
        let original_folder = file.parent_folder(fal)?;
        let driver = self.driver();
        let mut sanitized = driver.sanitize_file_name(fal, &target_file_name)?;
        self.assure_file_move_permissions(fal, file, target_folder, &sanitized)?;
        if target_folder.has_file(fal, &sanitized)? {
            if conflict_mode == DuplicationBehavior::Rename {
                sanitized = self.unique_name(fal, target_folder, &sanitized, false)?;
            } else if conflict_mode == DuplicationBehavior::Cancel {
                return Err(Error::exception(
                    class::EXISTING_TARGET_FILE_NAME,
                    1329850997,
                    "The target file already exists",
                ));
            }
        }
        self.dispatch(fal, || BeforeFileMovedEvent {
            file: file.clone(),
            folder: target_folder.clone(),
            target_file_name: sanitized.clone(),
        })?;
        let source_storage = file.storage();
        let outcome = (|| -> Result<(), Error> {
            if Rc::ptr_eq(&source_storage, &self.rc()) {
                let new_identifier = driver.move_file_within_storage(
                    fal,
                    &file.identifier(),
                    target_folder.identifier(),
                    &sanitized,
                )?;
                file.update_properties(
                    fal,
                    &values::array([("identifier", Value::from(new_identifier.as_str()))]),
                )?;
            } else {
                let temporary = file.for_local_processing(fal, true)?;
                let new_identifier = driver.add_file(
                    fal,
                    &temporary,
                    target_folder.identifier(),
                    &sanitized,
                    true,
                )?;
                let current = source_storage.evaluate_permissions.get();
                source_storage.evaluate_permissions.set(false);
                let recycled = (|| -> Result<(), Error> {
                    match source_storage.nearest_recycler_folder(fal, Recyclable::File(file))? {
                        None => {
                            source_storage
                                .driver()
                                .delete_file(fal, &file.identifier())?;
                        }
                        Some(recycler) => {
                            source_storage.move_file(
                                fal,
                                file,
                                &recycler,
                                None,
                                DuplicationBehavior::Rename,
                            )?;
                        }
                    }
                    Ok(())
                })();
                source_storage.evaluate_permissions.set(current);
                recycled?;
                if let AnyFile::File(_) = file {
                    file.update_properties(
                        fal,
                        &values::array([
                            ("storage", Value::Int(self.uid())),
                            ("identifier", Value::from(new_identifier.as_str())),
                        ]),
                    )?;
                }
            }
            if let AnyFile::File(file) = file {
                index::indexer::update_index_entry(fal, &self.rc(), file, true)?;
            }
            Ok(())
        })();
        match outcome {
            Ok(()) => {}
            // `catch (\TYPO3\CMS\Core\Exception $e) { echo $e->getMessage(); }`
            Err(error) if error.is(class::CORE) => {
                return Err(Error::unsupported(format!(
                    "moving a file after the error \"{}\" (upstream echoes it)",
                    error.message()
                )));
            }
            Err(error) => return Err(error),
        }
        if self.listeners.get() {
            events::after_file_moved(fal, file, &original_folder)?;
        }
        Ok(file.clone())
    }

    pub fn rename_file(
        &self,
        fal: &Fal,
        file: &AnyFile,
        target_file_name: &str,
        conflict_mode: DuplicationBehavior,
    ) -> Result<AnyFile, Error> {
        let mut sanitized = self.driver().sanitize_file_name(fal, target_file_name)?;
        if file.name() == sanitized {
            return Ok(file.clone());
        }
        if pathinfo(&sanitized)
            .extension
            .unwrap_or_default()
            .is_empty()
        {
            sanitized = format!("{sanitized}.{}", file.extension());
        }
        self.assure_file_rename_permissions(fal, file, &sanitized)?;
        self.assure_resource_consistency(fal, Consistency::File(file), &sanitized)?;
        self.handle_rename_file(fal, file, &sanitized, conflict_mode)
    }

    fn handle_rename_file(
        &self,
        fal: &Fal,
        file: &AnyFile,
        target_file_name: &str,
        conflict_mode: DuplicationBehavior,
    ) -> Result<AnyFile, Error> {
        if file.name() == target_file_name {
            return Ok(file.clone());
        }
        self.dispatch(fal, || BeforeFileRenamedEvent {
            file: file.clone(),
            target_file_name: target_file_name.to_string(),
        })?;
        let mut file = file.clone();
        let renamed = (|| -> Result<(), Error> {
            let new_identifier =
                self.driver()
                    .rename_file(fal, &file.identifier(), target_file_name)?;
            if let AnyFile::File(original) = &file {
                file.update_properties(
                    fal,
                    &values::array([("identifier", Value::from(new_identifier.as_str()))]),
                )?;
                index::indexer::update_index_entry(fal, &self.rc(), original, true)?;
            }
            Ok(())
        })();
        match renamed {
            Ok(()) => {}
            Err(error) if error.is(class::EXISTING_TARGET_FILE_NAME) => match conflict_mode {
                DuplicationBehavior::Rename => {
                    let parent = file.parent_folder(fal)?;
                    let new_name = self.unique_name(fal, &parent, target_file_name, false)?;
                    file = self.rename_file(fal, &file, &new_name, DuplicationBehavior::Rename)?;
                }
                DuplicationBehavior::Cancel => return Err(error),
                DuplicationBehavior::Replace => {
                    let combined = file.combined_identifier();
                    let source_identifier = format!(
                        "{}{target_file_name}",
                        &combined[..combined.rfind('/').map_or(0, |p| p + 1)]
                    );
                    let source =
                        factory::get_file_object_from_combined_identifier(fal, &source_identifier)?
                            .ok_or_else(|| {
                                Error::exception(class::RUNTIME, 0, "No file to replace")
                            })?;
                    let public_url = file.public_url(fal)?.unwrap_or_default();
                    file = self.replace_file(
                        fal,
                        &source,
                        &format!("{}/{public_url}", fal.public_path()),
                    )?;
                }
            },
            Err(error) if error.is(class::RUNTIME) => {}
            Err(error) => return Err(error),
        }
        if self.listeners.get() {
            events::after_file_renamed(fal, &file);
        }
        Ok(file)
    }

    pub fn replace_file(
        &self,
        fal: &Fal,
        file: &AnyFile,
        local_file_path: &str,
    ) -> Result<AnyFile, Error> {
        self.assure_file_replace_permissions(fal, file)?;
        self.assure_resource_consistency(fal, Consistency::Path(local_file_path), &file.name())?;
        self.handle_replace_file(fal, file, local_file_path)
    }

    fn handle_replace_file(
        &self,
        fal: &Fal,
        file: &AnyFile,
        local_file_path: &str,
    ) -> Result<AnyFile, Error> {
        if !fal.fs().file_exists(local_file_path) {
            return Err(Error::exception(
                class::INVALID_ARGUMENT,
                1325842622,
                format!("File \"{local_file_path}\" does not exist."),
            ));
        }
        if self.listeners.get() {
            events::before_file_replaced(fal, local_file_path)?;
        }
        self.dispatch(fal, || BeforeFileReplacedEvent {
            file: file.clone(),
            local_file_path: local_file_path.to_string(),
        })?;
        self.driver()
            .replace_file(fal, &file.identifier(), local_file_path)?;
        if let AnyFile::File(original) = file {
            index::indexer::update_index_entry(fal, &self.rc(), original, false)?;
        }
        if self.listeners.get() {
            events::after_file_replaced(fal, file)?;
        }
        Ok(file.clone())
    }

    /// `addUploadedFile()`.
    pub fn add_uploaded_file(
        &self,
        fal: &Fal,
        upload: &UploadedFile,
        target_folder: Option<&Folder>,
        target_file_name: Option<&str>,
        conflict_mode: DuplicationBehavior,
    ) -> Result<AnyFile, Error> {
        let size = upload.size;
        let local_file_path = upload.temporary_path.clone();
        let target_file_name = self.uploaded_target_file_name(fal, upload, target_file_name)?;
        let target_folder = match target_folder {
            Some(folder) => folder.clone(),
            None => self.default_folder(fal)?,
        };
        self.assure_file_upload_permissions(fal, upload, &target_folder, &target_file_name, size)?;
        if self.has_file_in_folder(fal, &target_file_name, &target_folder)?
            && conflict_mode == DuplicationBehavior::Replace
        {
            let file = self
                .file_in_folder(fal, &target_file_name, &target_folder)?
                .ok_or_else(|| Error::exception(class::RUNTIME, 0, "No file to replace"))?;
            return self.replace_file(fal, &file, &local_file_path);
        }
        Ok(AnyFile::File(self.add_file(
            fal,
            &local_file_path,
            &target_folder,
            &target_file_name,
            conflict_mode,
            true,
        )?))
    }

    /// `replaceAndRenameUploadedFile()`.
    pub fn replace_and_rename_uploaded_file(
        &self,
        fal: &Fal,
        upload: &UploadedFile,
        target_file: &AnyFile,
        target_file_name: Option<&str>,
    ) -> Result<AnyFile, Error> {
        let local_file_path = upload.temporary_path.clone();
        let target_file_name = self.uploaded_target_file_name(fal, upload, target_file_name)?;
        let target_folder = target_file.parent_folder(fal)?;
        self.assure_file_upload_permissions(
            fal,
            upload,
            &target_folder,
            &target_file_name,
            upload.size,
        )?;
        self.assure_file_replace_permissions(fal, target_file)?;
        self.assure_file_rename_permissions(fal, target_file, &target_file_name)?;
        self.assure_resource_consistency(
            fal,
            Consistency::Path(&local_file_path),
            &target_file_name,
        )?;
        let result = self.handle_replace_file(fal, target_file, &local_file_path)?;
        self.handle_rename_file(fal, &result, &target_file_name, DuplicationBehavior::Rename)
    }

    /// `getUploadedTargetFileName()`.
    pub fn uploaded_target_file_name(
        &self,
        fal: &Fal,
        upload: &UploadedFile,
        target_file_name: Option<&str>,
    ) -> Result<String, Error> {
        let name = match target_file_name {
            Some(name) => name.to_string(),
            None if upload.is_array => typo3_php::normalizer::normalize(&upload.client_filename),
            None => upload.client_filename.clone(),
        };
        self.driver().sanitize_file_name(fal, &name)
    }

    /// `getAllFileObjectsInFolder()`: all files below the folder by identifier.
    fn all_file_objects_in_folder(
        &self,
        fal: &Fal,
        folder: &Folder,
    ) -> Result<IndexMap<String, Rc<File>>, Error> {
        let mut files = IndexMap::new();
        let mut queue = vec![folder.clone()];
        while !queue.is_empty() {
            let folder = queue.remove(0);
            for subfolder in folder
                .subfolders(
                    fal,
                    0,
                    0,
                    crate::folder::FilterMode::UseOwnAndStorageFilters,
                    false,
                )?
                .into_values()
            {
                queue.push(subfolder);
            }
            for file in folder
                .files(
                    fal,
                    0,
                    0,
                    crate::folder::FilterMode::UseOwnAndStorageFilters,
                    false,
                    "",
                    false,
                )?
                .into_values()
            {
                files.insert(file.identifier(), file);
            }
        }
        Ok(files)
    }

    pub fn move_folder(
        &self,
        fal: &Fal,
        folder: &Folder,
        target_parent: &Folder,
        new_name: Option<&str>,
        _conflict_mode: DuplicationBehavior,
    ) -> Result<Folder, Error> {
        self.assure_folder_move_permissions(fal, folder, target_parent)?;
        let source_storage = folder.storage();
        let driver = self.driver();
        let name = new_name
            .filter(|name| !name.is_empty())
            .map_or_else(|| folder.name().to_string(), str::to_string);
        let sanitized = driver.sanitize_file_name(fal, &name)?;
        let files = self.all_file_objects_in_folder(fal, folder)?;
        if self.listeners.get() {
            events::before_folder_moved(fal, files.iter().map(|(_, file)| file.uid()));
        }
        self.dispatch(fal, || BeforeFolderMovedEvent {
            folder: folder.clone(),
            target_parent_folder: target_parent.clone(),
            target_folder_name: sanitized.clone(),
        })?;
        let mappings = if Rc::ptr_eq(&source_storage, &self.rc()) {
            if self.is_within_folder(
                fal,
                folder,
                target_parent.identifier(),
                &target_parent.storage(),
            )? {
                return Err(Error::exception(
                    class::INVALID_TARGET_FOLDER,
                    1422723050,
                    format!(
                        "Cannot move folder \"{}\" into target folder \"{}\", because the target folder is already within the folder to be moved!",
                        folder.name(),
                        target_parent.name()
                    ),
                ));
            }
            driver.move_folder_within_storage(
                fal,
                folder.identifier(),
                target_parent.identifier(),
                &sanitized,
            )?
        } else {
            return Err(Error::exception(
                class::NOT_IMPLEMENTED_METHOD,
                1476046361,
                "Not yet implemented",
            ));
        };
        let lookup = |identifier: &str| {
            mappings
                .iter()
                .find(|(old, _)| old == identifier)
                .map(|(_, new)| new.clone())
        };
        for (old_identifier, file) in &files {
            let new_identifier = lookup(old_identifier).unwrap_or_default();
            AnyFile::File(file.clone()).update_properties(
                fal,
                &values::array([
                    ("storage", Value::Int(self.uid())),
                    ("identifier", Value::from(new_identifier.as_str())),
                ]),
            )?;
            index::indexer::update_index_entry(fal, &self.rc(), file, false)?;
        }
        self.get_folder(fal, &lookup(folder.identifier()).unwrap_or_default(), false)
    }

    pub fn copy_folder(
        &self,
        fal: &Fal,
        folder: &Folder,
        target_parent: &Folder,
        new_name: Option<&str>,
        conflict_mode: DuplicationBehavior,
    ) -> Result<Folder, Error> {
        self.assure_folder_copy_permissions(fal, folder, target_parent)?;
        if Rc::ptr_eq(&folder.storage(), &self.rc())
            && self.is_within_folder(
                fal,
                folder,
                target_parent.identifier(),
                &target_parent.storage(),
            )?
        {
            return Err(Error::exception(
                class::INVALID_TARGET_FOLDER,
                1792390364,
                format!(
                    "Cannot copy folder \"{}\" into target folder \"{}\", because the target folder is the folder itself or within it!",
                    folder.identifier(),
                    target_parent.identifier()
                ),
            ));
        }
        let driver = self.driver();
        let name = new_name
            .filter(|name| !name.is_empty())
            .map_or_else(|| folder.name().to_string(), str::to_string);
        let mut sanitized = driver.sanitize_file_name(fal, &name)?;
        self.dispatch(fal, || BeforeFolderCopiedEvent {
            folder: folder.clone(),
            target_parent_folder: target_parent.clone(),
            target_folder_name: sanitized.clone(),
        })?;
        let exists = |name: &str| -> Result<bool, Error> {
            Ok(target_parent.has_folder(fal, name)? || target_parent.has_file(fal, name)?)
        };
        if conflict_mode == DuplicationBehavior::Cancel && exists(&sanitized)? {
            return Err(Error::exception(
                class::INVALID_TARGET_FOLDER,
                1422723059,
                format!(
                    "Cannot copy folder \"{sanitized}\" into target folder \"{}\", because there is already a folder or file with that name in the target folder!",
                    target_parent.identifier()
                ),
            ));
        }
        if conflict_mode == DuplicationBehavior::Rename && exists(&sanitized)? {
            sanitized = self.unique_name(fal, target_parent, &sanitized, false)?;
        }
        if !Rc::ptr_eq(&folder.storage(), &self.rc()) {
            return Err(Error::exception(
                class::NOT_IMPLEMENTED_METHOD,
                1476046386,
                "Not yet implemented.",
            ));
        }
        driver.copy_folder_within_storage(
            fal,
            folder.identifier(),
            target_parent.identifier(),
            &sanitized,
        )?;
        let subfolder = target_parent.subfolder(fal, &sanitized)?;
        self.get_folder(fal, subfolder.identifier(), false)
    }

    pub fn rename_folder(
        &self,
        fal: &Fal,
        folder: &Folder,
        new_name: &str,
    ) -> Result<Folder, Error> {
        if !self.check_folder_action_permission(fal, "rename", Some(folder))? {
            return Err(Error::exception(
                class::INSUFFICIENT_USER_PERMISSIONS,
                1357811441,
                format!(
                    "You are not allowed to rename the folder \"{}'",
                    folder.identifier()
                ),
            ));
        }
        let driver = self.driver();
        let sanitized = driver.sanitize_file_name(fal, new_name)?;
        if driver.folder_exists_in_folder(fal, &sanitized, folder.identifier())? {
            return Err(Error::exception(
                class::INVALID_ARGUMENT,
                1325418870,
                format!(
                    "The folder {sanitized} already exists in folder {}",
                    folder.identifier()
                ),
            ));
        }
        self.dispatch(fal, || BeforeFolderRenamedEvent {
            folder: folder.clone(),
            target_name: sanitized.clone(),
        })?;
        let files = self.all_file_objects_in_folder(fal, folder)?;
        let mappings = driver.rename_folder(fal, folder.identifier(), &sanitized)?;
        let lookup = |identifier: &str| {
            mappings
                .iter()
                .find(|(old, _)| old == identifier)
                .map(|(_, new)| new.clone())
        };
        for (old_identifier, file) in &files {
            let new_identifier = lookup(old_identifier).unwrap_or_default();
            AnyFile::File(file.clone()).update_properties(
                fal,
                &values::array([("identifier", Value::from(new_identifier.as_str()))]),
            )?;
            index::indexer::update_index_entry(fal, &self.rc(), file, false)?;
        }
        let renamed =
            self.get_folder(fal, &lookup(folder.identifier()).unwrap_or_default(), false)?;
        if self.listeners.get() {
            events::after_folder_renamed(fal, &renamed, folder)?;
        }
        Ok(renamed)
    }

    pub fn delete_folder(
        &self,
        fal: &Fal,
        folder: &Folder,
        delete_recursively: bool,
    ) -> Result<bool, Error> {
        let driver = self.driver();
        let is_empty = driver.is_folder_empty(fal, folder.identifier())?;
        self.assure_folder_delete_permission(fal, folder, delete_recursively && !is_empty)?;
        if !is_empty && !delete_recursively {
            return Err(Error::exception(
                class::RUNTIME,
                1325952534,
                format!(
                    "Could not delete folder \"{}\" because it is not empty.",
                    folder.identifier()
                ),
            ));
        }
        self.dispatch(fal, || BeforeFolderDeletedEvent {
            folder: folder.clone(),
        })?;
        let current = self.evaluate_permissions.get();
        self.evaluate_permissions.set(false);
        let recycler = self.nearest_recycler_folder(fal, Recyclable::Folder(folder));
        let recycler = match recycler {
            Ok(recycler) => recycler,
            Err(error) => {
                self.evaluate_permissions.set(current);
                return Err(error);
            }
        };
        match recycler {
            Some(recycler) => {
                let moved = folder.move_to(fal, &recycler, None, DuplicationBehavior::Rename);
                self.evaluate_permissions.set(current);
                moved?;
                Ok(true)
            }
            None => {
                self.evaluate_permissions.set(current);
                for file in self
                    .files_in_folder(fal, folder, 0, 0, false, delete_recursively, "", false)?
                    .into_values()
                {
                    self.delete_file(fal, &AnyFile::File(file))?;
                }
                driver.delete_folder(fal, folder.identifier(), delete_recursively)
            }
        }
    }

    pub fn folder_in_folder(
        &self,
        fal: &Fal,
        name: &str,
        parent: &Folder,
        return_inaccessible: bool,
    ) -> Result<Folder, Error> {
        let identifier = self.driver().folder_in_folder(name, parent.identifier())?;
        self.get_folder(fal, &identifier, return_inaccessible)
    }

    /// `getFoldersInFolder()`: subfolders (inaccessible ones as such) without processing folders.
    #[allow(clippy::too_many_arguments)]
    pub fn folders_in_folder(
        &self,
        fal: &Fal,
        folder: &Folder,
        start: i64,
        count: i64,
        use_filters: bool,
        recursive: bool,
        sort: &str,
        sort_rev: bool,
    ) -> Result<IndexMap<String, Folder>, Error> {
        if !self.is_online(fal) {
            return Ok(IndexMap::new());
        }
        let filters = if use_filters {
            self.file_and_folder_name_filters()
        } else {
            Vec::new()
        };
        let mut identifiers = self.driver().folders_in_folder(
            fal,
            folder.identifier(),
            start,
            count,
            recursive,
            &filters,
            sort,
            sort_rev,
        )?;
        for processing in self.processing_folders(fal)? {
            identifiers.retain(|identifier| identifier != processing.identifier());
        }
        let mut folders = IndexMap::new();
        for identifier in identifiers {
            let folder = self.get_folder(fal, &identifier, true)?;
            folders.insert(identifier, folder);
        }
        Ok(folders)
    }

    pub fn count_folders_in_folder(
        &self,
        fal: &Fal,
        folder: &Folder,
        use_filters: bool,
        recursive: bool,
    ) -> Result<i64, Error> {
        self.assure_folder_read_permission(fal, Some(folder))?;
        let filters = if use_filters {
            self.file_and_folder_name_filters()
        } else {
            Vec::new()
        };
        self.driver()
            .count_folders_in_folder(fal, folder.identifier(), recursive, &filters)
    }

    pub fn has_folder(&self, fal: &Fal, identifier: &str) -> Result<bool, Error> {
        self.assure_folder_read_permission(fal, None)?;
        self.driver().folder_exists(fal, identifier)
    }

    pub fn has_folder_in_folder(
        &self,
        fal: &Fal,
        name: &str,
        folder: &Folder,
    ) -> Result<bool, Error> {
        self.assure_folder_read_permission(fal, Some(folder))?;
        self.driver()
            .folder_exists_in_folder(fal, name, folder.identifier())
    }

    pub fn create_folder(
        &self,
        fal: &Fal,
        name: &str,
        parent: Option<&Folder>,
    ) -> Result<Folder, Error> {
        let driver = self.driver();
        let parent = match parent {
            None => self.root_level_folder(true),
            Some(parent) => {
                if !driver.folder_exists(fal, parent.identifier())? {
                    return Err(Error::exception(
                        class::INVALID_ARGUMENT,
                        1325689164,
                        format!("Parent folder \"{}\" does not exist.", parent.identifier()),
                    ));
                }
                parent.clone()
            }
        };
        if !self.check_folder_action_permission(fal, "add", Some(&parent))? {
            return Err(Error::exception(
                class::INSUFFICIENT_FOLDER_WRITE_PERMISSIONS,
                1323059807,
                format!(
                    "You are not allowed to create directories in the folder \"{}\"",
                    parent.identifier()
                ),
            ));
        }
        if driver.folder_exists_in_folder(fal, name, parent.identifier())? {
            return Err(Error::exception(
                class::EXISTING_TARGET_FOLDER,
                1423347324,
                format!("Folder \"{name}\" already exists."),
            ));
        }
        self.dispatch(fal, || BeforeFolderAddedEvent {
            parent_folder: parent.clone(),
            folder_name: name.to_string(),
        })?;
        let identifier = driver.create_folder(fal, name, parent.identifier(), true)?;
        self.get_folder(fal, &identifier, false)
    }

    pub fn folder_info(&self, fal: &Fal, folder: &Folder) -> Result<Array, Error> {
        self.driver()
            .folder_info_by_identifier(fal, folder.identifier())
    }

    pub fn default_folder(&self, fal: &Fal) -> Result<Folder, Error> {
        let identifier = self.driver().default_folder(fal)?;
        self.get_folder(fal, &identifier, false)
    }

    /// `getFolder()`: an inaccessible folder object instead of an exception if asked and the
    /// parent is readable.
    pub fn get_folder(
        &self,
        fal: &Fal,
        identifier: &str,
        return_inaccessible: bool,
    ) -> Result<Folder, Error> {
        let driver = self.driver();
        let data = driver.folder_info_by_identifier(fal, identifier)?;
        let folder =
            self.create_folder_object(&string_at(&data, "identifier"), &string_at(&data, "name"));
        match self.assure_folder_read_permission(fal, Some(&folder)) {
            Ok(()) => Ok(folder),
            Err(error) if error.is(class::INSUFFICIENT_FOLDER_ACCESS_PERMISSIONS) => {
                if return_inaccessible {
                    let parent = driver.parent_folder_identifier_of_identifier(identifier)?;
                    let (read, _) = driver.permissions(fal, &parent)?;
                    if read {
                        return Ok(Folder::inaccessible(
                            self.rc(),
                            &string_at(&data, "identifier"),
                            &string_at(&data, "name"),
                        ));
                    }
                }
                Err(error)
            }
            Err(error) => Err(error),
        }
    }

    pub fn is_within_processing_folder(&self, fal: &Fal, identifier: &str) -> Result<bool, Error> {
        for processing in self.processing_folders(fal)? {
            if processing
                .storage()
                .driver()
                .is_within(processing.identifier(), identifier)?
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// `isWithinFolder()` for a resource of the given storage.
    pub fn is_within_folder(
        &self,
        _fal: &Fal,
        folder: &Folder,
        identifier: &str,
        resource_storage: &Rc<ResourceStorage>,
    ) -> Result<bool, Error> {
        if !Rc::ptr_eq(&folder.storage(), &self.rc()) {
            return Err(Error::exception(
                class::INVALID_ARGUMENT,
                1422709241,
                format!(
                    "Given folder \"{}\" is not part of this storage!",
                    folder.identifier()
                ),
            ));
        }
        if !Rc::ptr_eq(&folder.storage(), resource_storage) {
            return Ok(false);
        }
        self.driver().is_within(folder.identifier(), identifier)
    }

    pub fn root_level_folder(&self, respect_file_mounts: bool) -> Folder {
        if respect_file_mounts && let Some(mount) = self.file_mounts.borrow().values().next() {
            return mount.folder.clone();
        }
        self.create_folder_object(&self.driver().root_level_folder(), "")
    }

    /// `getUniqueName()`.
    pub fn unique_name(
        &self,
        fal: &Fal,
        folder: &Folder,
        file_name: &str,
        dont_check_for_unique: bool,
    ) -> Result<String, Error> {
        let driver = self.driver();
        let info = pathinfo(file_name);
        let taken = |name: &str| -> Result<bool, Error> {
            Ok(
                driver.file_exists_in_folder(fal, name, folder.identifier())?
                    || driver.folder_exists_in_folder(fal, name, folder.identifier())?,
            )
        };
        if dont_check_for_unique || !taken(&info.basename)? {
            return Ok(info.basename);
        }
        let body = strip_number_suffix(&info.filename);
        let extension = info
            .extension
            .filter(|extension| !extension.is_empty())
            .map_or_else(String::new, |extension| format!(".{extension}"));
        for number in 1..=99 {
            let candidate = format!("{body}_{number:02}{extension}");
            if !taken(&candidate)? {
                return Ok(candidate);
            }
        }
        let mut candidate = String::new();
        for _ in 0..=99 {
            candidate = format!(
                "{body}_{}{extension}",
                &crate::driver::local::md5_hex(fal.unique_id("").as_bytes())[..6]
            );
            if folder.has_file(fal, &candidate)? || folder.has_folder(fal, &candidate)? {
                continue;
            }
            return Ok(candidate);
        }
        Err(Error::exception(
            class::RUNTIME,
            1325194291,
            format!("Last possible name \"{candidate}\" is already taken."),
        ))
    }

    /// `getRole()`.
    pub fn role(&self, fal: &Fal, folder: &Folder) -> Result<String, Error> {
        let identifier = folder.identifier();
        let mut role = self
            .driver()
            .role(identifier)
            .unwrap_or_else(|| folder_role::DEFAULT.into());
        if let Some(mount) = self.file_mounts.borrow().get(identifier) {
            role = folder_role::MOUNT.into();
            if mount.read_only() {
                role = folder_role::READONLY_MOUNT.into();
            }
            if values::truthy_at(&mount.data, "user_mount") {
                role = folder_role::USER_MOUNT.into();
            }
        }
        if self.is_online(fal) && self.is_processing_folder(fal, folder)? {
            role = folder_role::PROCESSING.into();
        }
        Ok(role)
    }

    /// `getProcessingFolder()`: the processing folder, or the nested folder of a file in it.
    pub fn processing_folder(&self, fal: &Fal, file: Option<&Rc<File>>) -> Result<Folder, Error> {
        if let Some(file) = file
            && file.storage().uid() != self.uid()
        {
            return file.storage().processing_folder(fal, Some(file));
        }
        if self.processing_folder.borrow().is_none() {
            let folder = self.resolve_processing_folder(fal)?;
            *self.processing_folder.borrow_mut() = Some(folder);
        }
        let processing = self
            .processing_folder
            .borrow()
            .clone()
            .expect("processing folder");
        match file {
            Some(file) => self.nested_processing_folder(fal, file, processing),
            None => Ok(processing),
        }
    }

    fn resolve_processing_folder(&self, fal: &Fal) -> Result<Folder, Error> {
        let mut processing = DEFAULT_PROCESSING_FOLDER.to_string();
        if values::truthy_at(&self.record.borrow(), "processingfolder") {
            processing = string_at(&self.record.borrow(), "processingfolder");
        }
        let inaccessible =
            |storage: Rc<ResourceStorage>| Folder::inaccessible(storage, &processing, &processing);
        let result = (|| -> Result<Folder, Error> {
            if let Some((storage_uid, identifier)) = processing.split_once(':') {
                let storage =
                    storage_repository::find_by_uid(fal, values::int(&Value::from(storage_uid)))?
                        .ok_or_else(|| {
                        Error::unsupported("a processing folder in a storage that does not exist")
                    })?;
                if storage.has_folder(fal, identifier)? {
                    return storage.get_folder(fal, identifier, false);
                }
                let root = storage.root_level_folder(false);
                let current = storage.evaluate_permissions();
                storage.set_evaluate_permissions(false);
                let created =
                    storage.create_folder(fal, identifier.trim_start_matches('/'), Some(&root));
                let result = match created {
                    Err(error) if error.is(class::EXISTING_TARGET_FOLDER) => {
                        storage.get_folder(fal, identifier, false)
                    }
                    other => other,
                };
                storage.set_evaluate_permissions(current);
                return result;
            }
            let driver = self.driver();
            if !driver.folder_exists(fal, &processing)? {
                let root = self.root_level_folder(false);
                let current = self.evaluate_permissions.get();
                self.evaluate_permissions.set(false);
                let created = self.create_folder(fal, &processing, Some(&root));
                let result = match created {
                    Ok(folder) => Ok(folder),
                    Err(error) if error.is(class::EXISTING_TARGET_FOLDER) => {
                        let data = driver.folder_info_by_identifier(fal, &processing);
                        data.map(|data| {
                            self.create_folder_object(
                                &string_at(&data, "identifier"),
                                &string_at(&data, "name"),
                            )
                        })
                    }
                    Err(error) if error.is(class::INVALID_ARGUMENT) => Ok(inaccessible(self.rc())),
                    Err(error) => Err(error),
                };
                self.evaluate_permissions.set(current);
                return result;
            }
            let data = driver.folder_info_by_identifier(fal, &processing)?;
            Ok(self
                .create_folder_object(&string_at(&data, "identifier"), &string_at(&data, "name")))
        })();
        match result {
            Err(error)
                if error.is(class::INSUFFICIENT_FOLDER_WRITE_PERMISSIONS)
                    || error.is(class::RESOURCE_PERMISSIONS_UNAVAILABLE) =>
            {
                Ok(inaccessible(self.rc()))
            }
            other => other,
        }
    }

    /// `getNestedProcessingFolder()`.
    fn nested_processing_folder(
        &self,
        fal: &Fal,
        file: &Rc<File>,
        root: Folder,
    ) -> Result<Folder, Error> {
        let mut folder = root;
        for name in names_for_nested_processing_folder(&file.identifier(), PROCESSING_FOLDER_LEVELS)
        {
            match folder.subfolder(fal, &name) {
                Ok(subfolder) => folder = subfolder,
                Err(error) if error.is(class::FOLDER_DOES_NOT_EXIST) => {
                    let storage = folder.storage();
                    let current = storage.evaluate_permissions();
                    storage.set_evaluate_permissions(false);
                    let created = match folder.create_folder(fal, &name) {
                        Err(error) if error.is(class::EXISTING_TARGET_FOLDER) => {
                            folder.subfolder(fal, &name)
                        }
                        other => other,
                    };
                    storage.set_evaluate_permissions(current);
                    folder = created?;
                }
                Err(error) => return Err(error),
            }
        }
        Ok(folder)
    }

    pub fn driver_type(&self) -> String {
        string_at(&self.record.borrow(), "driver")
    }

    pub fn set_default(&self, is_default: bool) {
        self.is_default.set(is_default);
    }

    pub fn is_default(&self) -> bool {
        self.is_default.get()
    }

    /// `getNearestRecyclerFolder()`.
    fn nearest_recycler_folder(
        &self,
        fal: &Fal,
        resource: Recyclable<'_>,
    ) -> Result<Option<Folder>, Error> {
        if matches!(resource, Recyclable::File(AnyFile::Processed(_))) {
            return Ok(None);
        }
        if !self.is_browsable(fal) {
            return Ok(None);
        }
        let identifier = match resource {
            Recyclable::File(file) => file.identifier(),
            Recyclable::Folder(folder) => folder.identifier().to_string(),
        };
        let mut folder = match resource {
            Recyclable::File(file) => file.parent_folder(fal)?,
            Recyclable::Folder(folder) => folder.parent_folder(fal)?,
        };
        let mut recycler = None;
        loop {
            if folder.role(fal)? == folder_role::RECYCLER {
                break;
            }
            for subfolder in folder
                .subfolders(
                    fal,
                    0,
                    0,
                    crate::folder::FilterMode::UseOwnAndStorageFilters,
                    false,
                )?
                .into_values()
            {
                if subfolder.identifier() == identifier {
                    continue;
                }
                if subfolder.role(fal)? == folder_role::RECYCLER {
                    recycler = Some(subfolder);
                    break;
                }
            }
            let parent = folder.parent_folder(fal)?;
            let is_loop = folder.identifier() == parent.identifier();
            folder = parent;
            if recycler.is_some() || is_loop {
                break;
            }
        }
        Ok(recycler)
    }

    pub fn create_folder_object(&self, identifier: &str, name: &str) -> Folder {
        Folder::new(self.rc(), identifier, name)
    }

    /// Breaks the reference cycles of folders pointing back to this storage.
    pub(crate) fn release(&self) {
        self.processing_folder.borrow_mut().take();
        self.processing_folders.borrow_mut().take();
        self.file_mounts.borrow_mut().clear();
    }
}

/// What `getNearestRecyclerFolder()` gets.
#[derive(Clone, Copy)]
enum Recyclable<'r> {
    File(&'r AnyFile),
    Folder(&'r Folder),
}

/// What `ResourceConsistencyService::validate()` gets.
#[derive(Clone, Copy)]
pub enum Consistency<'r> {
    Path(&'r str),
    File(&'r AnyFile),
}

/// `preg_replace('/_[0-9][0-9]$/', '', $name)`.
fn strip_number_suffix(name: &str) -> String {
    let bytes = name.as_bytes();
    if bytes.len() >= 3
        && bytes[bytes.len() - 3] == b'_'
        && bytes[bytes.len() - 2].is_ascii_digit()
        && bytes[bytes.len() - 1].is_ascii_digit()
    {
        return name[..name.len() - 3].to_string();
    }
    name.to_string()
}

/// `getNamesForNestedProcessingFolder()`: characters 1 and 2 of the MD5 of the identifier.
pub fn names_for_nested_processing_folder(identifier: &str, levels: usize) -> Vec<String> {
    let hash = crate::driver::local::md5_hex(identifier.as_bytes());
    (1..=levels).map(|i| hash[i..=i].to_string()).collect()
}
