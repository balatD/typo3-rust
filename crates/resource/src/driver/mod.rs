//! `DriverInterface`, `Capabilities` and the drivers (`LocalDriver`).

pub mod local;

use std::cell::Cell;
use std::rc::Rc;

use typo3_php::Array;

use crate::filter::NameFilter;
use crate::{Error, Fal};

pub use local::LocalDriver;

/// `Capabilities` (a `BitSet`). Clones share the bits like references to the PHP object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capabilities(Rc<Cell<i64>>);

impl Capabilities {
    pub const BROWSABLE: i64 = 1;
    pub const PUBLIC: i64 = 2;
    pub const WRITABLE: i64 = 4;
    pub const HIERARCHICAL_IDENTIFIERS: i64 = 8;

    pub fn new(bits: i64) -> Self {
        Self(Rc::new(Cell::new(bits)))
    }

    pub fn bits(&self) -> i64 {
        self.0.get()
    }

    pub fn has_capability(&self, capability: i64) -> bool {
        self.0.get() & capability == capability
    }

    pub fn add_capabilities(&self, capabilities: &[i64]) {
        for capability in capabilities {
            self.0.set(self.0.get() | capability);
        }
    }

    pub fn remove_capability(&self, capability: i64) {
        self.0.set(self.0.get() & !capability);
    }

    /// `BitSet::and()`.
    pub fn and(&self, other: &Capabilities) {
        self.0.set(self.0.get() & other.bits());
    }
}

/// `DriverInterface`. The `Fal` argument gives access to the file system, the configuration and
/// the environment.
pub trait Driver {
    fn process_configuration(&self, fal: &Fal) -> Result<(), Error>;
    fn initialize(&self) {}
    fn merge_configuration_capabilities(&self, capabilities: &Capabilities) -> Capabilities;
    fn capabilities(&self) -> Capabilities;
    fn has_capability(&self, capability: i64) -> bool {
        self.capabilities().has_capability(capability)
    }
    fn is_case_sensitive_file_system(&self) -> bool;
    fn set_storage_uid(&self, uid: i64);
    fn sanitize_file_name(&self, fal: &Fal, file_name: &str) -> Result<String, Error>;
    fn hash_identifier(&self, identifier: &str) -> Result<String, Error>;
    fn root_level_folder(&self) -> String;
    fn default_folder(&self, fal: &Fal) -> Result<String, Error>;
    fn parent_folder_identifier_of_identifier(&self, identifier: &str) -> Result<String, Error>;
    fn public_url(&self, identifier: &str) -> Option<String>;
    fn create_folder(
        &self,
        fal: &Fal,
        name: &str,
        parent: &str,
        recursive: bool,
    ) -> Result<String, Error>;
    /// Old identifiers of the folder and everything in it → new identifiers.
    fn rename_folder(
        &self,
        fal: &Fal,
        identifier: &str,
        new_name: &str,
    ) -> Result<Vec<(String, String)>, Error>;
    fn delete_folder(&self, fal: &Fal, identifier: &str, recursively: bool) -> Result<bool, Error>;
    fn file_exists(&self, fal: &Fal, identifier: &str) -> Result<bool, Error>;
    fn folder_exists(&self, fal: &Fal, identifier: &str) -> Result<bool, Error>;
    fn is_folder_empty(&self, fal: &Fal, identifier: &str) -> Result<bool, Error>;
    fn add_file(
        &self,
        fal: &Fal,
        local_path: &str,
        target_folder: &str,
        new_name: &str,
        remove_original: bool,
    ) -> Result<String, Error>;
    fn create_file(&self, fal: &Fal, name: &str, parent: &str) -> Result<String, Error>;
    fn copy_file_within_storage(
        &self,
        fal: &Fal,
        identifier: &str,
        target_folder: &str,
        name: &str,
    ) -> Result<String, Error>;
    fn rename_file(&self, fal: &Fal, identifier: &str, new_name: &str) -> Result<String, Error>;
    fn replace_file(&self, fal: &Fal, identifier: &str, local_path: &str) -> Result<bool, Error>;
    fn delete_file(&self, fal: &Fal, identifier: &str) -> Result<bool, Error>;
    fn hash(&self, fal: &Fal, identifier: &str, algorithm: &str) -> Result<String, Error>;
    fn move_file_within_storage(
        &self,
        fal: &Fal,
        identifier: &str,
        target_folder: &str,
        new_name: &str,
    ) -> Result<String, Error>;
    fn move_folder_within_storage(
        &self,
        fal: &Fal,
        identifier: &str,
        target_folder: &str,
        new_name: &str,
    ) -> Result<Vec<(String, String)>, Error>;
    fn copy_folder_within_storage(
        &self,
        fal: &Fal,
        identifier: &str,
        target_folder: &str,
        new_name: &str,
    ) -> Result<bool, Error>;
    fn file_contents(&self, fal: &Fal, identifier: &str) -> Result<Vec<u8>, Error>;
    fn set_file_contents(&self, fal: &Fal, identifier: &str, contents: &[u8])
    -> Result<i64, Error>;
    fn file_exists_in_folder(&self, fal: &Fal, name: &str, folder: &str) -> Result<bool, Error>;
    fn folder_exists_in_folder(&self, fal: &Fal, name: &str, folder: &str) -> Result<bool, Error>;
    fn file_for_local_processing(
        &self,
        fal: &Fal,
        identifier: &str,
        writable: bool,
    ) -> Result<String, Error>;
    /// `['r' => bool, 'w' => bool]`.
    fn permissions(&self, fal: &Fal, identifier: &str) -> Result<(bool, bool), Error>;
    fn is_within(&self, folder: &str, identifier: &str) -> Result<bool, Error>;
    fn file_info_by_identifier(
        &self,
        fal: &Fal,
        identifier: &str,
        properties: &[&str],
    ) -> Result<Array, Error>;
    fn folder_info_by_identifier(&self, fal: &Fal, identifier: &str) -> Result<Array, Error>;
    fn file_in_folder(&self, name: &str, folder: &str) -> Result<String, Error>;
    #[allow(clippy::too_many_arguments)]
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
    ) -> Result<Vec<String>, Error>;
    fn folder_in_folder(&self, name: &str, folder: &str) -> Result<String, Error>;
    #[allow(clippy::too_many_arguments)]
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
    ) -> Result<Vec<String>, Error>;
    fn count_files_in_folder(
        &self,
        fal: &Fal,
        folder: &str,
        recursive: bool,
        filters: &[NameFilter],
    ) -> Result<i64, Error> {
        Ok(self
            .files_in_folder(fal, folder, 0, 0, recursive, filters, "", false)?
            .len() as i64)
    }
    fn count_folders_in_folder(
        &self,
        fal: &Fal,
        folder: &str,
        recursive: bool,
        filters: &[NameFilter],
    ) -> Result<i64, Error> {
        Ok(self
            .folders_in_folder(fal, folder, 0, 0, recursive, filters, "", false)?
            .len() as i64)
    }
    /// `getRole()` of drivers that have it (`method_exists($driver, 'getRole')`).
    fn role(&self, _identifier: &str) -> Option<String> {
        None
    }
    /// The base path of a local driver, `None` for other drivers.
    fn absolute_base_path(&self) -> Option<String> {
        None
    }
}
