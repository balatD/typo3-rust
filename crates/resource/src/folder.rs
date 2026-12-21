//! `Folder` and `InaccessibleFolder`.

use std::rc::Rc;

use indexmap::IndexMap;

use crate::file::{AnyFile, File};
use crate::filter::NameFilter;
use crate::storage::{DuplicationBehavior, ResourceStorage, UploadedFile, UrlResource};
use crate::{Error, Fal, class, values};

/// `Folder::FILTER_MODE_*`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterMode {
    NoFilters = 0,
    UseOwnAndStorageFilters = 1,
    UseStorageFilters = 2,
    UseOwnFilters = 3,
}

#[derive(Clone, Debug)]
pub struct Folder {
    storage: Rc<ResourceStorage>,
    identifier: String,
    name: String,
    inaccessible: bool,
    filters: Vec<NameFilter>,
}

impl PartialEq for Folder {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.storage, &other.storage)
            && self.identifier == other.identifier
            && self.name == other.name
            && self.inaccessible == other.inaccessible
            && self.filters == other.filters
    }
}

impl Folder {
    pub fn new(storage: Rc<ResourceStorage>, identifier: &str, name: &str) -> Self {
        Self {
            storage,
            identifier: identifier.to_string(),
            name: name.to_string(),
            inaccessible: false,
            filters: Vec::new(),
        }
    }

    /// `new InaccessibleFolder(...)`.
    pub fn inaccessible(storage: Rc<ResourceStorage>, identifier: &str, name: &str) -> Self {
        Self {
            inaccessible: true,
            ..Self::new(storage, identifier, name)
        }
    }

    /// Whether this is an `InaccessibleFolder`.
    pub fn is_inaccessible(&self) -> bool {
        self.inaccessible
    }

    fn assert_accessible(&self) -> Result<(), Error> {
        if self.inaccessible {
            return Err(Error::exception(
                class::INSUFFICIENT_FOLDER_READ_PERMISSIONS,
                1390290029,
                format!(
                    "You are trying to use a method on the inaccessible folder \"{}\".",
                    self.name
                ),
            ));
        }
        Ok(())
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn set_name(&mut self, name: &str) -> Result<(), Error> {
        self.assert_accessible()?;
        self.name = name.to_string();
        Ok(())
    }

    pub fn storage(&self) -> Rc<ResourceStorage> {
        self.storage.clone()
    }

    pub fn identifier(&self) -> &str {
        &self.identifier
    }

    pub fn hashed_identifier(&self) -> Result<String, Error> {
        self.storage.hash_file_identifier(&self.identifier)
    }

    pub fn combined_identifier(&self) -> String {
        format!("{}:{}", self.storage.uid(), self.identifier)
    }

    pub fn public_url(&self, fal: &Fal) -> Result<Option<String>, Error> {
        self.assert_accessible()?;
        self.storage.public_url(fal, UrlResource::Folder(self))
    }

    /// `getReadablePath()`.
    pub fn readable_path(&self, fal: &Fal, root_id: Option<&str>) -> Result<String, Error> {
        if self.inaccessible {
            return Ok(String::new());
        }
        let root_id = match root_id {
            Some(root_id) => root_id.to_string(),
            None => {
                let mut found = None;
                for mount in self.storage.file_mounts().values() {
                    if self.storage.is_within_folder(
                        fal,
                        &mount.folder,
                        &self.identifier,
                        &self.storage,
                    )? {
                        found = Some(mount.folder.identifier().to_string());
                        break;
                    }
                }
                match found {
                    Some(root_id) => root_id,
                    None => self
                        .storage
                        .root_level_folder(true)
                        .identifier()
                        .to_string(),
                }
            }
        };
        let mut readable = "/".to_string();
        if self.identifier != root_id {
            match self
                .parent_folder(fal)
                .and_then(|parent| parent.readable_path(fal, Some(&root_id)))
            {
                Ok(path) => readable = path,
                Err(error) if error.is(class::INSUFFICIENT_FOLDER_ACCESS_PERMISSIONS) => {
                    readable = "/".into()
                }
                Err(error) => return Err(error),
            }
        }
        if !self.name.is_empty() && self.name != "0" {
            readable.push_str(&self.name);
            readable.push('/');
        }
        Ok(readable)
    }

    fn prepare_filters(&self, mode: FilterMode) -> (Option<Vec<NameFilter>>, bool) {
        let mut backed_up = None;
        let mut use_filters = true;
        match mode {
            FilterMode::UseOwnFilters => {
                backed_up = Some(self.storage.file_and_folder_name_filters());
                self.storage
                    .set_file_and_folder_name_filters(self.filters.clone());
            }
            FilterMode::UseOwnAndStorageFilters => {
                if !self.filters.is_empty() {
                    backed_up = Some(self.storage.file_and_folder_name_filters());
                    for filter in &self.filters {
                        self.storage.add_file_and_folder_name_filter(filter.clone());
                    }
                }
            }
            FilterMode::UseStorageFilters => {}
            FilterMode::NoFilters => use_filters = false,
        }
        (backed_up, use_filters)
    }

    fn restore_filters(&self, backed_up: Option<Vec<NameFilter>>) {
        if let Some(filters) = backed_up {
            self.storage.set_file_and_folder_name_filters(filters);
        }
    }

    /// `getFiles()`.
    #[allow(clippy::too_many_arguments)]
    pub fn files(
        &self,
        fal: &Fal,
        start: i64,
        count: i64,
        mode: FilterMode,
        recursive: bool,
        sort: &str,
        sort_rev: bool,
    ) -> Result<IndexMap<String, Rc<File>>, Error> {
        self.assert_accessible()?;
        let (backed_up, use_filters) = self.prepare_filters(mode);
        let files = self.storage.files_in_folder(
            fal,
            self,
            start,
            count,
            use_filters,
            recursive,
            sort,
            sort_rev,
        );
        self.restore_filters(backed_up);
        files
    }

    /// `searchFiles()`.
    pub fn search_files(
        &self,
        fal: &Fal,
        demand: &crate::search::FileSearchDemand,
        mode: FilterMode,
    ) -> Result<Vec<Rc<File>>, Error> {
        let (backed_up, use_filters) = self.prepare_filters(mode);
        let result =
            crate::search::search_files(fal, &self.storage, demand, Some(self), use_filters);
        self.restore_filters(backed_up);
        result
    }

    /// `getFileCount()`.
    pub fn file_count(&self, fal: &Fal, recursive: bool) -> Result<i64, Error> {
        self.assert_accessible()?;
        self.storage
            .count_files_in_folder(fal, self, true, recursive)
    }

    /// `getSubfolder()`.
    pub fn subfolder(&self, fal: &Fal, name: &str) -> Result<Folder, Error> {
        self.assert_accessible()?;
        if !self.storage.has_folder_in_folder(fal, name, self)? {
            return Err(Error::exception(
                class::FOLDER_DOES_NOT_EXIST,
                1329836110,
                format!(
                    "Folder \"{name}\" does not exist in \"{}\"",
                    self.identifier
                ),
            ));
        }
        self.storage.folder_in_folder(fal, name, self, false)
    }

    /// `getSubfolders()`.
    pub fn subfolders(
        &self,
        fal: &Fal,
        start: i64,
        count: i64,
        mode: FilterMode,
        recursive: bool,
    ) -> Result<IndexMap<String, Folder>, Error> {
        self.assert_accessible()?;
        let (backed_up, use_filters) = self.prepare_filters(mode);
        let folders = self.storage.folders_in_folder(
            fal,
            self,
            start,
            count,
            use_filters,
            recursive,
            "",
            false,
        );
        self.restore_filters(backed_up);
        folders
    }

    /// `addFile()`.
    pub fn add_file(
        &self,
        fal: &Fal,
        local_path: &str,
        name: Option<&str>,
        conflict_mode: DuplicationBehavior,
    ) -> Result<Rc<File>, Error> {
        self.assert_accessible()?;
        let name = name
            .filter(|name| !name.is_empty() && *name != "0")
            .map_or_else(
                || typo3_php::standard::basename(local_path).to_string(),
                str::to_string,
            );
        self.storage
            .add_file(fal, local_path, self, &name, conflict_mode, true)
    }

    /// `addUploadedFile()`.
    pub fn add_uploaded_file(
        &self,
        fal: &Fal,
        upload: &UploadedFile,
        conflict_mode: DuplicationBehavior,
    ) -> Result<AnyFile, Error> {
        self.assert_accessible()?;
        self.storage
            .add_uploaded_file(fal, upload, Some(self), None, conflict_mode)
    }

    pub fn rename(&self, fal: &Fal, new_name: &str) -> Result<Folder, Error> {
        self.assert_accessible()?;
        self.storage.rename_folder(fal, self, new_name)
    }

    pub fn delete(&self, fal: &Fal, recursively: bool) -> Result<bool, Error> {
        self.assert_accessible()?;
        self.storage.delete_folder(fal, self, recursively)
    }

    pub fn create_file(&self, fal: &Fal, name: &str) -> Result<Option<AnyFile>, Error> {
        self.assert_accessible()?;
        self.storage.create_file(fal, name, self)
    }

    pub fn create_folder(&self, fal: &Fal, name: &str) -> Result<Folder, Error> {
        self.assert_accessible()?;
        self.storage.create_folder(fal, name, Some(self))
    }

    pub fn copy_to(
        &self,
        fal: &Fal,
        target: &Folder,
        name: Option<&str>,
        conflict_mode: DuplicationBehavior,
    ) -> Result<Folder, Error> {
        self.assert_accessible()?;
        target
            .storage
            .copy_folder(fal, self, target, name, conflict_mode)
    }

    pub fn move_to(
        &self,
        fal: &Fal,
        target: &Folder,
        name: Option<&str>,
        conflict_mode: DuplicationBehavior,
    ) -> Result<Folder, Error> {
        self.assert_accessible()?;
        target
            .storage
            .move_folder(fal, self, target, name, conflict_mode)
    }

    pub fn has_file(&self, fal: &Fal, name: &str) -> Result<bool, Error> {
        self.assert_accessible()?;
        self.storage.has_file_in_folder(fal, name, self)
    }

    /// `getFile()`.
    pub fn file(&self, fal: &Fal, name: &str) -> Result<Option<AnyFile>, Error> {
        if self.storage.has_file_in_folder(fal, name, self)? {
            return self.storage.file_in_folder(fal, name, self);
        }
        Ok(None)
    }

    pub fn has_folder(&self, fal: &Fal, name: &str) -> Result<bool, Error> {
        self.assert_accessible()?;
        self.storage.has_folder_in_folder(fal, name, self)
    }

    /// `checkActionPermission()`.
    pub fn check_action_permission(&self, fal: &Fal, action: &str) -> Result<bool, Error> {
        match self
            .storage
            .check_folder_action_permission(fal, action, Some(self))
        {
            Err(error) if error.is(class::RESOURCE_PERMISSIONS_UNAVAILABLE) => Ok(false),
            other => other,
        }
    }

    /// `updateProperties()`.
    pub fn update_properties(&mut self, properties: &typo3_php::Array) -> Result<(), Error> {
        self.assert_accessible()?;
        if let Some(identifier) =
            values::get(properties, "identifier").filter(|value| !value.is_null())
        {
            self.identifier = values::string(identifier);
        }
        if let Some(name) = values::get(properties, "name").filter(|value| !value.is_null()) {
            self.name = values::string(name);
        }
        Ok(())
    }

    pub fn set_file_and_folder_name_filters(
        &mut self,
        filters: Vec<NameFilter>,
    ) -> Result<(), Error> {
        self.assert_accessible()?;
        self.filters = filters;
        Ok(())
    }

    pub fn role(&self, fal: &Fal) -> Result<String, Error> {
        self.storage.role(fal, self)
    }

    /// `getParentFolder()`.
    pub fn parent_folder(&self, fal: &Fal) -> Result<Folder, Error> {
        let identifier = self
            .storage
            .folder_identifier_from_file_identifier(&self.identifier)?;
        self.storage.get_folder(fal, &identifier, false)
    }

    pub fn modification_time(&self, fal: &Fal) -> Result<i64, Error> {
        if self.inaccessible {
            return Ok(0);
        }
        Ok(values::int_at(
            &self.storage.folder_info(fal, self)?,
            "mtime",
        ))
    }

    pub fn creation_time(&self, fal: &Fal) -> Result<i64, Error> {
        if self.inaccessible {
            return Ok(0);
        }
        Ok(values::int_at(
            &self.storage.folder_info(fal, self)?,
            "ctime",
        ))
    }
}
