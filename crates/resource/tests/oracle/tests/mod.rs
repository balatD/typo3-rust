//! The translations of the recorded upstream tests, by group.

use super::TestFn;

mod common;
mod local_driver;
mod resource_storage;
mod storage_repository;

/// Upstream test method → translation.
pub fn translations(group: &str) -> Vec<(&'static str, TestFn)> {
    match group {
        "ResourceStorage" => resource_storage::tests(),
        "StorageRepository" => storage_repository::tests(),
        "LocalDriver" => local_driver::tests(),
        _ => Vec::new(),
    }
}
