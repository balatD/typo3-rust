//! The translations of the recorded upstream tests, by group.

use super::TestFn;

mod common;
mod imaging;
mod local_driver;
mod resource_storage;
mod storage_repository;

/// Upstream test method → translation.
pub fn translations(group: &str) -> Vec<(&'static str, TestFn)> {
    match group {
        "ResourceStorage" => resource_storage::tests(),
        "StorageRepository" => storage_repository::tests(),
        "LocalDriver" => local_driver::tests(),
        "ProcessedFile" | "Unit-ProcessedFile" | "OnlineMedia-PreviewProcessing" | "Unit-GraphicalFunctions" | "Unit-ImageProcessingInstructions"
        | "Unit-Dimension" | "Unit-ImageDimension" | "Unit-CropVariantCollection" | "Unit-CropVariant" | "Unit-Area" => imaging::tests(group),
        _ => Vec::new(),
    }
}
