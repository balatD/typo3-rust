//! The translations of the recorded upstream tests, by group.

use super::TestFn;

mod common;
mod imaging;
mod index;
mod local_driver;
mod misc;
mod resource_storage;
mod storage_repository;
mod unit;
mod upload_folder;

/// Upstream test method → translation.
pub fn translations(group: &str) -> Vec<(&'static str, TestFn)> {
    match group {
        "ResourceStorage" => resource_storage::tests(),
        "StorageRepository" => storage_repository::tests(),
        "LocalDriver" => local_driver::tests(),
        "FileRepository" => misc::file_repository(),
        "MimeTypeCompatibilityTypeGuesser" => misc::mime_type_compatibility_type_guesser(),
        "SynchronizeFolderRelations" => misc::synchronize_folder_relations(),
        "ResourceStorageMoveFile" => misc::resource_storage_move_file(),
        "Index-FileIndexRepository" => index::file_index_repository(),
        "Index-Indexer" => index::indexer(),
        "Index-MetaDataRepository" => index::metadata_repository(),
        "Search-FileSearchQuery" => index::file_search_query(),
        "Service-ResourceConsistencyService" => index::resource_consistency_service(),
        "Unit-FileNameValidator" => unit::file_name_validator(),
        "Unit-FileNameFilter" => unit::file_name_filter(),
        "Unit-FileExtensionFilter" => unit::file_extension_filter(),
        "Unit-AbstractHierarchicalFilesystemDriver" => {
            unit::abstract_hierarchical_filesystem_driver()
        }
        "Unit-AbstractDriver" => unit::abstract_driver(),
        "DefaultUploadFolderResolver" => upload_folder::tests(),
        "ProcessedFile"
        | "Unit-ProcessedFile"
        | "OnlineMedia-PreviewProcessing"
        | "Unit-GraphicalFunctions"
        | "Unit-ImageProcessingInstructions"
        | "Unit-Dimension"
        | "Unit-ImageDimension"
        | "Unit-CropVariantCollection"
        | "Unit-CropVariant"
        | "Unit-Area" => imaging::tests(group),
        _ => Vec::new(),
    }
}
