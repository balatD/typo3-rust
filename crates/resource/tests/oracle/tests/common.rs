//! Helpers of the translated tests: arrays, drivers with the behaviour the upstream tests mock.

use std::cell::Cell;
use std::rc::Rc;

use typo3_php::{Array, Value};
use typo3_resource::Fal;
use typo3_resource::driver::{Capabilities, Driver, LocalDriver};
use typo3_resource::error::Error;
use typo3_resource::filter::NameFilter;
use typo3_resource::storage::ResourceStorage;

/// A PHP array of string keys.
pub fn arr(entries: &[(&str, Value)]) -> Array {
    entries
        .iter()
        .map(|(key, value)| (*key, value.clone()))
        .collect()
}

pub fn s(value: &str) -> Value {
    Value::from(value)
}

pub fn local_driver(base_path: &str) -> Rc<LocalDriver> {
    Rc::new(LocalDriver::new(arr(&[("basePath", s(base_path))])))
}

/// `new ResourceStorage($driver, $record, new NoopEventDispatcher())`.
pub fn storage(
    fal: &Fal,
    driver: Rc<dyn Driver>,
    record: Array,
) -> Result<Rc<ResourceStorage>, Error> {
    let storage = ResourceStorage::new(fal, driver, record)?;
    storage.without_event_listeners();
    Ok(storage)
}

/// A `LocalDriver` with the methods the upstream tests mock or override.
pub struct MockDriver {
    pub inner: Rc<LocalDriver>,
    pub permissions: Option<(bool, bool)>,
    pub folder_empty: Option<bool>,
    /// Reports the processing folder as missing on the first check (a parallel request).
    pub processing_folder_missing_once: Cell<bool>,
}

impl MockDriver {
    pub fn new(inner: Rc<LocalDriver>) -> Self {
        Self {
            inner,
            permissions: None,
            folder_empty: None,
            processing_folder_missing_once: Cell::new(false),
        }
    }
}

impl Driver for MockDriver {
    fn process_configuration(&self, fal: &Fal) -> Result<(), Error> {
        self.inner.process_configuration(fal)
    }
    fn merge_configuration_capabilities(&self, capabilities: &Capabilities) -> Capabilities {
        self.inner.merge_configuration_capabilities(capabilities)
    }
    fn capabilities(&self) -> Capabilities {
        self.inner.capabilities()
    }
    fn is_case_sensitive_file_system(&self) -> bool {
        self.inner.is_case_sensitive_file_system()
    }
    fn set_storage_uid(&self, uid: i64) {
        self.inner.set_storage_uid(uid)
    }
    fn sanitize_file_name(&self, fal: &Fal, file_name: &str) -> Result<String, Error> {
        self.inner.sanitize_file_name(fal, file_name)
    }
    fn hash_identifier(&self, identifier: &str) -> Result<String, Error> {
        self.inner.hash_identifier(identifier)
    }
    fn root_level_folder(&self) -> String {
        self.inner.root_level_folder()
    }
    fn default_folder(&self, fal: &Fal) -> Result<String, Error> {
        self.inner.default_folder(fal)
    }
    fn parent_folder_identifier_of_identifier(&self, identifier: &str) -> Result<String, Error> {
        self.inner
            .parent_folder_identifier_of_identifier(identifier)
    }
    fn public_url(&self, identifier: &str) -> Option<String> {
        self.inner.public_url(identifier)
    }
    fn create_folder(
        &self,
        fal: &Fal,
        name: &str,
        parent: &str,
        recursive: bool,
    ) -> Result<String, Error> {
        self.inner.create_folder(fal, name, parent, recursive)
    }
    fn rename_folder(
        &self,
        fal: &Fal,
        identifier: &str,
        new_name: &str,
    ) -> Result<Vec<(String, String)>, Error> {
        self.inner.rename_folder(fal, identifier, new_name)
    }
    fn delete_folder(&self, fal: &Fal, identifier: &str, recursively: bool) -> Result<bool, Error> {
        self.inner.delete_folder(fal, identifier, recursively)
    }
    fn file_exists(&self, fal: &Fal, identifier: &str) -> Result<bool, Error> {
        self.inner.file_exists(fal, identifier)
    }
    fn folder_exists(&self, fal: &Fal, identifier: &str) -> Result<bool, Error> {
        if self.processing_folder_missing_once.get()
            && identifier.trim_matches('/') == "_processed_"
        {
            self.processing_folder_missing_once.set(false);
            return Ok(false);
        }
        self.inner.folder_exists(fal, identifier)
    }
    fn is_folder_empty(&self, fal: &Fal, identifier: &str) -> Result<bool, Error> {
        match self.folder_empty {
            Some(empty) => Ok(empty),
            None => self.inner.is_folder_empty(fal, identifier),
        }
    }
    fn add_file(
        &self,
        fal: &Fal,
        local_path: &str,
        target_folder: &str,
        new_name: &str,
        remove_original: bool,
    ) -> Result<String, Error> {
        self.inner
            .add_file(fal, local_path, target_folder, new_name, remove_original)
    }
    fn create_file(&self, fal: &Fal, name: &str, parent: &str) -> Result<String, Error> {
        self.inner.create_file(fal, name, parent)
    }
    fn copy_file_within_storage(
        &self,
        fal: &Fal,
        identifier: &str,
        target_folder: &str,
        name: &str,
    ) -> Result<String, Error> {
        self.inner
            .copy_file_within_storage(fal, identifier, target_folder, name)
    }
    fn rename_file(&self, fal: &Fal, identifier: &str, new_name: &str) -> Result<String, Error> {
        self.inner.rename_file(fal, identifier, new_name)
    }
    fn replace_file(&self, fal: &Fal, identifier: &str, local_path: &str) -> Result<bool, Error> {
        self.inner.replace_file(fal, identifier, local_path)
    }
    fn delete_file(&self, fal: &Fal, identifier: &str) -> Result<bool, Error> {
        self.inner.delete_file(fal, identifier)
    }
    fn hash(&self, fal: &Fal, identifier: &str, algorithm: &str) -> Result<String, Error> {
        self.inner.hash(fal, identifier, algorithm)
    }
    fn move_file_within_storage(
        &self,
        fal: &Fal,
        identifier: &str,
        target_folder: &str,
        new_name: &str,
    ) -> Result<String, Error> {
        self.inner
            .move_file_within_storage(fal, identifier, target_folder, new_name)
    }
    fn move_folder_within_storage(
        &self,
        fal: &Fal,
        identifier: &str,
        target_folder: &str,
        new_name: &str,
    ) -> Result<Vec<(String, String)>, Error> {
        self.inner
            .move_folder_within_storage(fal, identifier, target_folder, new_name)
    }
    fn copy_folder_within_storage(
        &self,
        fal: &Fal,
        identifier: &str,
        target_folder: &str,
        new_name: &str,
    ) -> Result<bool, Error> {
        self.inner
            .copy_folder_within_storage(fal, identifier, target_folder, new_name)
    }
    fn file_contents(&self, fal: &Fal, identifier: &str) -> Result<Vec<u8>, Error> {
        self.inner.file_contents(fal, identifier)
    }
    fn set_file_contents(
        &self,
        fal: &Fal,
        identifier: &str,
        contents: &[u8],
    ) -> Result<i64, Error> {
        self.inner.set_file_contents(fal, identifier, contents)
    }
    fn file_exists_in_folder(&self, fal: &Fal, name: &str, folder: &str) -> Result<bool, Error> {
        self.inner.file_exists_in_folder(fal, name, folder)
    }
    fn folder_exists_in_folder(&self, fal: &Fal, name: &str, folder: &str) -> Result<bool, Error> {
        self.inner.folder_exists_in_folder(fal, name, folder)
    }
    fn file_for_local_processing(
        &self,
        fal: &Fal,
        identifier: &str,
        writable: bool,
    ) -> Result<String, Error> {
        self.inner
            .file_for_local_processing(fal, identifier, writable)
    }
    fn permissions(&self, fal: &Fal, identifier: &str) -> Result<(bool, bool), Error> {
        match self.permissions {
            Some(permissions) => Ok(permissions),
            None => self.inner.permissions(fal, identifier),
        }
    }
    fn is_within(&self, folder: &str, identifier: &str) -> Result<bool, Error> {
        self.inner.is_within(folder, identifier)
    }
    fn file_info_by_identifier(
        &self,
        fal: &Fal,
        identifier: &str,
        properties: &[&str],
    ) -> Result<Array, Error> {
        self.inner
            .file_info_by_identifier(fal, identifier, properties)
    }
    fn folder_info_by_identifier(&self, fal: &Fal, identifier: &str) -> Result<Array, Error> {
        self.inner.folder_info_by_identifier(fal, identifier)
    }
    fn file_in_folder(&self, name: &str, folder: &str) -> Result<String, Error> {
        self.inner.file_in_folder(name, folder)
    }
    fn files_in_folder(
        &self,
        fal: &Fal,
        folder: &str,
        start: i64,
        count: i64,
        recursive: bool,
        filters: &[NameFilter],
        sort: &str,
        sort_rev: bool,
    ) -> Result<Vec<String>, Error> {
        self.inner.files_in_folder(
            fal, folder, start, count, recursive, filters, sort, sort_rev,
        )
    }
    fn folder_in_folder(&self, name: &str, folder: &str) -> Result<String, Error> {
        self.inner.folder_in_folder(name, folder)
    }
    fn folders_in_folder(
        &self,
        fal: &Fal,
        folder: &str,
        start: i64,
        count: i64,
        recursive: bool,
        filters: &[NameFilter],
        sort: &str,
        sort_rev: bool,
    ) -> Result<Vec<String>, Error> {
        self.inner.folders_in_folder(
            fal, folder, start, count, recursive, filters, sort, sort_rev,
        )
    }
    fn role(&self, identifier: &str) -> Option<String> {
        self.inner.role(identifier)
    }
    fn absolute_base_path(&self) -> Option<String> {
        Driver::absolute_base_path(self.inner.as_ref())
    }
}
