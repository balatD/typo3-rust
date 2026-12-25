//! `Core\Resource\Event`: the events for the listeners of extensions. The core's own listeners are
//! in [`crate::events`] and run before them. An error of a listener ends the operation, before
//! anything has changed for the events "before".

use std::rc::Rc;

use typo3_core::{CoreEvent, EventError};

use crate::Error;
use crate::file::{AnyFile, File};
use crate::folder::Folder;
use crate::processing::ProcessedFile;
use crate::storage::{ResourceStorage, UrlResource};

/// A resource whose public address is asked for.
#[derive(Clone)]
pub enum EventResource {
    File(Rc<File>),
    Processed(Rc<ProcessedFile>),
    Folder(Folder),
}

impl From<UrlResource<'_>> for EventResource {
    fn from(resource: UrlResource<'_>) -> Self {
        match resource {
            UrlResource::File(file) => Self::File(file.clone()),
            UrlResource::Processed(file) => Self::Processed(file.clone()),
            UrlResource::Folder(folder) => Self::Folder(folder.clone()),
        }
    }
}

macro_rules! events {
    ($($(#[$doc:meta])* $name:ident { $($(#[$field_doc:meta])* $field:ident: $type:ty,)* })*) => {
        $(
            $(#[$doc])*
            pub struct $name {
                $($(#[$field_doc])* pub $field: $type,)*
            }

            impl CoreEvent for $name {
                const CLASS: &'static str =
                    concat!("TYPO3\\CMS\\Core\\Resource\\Event\\", stringify!($name));
            }
        )*
    };
}

events! {
    /// Dispatched before a file is added to a storage and before the permissions are checked.
    BeforeFileAddedEvent {
        /// `setFileName()`.
        file_name: String,
        source_file_path: String,
        target_folder: Folder,
        storage: Rc<ResourceStorage>,
    }
    AfterFileAddedEvent {
        file: Rc<File>,
        folder: Folder,
    }
    BeforeFileContentsSetEvent {
        file: AnyFile,
        content: Vec<u8>,
    }
    BeforeFileCopiedEvent {
        file: AnyFile,
        folder: Folder,
    }
    BeforeFileCreatedEvent {
        file_name: String,
        folder: Folder,
    }
    BeforeFileDeletedEvent {
        file: AnyFile,
    }
    BeforeFileMovedEvent {
        file: AnyFile,
        folder: Folder,
        target_file_name: String,
    }
    BeforeFileRenamedEvent {
        file: AnyFile,
        target_file_name: String,
    }
    BeforeFileReplacedEvent {
        file: AnyFile,
        local_file_path: String,
    }
    BeforeFolderAddedEvent {
        parent_folder: Folder,
        folder_name: String,
    }
    BeforeFolderCopiedEvent {
        folder: Folder,
        target_parent_folder: Folder,
        target_folder_name: String,
    }
    BeforeFolderDeletedEvent {
        folder: Folder,
    }
    BeforeFolderMovedEvent {
        folder: Folder,
        target_parent_folder: Folder,
        target_folder_name: String,
    }
    BeforeFolderRenamedEvent {
        folder: Folder,
        target_name: String,
    }
    /// Dispatched when a storage was read, before anything uses it.
    AfterResourceStorageInitializationEvent {
        /// `setStorage()`.
        storage: Rc<ResourceStorage>,
    }
    GeneratePublicUrlForResourceEvent {
        resource: EventResource,
        storage: Rc<ResourceStorage>,
        /// `setPublicUrl()`: instead of the address of the storage.
        public_url: Option<String>,
    }
}

impl From<EventError> for Error {
    fn from(error: EventError) -> Self {
        match error.into_exception() {
            Ok((class, code, message)) => Self::exception(&class, code, message),
            Err(what) => Self::Unsupported(what),
        }
    }
}
