//! `ExtensionStorageAdapter`: files in the extension folders `allowedExtensionPaths` names.

use typo3_core::path::get_file_abs_file_name;
use typo3_extbase::Result;
use typo3_fluid_typo3::context::Request;
use typo3_fluid_typo3::php::value_to_string;
use typo3_php::Array;

use super::{
    StorageAdapter, caught, check_definition, directory, extract_metadata,
    has_valid_file_extension, is_form, is_yaml, matches, no_such_file, persistence_error,
    storage_locations, unique_file, write_extension,
};
use crate::Forms;
use crate::configuration::{Source, load_yaml};
use crate::data::{FormData, FormMetadata, SearchCriteria};

pub struct ExtensionStorage<'a> {
    pub(crate) forms: &'a Forms<'a>,
}

impl ExtensionStorage<'_> {
    /// `getFileAbsFileName()`, empty for a path that is not allowed.
    pub(super) fn absolute_path(&self, identifier: &str) -> String {
        let fluid = self.forms.extbase.services().fluid();
        let services = fluid.services();
        get_file_abs_file_name(&services.environment, &services.packages, identifier)
    }

    fn file_exists(&self, path: &str) -> bool {
        let fluid = self.forms.extbase.services().fluid();
        !path.is_empty() && fluid.services().environment.file_exists(path)
    }

    /// `getAccessibleExtensionFolders()`: "EXT:my_extension/Forms/" and the absolute path.
    pub fn accessible_folders(&self) -> Result<Vec<(String, String)>> {
        let mut folders: Vec<(String, String)> = Vec::new();
        for path in self
            .forms
            .persistence_setting("allowedExtensionPaths")?
            .values()
        {
            let path = value_to_string(path)?;
            if !path.starts_with("EXT:") {
                continue;
            }
            let absolute = self.absolute_path(&path);
            let path = format!("{}/", path.trim_end_matches('/'));
            if !self.file_exists(&absolute) || folders.iter().any(|(known, _)| *known == path) {
                continue;
            }
            folders.push((path, absolute));
        }
        Ok(folders)
    }

    fn is_accessible_folder(&self, folder: &str) -> Result<bool> {
        let folders = self.accessible_folders()?;
        Ok(folders.iter().any(|(path, _)| path == folder))
    }

    /// `isFileWithinAccessibleExtensionFolders()`.
    pub fn is_within_accessible_folders(&self, identifier: &str) -> Result<bool> {
        self.is_accessible_folder(&directory(identifier))
    }

    /// `ensureValidPersistenceIdentifier()`.
    fn check_identifier(&self, identifier: &str) -> Result<()> {
        if !is_yaml(identifier) {
            return Err(persistence_error(
                1764879628,
                format!("The file \"{identifier}\" could not be loaded."),
            ));
        }
        if identifier.starts_with("EXT:") && !self.is_within_accessible_folders(identifier)? {
            return Err(persistence_error(
                1484071985,
                format!(
                    "The file \"{identifier}\" could not be loaded. Please check your configuration option \"persistenceManager.allowedExtensionPaths\""
                ),
            ));
        }
        Ok(())
    }

    /// `retrieveYamlFilesFromExtensionFolders()`, by name within each folder; the original has the
    /// order of the file system.
    fn files(&self) -> Result<Vec<String>> {
        let fluid = self.forms.extbase.services().fluid();
        let environment = &fluid.services().environment;
        let mut files = Vec::new();
        for (path, absolute) in self.accessible_folders()? {
            for name in environment.scandir(&absolute) {
                let file = format!("{}/{name}", absolute.trim_end_matches('/'));
                if has_valid_file_extension(&name) && environment.is_file(&file) {
                    files.push(format!("{path}{name}"));
                }
            }
        }
        Ok(files)
    }

    fn metadata(&self, identifier: &str) -> Result<FormMetadata> {
        self.check_identifier(identifier)?;
        let path = self.absolute_path(identifier);
        let fluid = self.forms.extbase.services().fluid();
        let content = fluid.services().environment.read(&path);
        let metadata = content
            .ok_or_else(|| no_such_file(1524684462, identifier))
            .and_then(|content| {
                let metadata = extract_metadata(&content);
                check_definition(&metadata, identifier)?;
                Ok(metadata)
            });
        match metadata {
            Ok(metadata) => Ok(FormMetadata {
                storage_location: Some(identifier.to_owned()),
                ..FormMetadata::from_yaml(&metadata, identifier)
            }),
            Err(error) => Ok(FormMetadata::invalid(identifier, &caught(error)?)),
        }
    }

    pub fn is_saving_allowed(&self) -> Result<bool> {
        self.forms.persistence_flag("allowSaveToExtensionPaths")
    }

    pub fn is_deleting_allowed(&self) -> Result<bool> {
        self.forms.persistence_flag("allowDeleteFromExtensionPaths")
    }
}

impl StorageAdapter for ExtensionStorage<'_> {
    fn type_identifier(&self) -> &str {
        "extension"
    }

    fn label(&self) -> &str {
        "formManager.storage.extension.label"
    }

    fn description(&self) -> &str {
        "formManager.storage.extension.description"
    }

    fn icon_identifier(&self) -> &str {
        "content-extension"
    }

    fn priority(&self) -> i64 {
        75
    }

    fn supports(&self, identifier: &str) -> bool {
        identifier.starts_with("EXT:")
    }

    fn form_manager_options(&self) -> Result<Array> {
        let folders = match self.is_saving_allowed()? {
            true => self.accessible_folders()?,
            false => Vec::new(),
        };
        let folders = folders.into_iter().map(|(path, _)| [path.clone(), path]);
        Ok(storage_locations(&["label", "value"], folders.collect()))
    }

    fn is_accessible(&self) -> Result<bool> {
        Ok(self.is_saving_allowed()? && !self.accessible_folders()?.is_empty())
    }

    fn read(&self, identifier: &str, _: Option<&Request>) -> Result<FormData> {
        self.check_identifier(identifier)?;
        let definition = load_yaml(&self.forms.extbase, &[Source::Path(identifier)])?;
        check_definition(&definition, identifier)?;
        FormData::from_array(&definition)
    }

    fn write(
        &self,
        identifier: &str,
        data: &FormData,
        storage_location: Option<i64>,
    ) -> Result<String> {
        write_extension::write(self, identifier, data, storage_location)
    }

    fn delete(&self, identifier: &str) -> Result<()> {
        write_extension::delete(self, identifier)
    }

    fn exists(&self, identifier: &str) -> Result<bool> {
        Ok(has_valid_file_extension(identifier)
            && self.is_within_accessible_folders(identifier)?
            && self.file_exists(&self.absolute_path(identifier)))
    }

    fn exists_by_form_identifier(&self, form_identifier: &str) -> Result<bool> {
        for file in self.files()? {
            let form = self.metadata(&file)?;
            if is_form(&form) && form.identifier == form_identifier {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn find_all(&self, criteria: &SearchCriteria) -> Result<Vec<FormMetadata>> {
        let (read_only, removable) = (!self.is_saving_allowed()?, self.is_deleting_allowed()?);
        let mut forms = Vec::new();
        for file in self.files()? {
            let form = FormMetadata {
                read_only,
                removable,
                ..self.metadata(&file)?
            };
            if is_form(&form) && matches(&form, criteria) {
                forms.push(form);
            }
        }
        Ok(forms)
    }

    fn unique_persistence_identifier(
        &self,
        form_identifier: &str,
        storage_location: &str,
    ) -> Result<String> {
        let now = self.forms.extbase.services().now();
        unique_file(self, form_identifier, storage_location, now)
    }

    fn is_allowed_storage_location(&self, location: &str) -> Result<bool> {
        self.is_accessible_folder(&format!("{}/", location.trim_end_matches('/')))
    }

    fn is_allowed_persistence_identifier(&self, identifier: &str) -> Result<bool> {
        Ok(
            has_valid_file_extension(identifier)
                && self.is_within_accessible_folders(identifier)?,
        )
    }
}
