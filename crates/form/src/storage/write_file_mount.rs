//! Writing form definitions to a file mount.

use std::rc::Rc;

use typo3_extbase::{Error, Result};
use typo3_resource::{AnyFile, Fal, class as fal_class};

use super::file_mount::{split, storage};
use super::{
    FileMountStorage, StorageAdapter, caught, has_valid_file_extension, persistence_error, yaml,
};
use crate::data::FormData;
use crate::security::{FileCommand, FilePersistenceSlot};

fn slot(storage: &FileMountStorage<'_>) -> Result<Rc<FilePersistenceSlot>> {
    let registry = storage.forms.extbase.registry();
    let slot = registry.provided::<Rc<FilePersistenceSlot>>().next();
    slot.map(|slot| (*slot).clone())
        .ok_or_else(|| Error::unsupported("forms without the extension \"form\""))
}

/// `getOrCreateFile()`.
fn file_for_writing(forms: &FileMountStorage<'_>, fal: &Fal, identifier: &str) -> Result<AnyFile> {
    let (uid, path) = identifier.split_once(':').unwrap_or_default();
    let storage = storage(fal, typo3_fluid_typo3::php::to_int(&uid.into()))?;
    let directory = typo3_php::standard::dirname(path);
    let refused = |code, message: &str| {
        let message = format!("{message} folder \"{directory}\".");
        Err(persistence_error(code, message))
    };
    if !storage.has_folder(fal, directory)? {
        return refused(1471630579, "Could not create");
    }
    let folder = match storage.get_folder(fal, directory, false) {
        Err(error) if error.is(fal_class::INSUFFICIENT_FOLDER_ACCESS_PERMISSIONS) => {
            return refused(1512583307, "No read access to");
        }
        folder => folder?,
    };
    if !storage.check_folder_action_permission(fal, "write", Some(&folder))? {
        return refused(1471630580, "No write access to");
    }
    let file = if storage.has_file(fal, path)? {
        storage.get_file(fal, path)?
    } else {
        let name = typo3_php::standard::basename(path);
        let slot = slot(forms)?;
        let file = format!("{}{name}", folder.combined_identifier());
        let _permit = slot.allow(FileCommand::Create, &file);
        folder.create_file(fal, name)?
    };
    file.ok_or_else(|| Error::unsupported("a form file that cannot be read after its creation"))
}

/// `YamlSource::save()` of a file.
fn save(forms: &FileMountStorage<'_>, fal: &Fal, file: &AnyFile, data: &FormData) -> Result<()> {
    let storage = file.storage();
    let not_permitted = |code: i64, result: std::result::Result<Vec<u8>, typo3_resource::Error>| {
        result.map_err(|error| {
            if error.is(fal_class::INSUFFICIENT_FILE_ACCESS_PERMISSIONS) {
                let class = crate::class!("Mvc\\Configuration\\Exception\\FileWriteException");
                return Error::new(class, code, error.message().to_owned());
            }
            error.into()
        })
    };
    let old = not_permitted(1512584488, storage.file_contents(fal, file))?;
    let old = String::from_utf8_lossy(&old);
    let content = yaml::with_header(old.split('\n'), data.to_array()).into_bytes();
    let folder = storage.folder_identifier_from_file_identifier(&file.identifier())?;
    let identifier = format!("{}:{folder}{}", storage.uid(), file.name());
    let slot = slot(forms)?;
    let _permit = slot.allow(FileCommand::SetContents(content.clone()), &identifier);
    let written = storage.set_file_contents(fal, file, &content);
    not_permitted(1512582753, written.map(|_| Vec::new())).map(|_| ())
}

pub(super) fn write(
    forms: &FileMountStorage<'_>,
    identifier: &str,
    data: &FormData,
    _: Option<i64>,
) -> Result<String> {
    let failed = |code, reason: &str| {
        let message = format!("The file \"{identifier}\" could not be saved{reason}");
        Err(persistence_error(code, message))
    };
    if !has_valid_file_extension(identifier) {
        return failed(1477679820, ".");
    }
    let files = forms.forms.extbase.services().files()?;
    let fal = files.fal();
    let file = file_for_writing(forms, &fal, identifier)?;
    if let Err(error) = save(forms, &fal, &file, data) {
        return failed(1512582637, &format!(": {}", caught(error)?));
    }
    Ok(identifier.to_owned())
}

pub(super) fn delete(forms: &FileMountStorage<'_>, identifier: &str) -> Result<()> {
    let refused = |code| {
        let message = format!("The file \"{identifier}\" could not be removed.");
        Err(persistence_error(code, message))
    };
    if !has_valid_file_extension(identifier) {
        return refused(1472239534);
    }
    if !forms.exists(identifier)? {
        return refused(1764879545);
    }
    let Some((uid, path)) = split(identifier) else {
        return refused(1764879545);
    };
    let files = forms.forms.extbase.services().files()?;
    let fal = files.fal();
    let storage = storage(&fal, uid)?;
    let Some(file) = storage.get_file(&fal, path)? else {
        return refused(1764879545);
    };
    if !storage.check_file_action_permission(&fal, "delete", &file)? {
        return Err(persistence_error(
            1472239516,
            format!("No delete access to file \"{identifier}\"."),
        ));
    }
    storage.delete_file(&fal, &file)?;
    Ok(())
}
