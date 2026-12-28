//! Writing form definitions to the folder of an extension.

use typo3_extbase::Result;

use super::{ExtensionStorage, StorageAdapter, has_valid_file_extension, persistence_error, yaml};
use crate::data::FormData;

fn real_path(storage: &ExtensionStorage<'_>, identifier: &str) -> std::path::PathBuf {
    let fluid = storage.forms.extbase.services().fluid();
    let path = storage.absolute_path(identifier);
    fluid.services().environment.real_path(&path)
}

pub(super) fn write(
    storage: &ExtensionStorage<'_>,
    identifier: &str,
    data: &FormData,
    _: Option<i64>,
) -> Result<String> {
    let failed = |code, reason: &str| {
        let message = format!("The file \"{identifier}\" could not be saved{reason}");
        Err(persistence_error(code, message))
    };
    if !has_valid_file_extension(identifier) {
        return failed(1764879569, ".");
    }
    if !storage.is_saving_allowed()? {
        let message = "Save to extension paths is not allowed.";
        return Err(persistence_error(1764879520, message));
    }
    if !storage.is_within_accessible_folders(identifier)? {
        return failed(
            1484073571,
            ". Please check your configuration option \"persistenceManager.allowedExtensionPaths\"",
        );
    }
    let path = real_path(storage, identifier);
    let old = std::fs::read(&path).unwrap_or_default();
    let old = String::from_utf8_lossy(&old);
    let content = yaml::with_header(old.split_inclusive('\n'), data.to_array());
    if std::fs::write(&path, content).is_err() {
        return failed(
            1764879589,
            ": Check that the file exists and can be written.",
        );
    }
    Ok(identifier.to_owned())
}

pub(super) fn delete(storage: &ExtensionStorage<'_>, identifier: &str) -> Result<()> {
    let refused = |code, reason: &str| {
        let message = format!("The file \"{identifier}\" could not be removed.{reason}");
        Err(persistence_error(code, message))
    };
    if !has_valid_file_extension(identifier) {
        return refused(1764879609, "");
    }
    if !storage.exists(identifier)? {
        return refused(1764879543, "");
    }
    if !storage.is_deleting_allowed()? {
        return refused(1472239536, "");
    }
    if !storage.is_within_accessible_folders(identifier)? {
        return refused(
            1484073878,
            " Please check your configuration option \"persistenceManager.allowedExtensionPaths\"",
        );
    }
    // unlink() only warns
    let _ = std::fs::remove_file(real_path(storage, identifier));
    Ok(())
}
