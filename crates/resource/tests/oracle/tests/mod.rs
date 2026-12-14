//! The translations of the recorded upstream tests, by group.

use super::TestFn;

mod common;
mod imaging;
mod local_driver;
mod misc;
mod resource_storage;
mod storage_repository;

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
        "ProcessedFile" | "Unit-ProcessedFile" | "OnlineMedia-PreviewProcessing" | "Unit-GraphicalFunctions" | "Unit-ImageProcessingInstructions"
        | "Unit-Dimension" | "Unit-ImageDimension" | "Unit-CropVariantCollection" | "Unit-CropVariant" | "Unit-Area" => imaging::tests(group),
        _ => Vec::new(),
    }
}
