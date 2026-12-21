//! `DefaultUploadFolderResolver`: the upload folder of the TSconfig of a user or page, or the
//! default folder of the user's storages.

use std::rc::Rc;

use crate::folder::Folder;
use crate::storage::ResourceStorage;
use crate::{Error, Fal, class, factory};

/// A listener of `AfterDefaultUploadFolderWasResolvedEvent`: the folder to use instead, `None`
/// to keep the resolved one (`$event->getUploadFolder() ?? $uploadFolder`).
pub type UploadFolderListener<'l> = &'l dyn Fn(Option<&Folder>) -> Option<Folder>;

/// `resolveFolder()`: missing and inaccessible folders count as not configured.
fn resolve_folder(fal: &Fal, path: &str) -> Result<Option<Folder>, Error> {
    if path.is_empty() || path == "0" {
        return Ok(None);
    }
    match factory::get_folder_object_from_combined_identifier(fal, path) {
        Ok(folder) => Ok(Some(folder)),
        Err(error)
            if error.is(class::FOLDER_DOES_NOT_EXIST)
                || error.is(class::INSUFFICIENT_FOLDER_ACCESS_PERMISSIONS) =>
        {
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

/// `getDefaultUploadFolderForUser()` for `options.defaultUploadFolder` of the user TSconfig.
pub fn for_user(fal: &Fal, user_ts_config_folder: &str) -> Result<Option<Folder>, Error> {
    resolve_folder(fal, user_ts_config_folder)
}

/// `getDefaultUploadFolderForPage()` for `options.defaultUploadFolder` of the page TSconfig.
pub fn for_page(fal: &Fal, page_ts_config_folder: &str) -> Result<Option<Folder>, Error> {
    resolve_folder(fal, page_ts_config_folder)
}

/// `getDefaultUploadFolder()`: the default folder of the default storage, otherwise of the first
/// writable storage of the user (`getFileStorages()`) whose default folder the user may write to.
fn default_folder_of_storages(
    fal: &Fal,
    storages: &[Rc<ResourceStorage>],
) -> Result<Option<Folder>, Error> {
    let mut folder = None;
    for storage in storages {
        if storage.is_default() && storage.is_writable() {
            match storage.default_folder(fal) {
                Ok(candidate) => {
                    if candidate.check_action_permission(fal, "write")? {
                        folder = Some(candidate);
                    }
                }
                Err(error) if error.is(class::RESOURCE) => {}
                Err(error) => return Err(error),
            }
            break;
        }
    }
    if folder.is_none() {
        for storage in storages {
            if !storage.is_writable() {
                continue;
            }
            match storage.default_folder(fal) {
                Ok(candidate) => {
                    if candidate.check_action_permission(fal, "write")? {
                        folder = Some(candidate);
                        break;
                    }
                }
                Err(error) if error.is(class::RESOURCE) => {}
                Err(error) => return Err(error),
            }
        }
    }
    Ok(folder)
}

/// `resolve()`: the folder of the page TSconfig, of the user TSconfig, of the listener, or the
/// default folder of the user's storages.
pub fn resolve(
    fal: &Fal,
    user_ts_config_folder: &str,
    page_ts_config_folder: Option<&str>,
    storages: &[Rc<ResourceStorage>],
    listener: Option<UploadFolderListener<'_>>,
) -> Result<Option<Folder>, Error> {
    let mut folder = for_user(fal, user_ts_config_folder)?;
    if let Some(page) = for_page(fal, page_ts_config_folder.unwrap_or_default())? {
        folder = Some(page);
    }
    if let Some(listener) = listener
        && let Some(replaced) = listener(folder.as_ref())
    {
        folder = Some(replaced);
    }
    if folder.is_none() {
        folder = default_folder_of_storages(fal, storages)?;
    }
    Ok(folder)
}
