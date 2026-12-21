//! FAL for the core hooks and soft reference parsers of `typo3-datahandler`
//! ([`typo3_datahandler::FileStorages`]).

use typo3_datahandler::{FileStorages, StoredFile};

use crate::factory::{self, FileOrFolder};
use crate::file::AnyFile;
use crate::index::indexer;
use crate::user::{self, BackendUserData};
use crate::{Error, Fal};

/// The storages of the user the DataHandler works for; `fal.user` is that user.
pub struct DataHandlerStorages<'f, 'a> {
    pub fal: &'f Fal<'a>,
    pub user: &'f BackendUserData,
}

fn convert(error: Error) -> typo3_datahandler::Error {
    match error {
        Error::Exception {
            class,
            code,
            message,
        } => typo3_datahandler::Error::Exception {
            class,
            code,
            message,
        },
        Error::Result { code, message, .. } => typo3_datahandler::Error::Exception {
            class: crate::class::RESULT.to_string(),
            code,
            message,
        },
        Error::Database(message) => typo3_datahandler::Error::Database(message),
        Error::Unsupported(what) => typo3_datahandler::Error::Unsupported(what),
    }
}

fn stored(file: &AnyFile) -> StoredFile {
    StoredFile {
        uid: file.uid(),
        storage: file.storage().uid(),
        identifier: file.identifier(),
        name: file.name(),
    }
}

impl FileStorages for DataHandlerStorages<'_, '_> {
    fn retrieve_file_or_folder(
        &self,
        input: &str,
    ) -> Result<Option<StoredFile>, typo3_datahandler::Error> {
        match factory::retrieve_file_or_folder_object(self.fal, input).map_err(convert)? {
            Some(FileOrFolder::File(file)) => Ok(Some(stored(&file))),
            Some(FileOrFolder::Folder(_)) | None => Ok(None),
        }
    }

    fn file_by_combined_identifier(
        &self,
        identifier: &str,
    ) -> Result<Option<StoredFile>, typo3_datahandler::Error> {
        Ok(
            factory::get_file_object_from_combined_identifier(self.fal, identifier)
                .map_err(convert)?
                .map(|file| stored(&file)),
        )
    }

    fn uses_disallowed_file_mount(
        &self,
        file_uid: i64,
        action: &str,
    ) -> Result<bool, typo3_datahandler::Error> {
        let file = factory::get_file_object(self.fal, file_uid, None).map_err(convert)?;
        let storage_uid = file.storage().uid();
        for storage in user::file_storages(self.fal, self.user).map_err(convert)? {
            if storage.uid() == storage_uid {
                return Ok(!storage
                    .check_file_action_permission(self.fal, action, &AnyFile::File(file))
                    .map_err(convert)?);
            }
        }
        Ok(false)
    }

    fn check_file_action_permission(
        &self,
        file_uid: i64,
        action: &str,
    ) -> Result<bool, typo3_datahandler::Error> {
        let file = factory::get_file_object(self.fal, file_uid, None).map_err(convert)?;
        file.check_action_permission(self.fal, action)
            .map_err(convert)
    }

    fn update_index_entry(&self, file_uid: i64) -> Result<(), typo3_datahandler::Error> {
        let file = factory::get_file_object(self.fal, file_uid, None).map_err(convert)?;
        indexer::update_index_entry(self.fal, &file.storage(), &file, false).map_err(convert)
    }
}
