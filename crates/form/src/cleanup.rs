//! `CleanupFormUploadsService`: the folders of old uploads. The command "form:cleanup:uploads" of
//! the original has no counterpart yet, as the port has no console commands of TYPO3.

use typo3_resource::{Error, Fal, FilterMode, Folder, class, factory};

/// `/^form_[a-f0-9]{40}$/`.
fn is_upload_folder(name: &str) -> bool {
    name.strip_prefix("form_").is_some_and(|hash| {
        let is_hexadecimal = |c: u8| matches!(c, b'0'..=b'9' | b'a'..=b'f');
        hash.len() == 40 && hash.bytes().all(is_hexadecimal)
    })
}

/// `getExpiredFolders()`: the upload folders in these folders that were not changed for `maximum_age`
/// seconds. Folders that cannot be read are left out.
pub fn expired_upload_folders(
    fal: &Fal,
    maximum_age: i64,
    parents: &[&str],
) -> Result<Vec<Folder>, Error> {
    let latest = (fal.clock)() - maximum_age;
    let mut expired = Vec::new();
    for parent in parents {
        let parent = match factory::get_folder_object_from_combined_identifier(fal, parent) {
            Err(error)
                if [
                    class::FOLDER_DOES_NOT_EXIST,
                    class::INSUFFICIENT_FOLDER_ACCESS_PERMISSIONS,
                    class::INVALID_ARGUMENT,
                ]
                .contains(&error.class().unwrap_or_default()) =>
            {
                continue;
            }
            parent => parent?,
        };
        let folders = parent.subfolders(fal, 0, 0, FilterMode::UseOwnAndStorageFilters, false)?;
        for folder in folders.into_values() {
            if is_upload_folder(folder.name()) && folder.modification_time(fal)? < latest {
                expired.push(folder);
            }
        }
    }
    Ok(expired)
}
