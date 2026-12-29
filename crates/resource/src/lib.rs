//! The file abstraction layer (FAL) of `typo3/sysext/core/Classes/Resource`: storages
//! (`StorageRepository`, `ResourceStorage` with permissions, file mounts and file operations), the
//! `LocalDriver`, files, folders and references (`ResourceFactory`), the file index and metadata
//! (`Indexer`, `FileIndexRepository`, `MetaDataRepository`), search, processed files and the
//! image processing of `core/Classes/Imaging`.
//!
//! State that is global in PHP (`$GLOBALS`, the singletons, their runtime caches) lives in
//! [`Fal`]; every operation takes it as first argument.

pub mod collection;
pub mod config;
pub mod context;
#[cfg(feature = "datahandler")]
pub mod datahandler;
pub mod default_upload_folder;
pub mod driver;
pub mod error;
pub mod event;
pub mod events;
pub mod factory;
pub mod file;
pub mod file_reference;
pub mod file_repository;
pub mod file_utility;
pub mod filter;
pub mod flexform;
pub mod folder;
pub mod fs;
pub mod hash;
pub mod image_info;
pub mod imaging;
pub mod index;
#[cfg(feature = "html")]
pub mod link_service;
pub mod mime;
pub mod online_media;
pub mod processing;
pub mod search;
pub mod storage;
pub mod storage_repository;
pub mod user;
pub mod values;

pub use config::Configuration;
pub use context::{ApplicationType, ExtensionUrl, Fal, Request, User, system_time};
pub use error::{Error, class};
pub use file::{AnyFile, File, FileType};
pub use file_reference::FileReference;
pub use folder::{FilterMode, Folder};
pub use processing::ProcessedFile;
pub use storage::{DuplicationBehavior, ResourceStorage, UploadedFile};

/// `FolderInterface::ROLE_*`.
pub mod folder_role {
    pub const DEFAULT: &str = "default";
    pub const RECYCLER: &str = "recycler";
    pub const PROCESSING: &str = "processing";
    pub const TEMPORARY: &str = "temporary";
    pub const USERUPLOAD: &str = "userupload";
    pub const MOUNT: &str = "mount";
    pub const READONLY_MOUNT: &str = "readonly-mount";
    pub const USER_MOUNT: &str = "user-mount";
}

/// `FileNameValidator` with the configured `fileDenyPattern`.
pub fn file_name_validator(fal: &Fal) -> typo3_core::path::FileNameValidator {
    typo3_core::path::FileNameValidator::new(&fal.configuration.file_deny_pattern)
}
