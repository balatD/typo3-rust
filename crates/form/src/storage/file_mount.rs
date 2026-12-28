//! `FileMountStorageAdapter`: files of FAL, "1:/form_definitions/contact.form.yaml".

use std::rc::Rc;

use typo3_extbase::{Error, Result};
use typo3_fluid_typo3::context::Request;
use typo3_fluid_typo3::php::{to_int, value_to_string};
use typo3_php::Array;
use typo3_resource::factory::{FileOrFolder, retrieve_file_or_folder_object};
use typo3_resource::file::File;
use typo3_resource::filter::{FileExtensionFilter, NameFilter};
use typo3_resource::folder::FilterMode;
use typo3_resource::storage::ResourceStorage;
use typo3_resource::{AnyFile, Fal, Folder, class as fal_class, storage_repository};

use super::database::is_integer;
use super::{
    StorageAdapter, caught, check_definition, directory, extract_metadata,
    has_valid_file_extension, is_form, is_yaml, matches, no_such_file, persistence_error,
    write_file_mount,
};
use crate::Forms;
use crate::configuration::{Source, load_yaml};
use crate::data::{FormData, FormMetadata, SearchCriteria};

pub struct FileMountStorage<'a> {
    pub(crate) forms: &'a Forms,
}

/// `getStorageByUid()`: only storages that can be browsed.
pub(super) fn storage(fal: &Fal, uid: i64) -> Result<Rc<ResourceStorage>> {
    let storage = storage_repository::find_by_uid(fal, uid)?;
    storage
        .filter(|storage| storage.is_browsable(fal))
        .ok_or_else(|| {
            persistence_error(
                1471630581,
                format!("Could not access storage with uid \"{uid}\"."),
            )
        })
}

/// The uid of the storage and the path in it, `None` for other identifiers
/// (`pathIsIntendedAsFileMountPath()`).
pub(super) fn split(identifier: &str) -> Option<(i64, &str)> {
    let (storage, path) = identifier.split_once(':')?;
    let empty = typo3_fluid_typo3::php::php_empty;
    (!empty(storage) && !empty(path) && is_integer(storage))
        .then(|| (to_int(&storage.into()), path))
}

impl FileMountStorage<'_> {
    /// `getAccessibleFormStorageFolders()`: "1:/form_definitions/" and the folder, which is created
    /// when it is missing. The folders of file mounts the user has no access to are left out.
    pub fn accessible_folders(&self, fal: &Fal) -> Result<Vec<(String, Folder)>> {
        let mut folders: Vec<(String, Folder)> = Vec::new();
        for mount in self
            .forms
            .persistence_setting("allowedFileMounts")?
            .values()
        {
            let mount = format!("{}/", value_to_string(mount)?.trim_end_matches('/'));
            let Some((uid, path)) = mount.split_once(':') else {
                return Err(Error::unsupported(format!(
                    "the entry \"{mount}\" without storage in allowedFileMounts"
                )));
            };
            let storage = match storage(fal, to_int(&uid.into())) {
                Ok(storage) => storage,
                Err(error) => {
                    caught(error)?;
                    continue;
                }
            };
            let Some(folder) = accessible_folder(fal, &storage, path)? else {
                continue;
            };
            match folders.iter_mut().find(|(known, _)| *known == mount) {
                Some(entry) => entry.1 = folder,
                None => folders.push((mount, folder)),
            }
        }
        Ok(folders)
    }

    /// `isFileWithinAccessibleFormStorageFolders()`.
    fn is_within_accessible_folders(&self, fal: &Fal, identifier: &str) -> Result<bool> {
        let directory = directory(identifier);
        let folders = self.accessible_folders(fal)?;
        Ok(folders.iter().any(|(path, _)| directory.starts_with(path)))
    }

    /// `retrieveYamlFilesFromStorageFolders()`.
    fn files(&self, fal: &Fal) -> Result<Vec<Rc<File>>> {
        let filter = NameFilter::FileExtension(Rc::new(FileExtensionFilter {
            allowed_file_extensions: Some(vec!["yaml".into()]),
            disallowed_file_extensions: None,
        }));
        let mut files = Vec::new();
        for (_, folder) in self.accessible_folders(fal)? {
            let storage = folder.storage();
            storage.set_file_and_folder_name_filters(vec![filter.clone()]);
            let mode = FilterMode::UseOwnAndStorageFilters;
            let found = folder.files(fal, 0, 0, mode, true, "", false);
            storage.reset_file_and_folder_name_filters_to_default();
            files.extend(found?.into_values());
        }
        Ok(files)
    }

    fn metadata(&self, fal: &Fal, file: &Rc<File>) -> Result<FormMetadata> {
        let identifier = file.combined_identifier();
        let content = file.contents(fal)?;
        let metadata = extract_metadata(&String::from_utf8_lossy(&content));
        if let Err(error) = check_definition(&metadata, &identifier) {
            return Ok(FormMetadata::invalid(&identifier, &caught(error)?));
        }
        let (_, path) = identifier.split_once(':').unwrap_or_default();
        Ok(FormMetadata {
            file_uid: Some(file.uid()),
            storage_location: Some(format!("{}{path}", file.storage().name())),
            ..FormMetadata::from_yaml(&metadata, &identifier)
        })
    }
}

fn accessible_folder(
    fal: &Fal,
    storage: &Rc<ResourceStorage>,
    path: &str,
) -> Result<Option<Folder>> {
    let mounts = storage.file_mounts();
    let mounts = mounts.values().map(|mount| &mount.folder);
    let mount = mounts
        .filter(|folder| path.starts_with(folder.identifier()))
        .next_back();
    let folder = match storage.get_folder(fal, path, false) {
        Err(error) if error.is(fal_class::FOLDER_DOES_NOT_EXIST) => match mount {
            Some(mount) => {
                let name = &path[mount.identifier().len()..];
                storage.create_folder(fal, name, Some(mount))
            }
            None => storage.create_folder(fal, path, Some(&storage.root_level_folder(false))),
        },
        folder => folder,
    };
    match folder {
        Err(error) if error.is(fal_class::INSUFFICIENT_FOLDER_ACCESS_PERMISSIONS) => Ok(None),
        folder => Ok(Some(folder?)),
    }
}

/// `retrieveFileByPersistenceIdentifier()`.
fn retrieve_file(fal: &Fal, identifier: &str) -> Result<AnyFile> {
    if !is_yaml(identifier) {
        return Err(persistence_error(
            1477679819,
            format!("The file \"{identifier}\" could not be loaded."),
        ));
    }
    let file = match retrieve_file_or_folder_object(fal, identifier).map_err(Error::from) {
        Ok(Some(FileOrFolder::File(file))) => file,
        Ok(Some(FileOrFolder::Folder(_))) => {
            return Err(Error::new(
                typo3_php::Error::TYPE_ERROR,
                0,
                "TYPO3\\CMS\\Core\\Resource\\ResourceStorage::checkFileActionPermission(): Argument #2 ($file) must be of type TYPO3\\CMS\\Core\\Resource\\FileInterface, TYPO3\\CMS\\Core\\Resource\\Folder given",
            ));
        }
        Ok(None) => return Err(no_such_file(1524684442, identifier)),
        Err(error) => {
            caught(error)?;
            return Err(no_such_file(1524684442, identifier));
        }
    };
    let storage = file.storage();
    if !storage.check_file_action_permission(fal, "read", &file)? {
        return Err(persistence_error(
            1471630578,
            format!("No read access to file \"{identifier}\"."),
        ));
    }
    Ok(file)
}

impl StorageAdapter for FileMountStorage<'_> {
    fn type_identifier(&self) -> &str {
        "filemount"
    }

    fn label(&self) -> &str {
        "formManager.storage.fileMount.label"
    }

    fn description(&self) -> &str {
        "formManager.storage.fileMount.description"
    }

    fn icon_identifier(&self) -> &str {
        "mimetypes-x-sys_filemounts"
    }

    fn priority(&self) -> i64 {
        50
    }

    fn supports(&self, identifier: &str) -> bool {
        split(identifier).is_some()
    }

    fn form_manager_options(&self) -> Result<Array> {
        let files = self.forms.extbase.services().files()?;
        let fal = files.fal();
        let mut locations = Array::new();
        for (identifier, folder) in self.accessible_folders(&fal)? {
            let mut location = Array::new();
            match folder.storage().is_public() {
                true => location.insert("label", folder.public_url(&fal)?),
                false => location.insert("label", identifier.as_str()),
            }
            location.insert("value", identifier);
            locations.push(location);
        }
        Ok([("allowedStorageLocations", locations)]
            .into_iter()
            .collect())
    }

    fn is_accessible(&self) -> Result<bool> {
        let files = self.forms.extbase.services().files()?;
        Ok(!self.accessible_folders(&files.fal())?.is_empty())
    }

    fn read(&self, identifier: &str, _: Option<&Request>) -> Result<FormData> {
        let files = self.forms.extbase.services().files()?;
        let fal = files.fal();
        let file = retrieve_file(&fal, identifier)?;
        let content = file.storage().file_contents(&fal, &file)?;
        let content = String::from_utf8_lossy(&content);
        let source = Source::File(&file.identifier(), &content);
        let definition = load_yaml(&self.forms.extbase, &[source])?;
        check_definition(&definition, identifier)?;
        FormData::from_array(&definition)
    }

    fn write(
        &self,
        identifier: &str,
        data: &FormData,
        storage_location: Option<i64>,
    ) -> Result<String> {
        write_file_mount::write(self, identifier, data, storage_location)
    }

    fn delete(&self, identifier: &str) -> Result<()> {
        write_file_mount::delete(self, identifier)
    }

    fn exists(&self, identifier: &str) -> Result<bool> {
        let Some((uid, path)) = split(identifier).filter(|_| has_valid_file_extension(identifier))
        else {
            return Ok(false);
        };
        let files = self.forms.extbase.services().files()?;
        let fal = files.fal();
        Ok(storage(&fal, uid)?.has_file(&fal, path)?)
    }

    fn exists_by_form_identifier(&self, form_identifier: &str) -> Result<bool> {
        let files = self.forms.extbase.services().files()?;
        let fal = files.fal();
        for file in self.files(&fal)? {
            let form = self.metadata(&fal, &file)?;
            if is_form(&form) && form.identifier == form_identifier {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn find_all(&self, criteria: &SearchCriteria) -> Result<Vec<FormMetadata>> {
        let files = self.forms.extbase.services().files()?;
        let fal = files.fal();
        let mut forms = Vec::new();
        for file in self.files(&fal)? {
            let form = self.metadata(&fal, &file)?;
            if is_form(&form)
                && has_valid_file_extension(&file.combined_identifier())
                && matches(&form, criteria)
            {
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
        write_file_mount::unique_persistence_identifier(self, form_identifier, storage_location)
    }

    fn is_allowed_storage_location(&self, location: &str) -> Result<bool> {
        if split(location).is_none() {
            return Ok(false);
        }
        let files = self.forms.extbase.services().files()?;
        let location = format!("{}/", location.trim_end_matches('/'));
        let folders = self.accessible_folders(&files.fal())?;
        Ok(folders.iter().any(|(path, _)| *path == location))
    }

    fn is_allowed_persistence_identifier(&self, identifier: &str) -> Result<bool> {
        if split(identifier).is_none() || !has_valid_file_extension(identifier) {
            return Ok(false);
        }
        let files = self.forms.extbase.services().files()?;
        self.is_within_accessible_folders(&files.fal(), identifier)
    }
}
