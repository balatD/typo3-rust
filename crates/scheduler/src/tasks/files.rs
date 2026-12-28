//! `FileStorageIndexingTask`, `FileStorageExtractionTask` and `RecyclerGarbageCollectionTask`.

use std::rc::Rc;

use typo3_extbase::command::CommandContext;
use typo3_extbase::{Error, Result};
use typo3_fluid_typo3::php::{get, to_int};
use typo3_php::Array;
use typo3_resource::index::indexer;
use typo3_resource::{Fal, FilterMode, Folder, ResourceStorage, folder_role, storage_repository};

use super::{array, failed, int, value};
use crate::task::{Task, TaskClass};

/// Runs the function with the storage of the task, whose permissions are not checked meanwhile. `None`
/// without a storage.
fn with_storage<T>(
    class: &str,
    code: i64,
    task: &Task,
    context: &CommandContext,
    run: impl FnOnce(&Fal, &Rc<ResourceStorage>) -> T,
) -> Result<Option<T>> {
    let uid = get(&task.parameters, "file_storage").map_or(0, to_int);
    if uid <= 0 {
        return Ok(None);
    }
    let files = context.extbase.services().files()?;
    let fal = files.fal();
    let Some(storage) = storage_repository::find_by_uid(&fal, uid)? else {
        let what = "misconfiguration: \"Storage to index\" must be an existing storage.";
        return failed(class, code, what);
    };
    // TYPO3 goes on, with the root of the server as the folder of the storage
    if !storage.is_online(&fal) {
        return failed(class, 0, format!("the storage {uid} is offline"));
    }
    let checks = storage.evaluate_permissions();
    storage.set_evaluate_permissions(false);
    let result = run(&fal, &storage);
    storage.set_evaluate_permissions(checks);
    Ok(Some(result))
}

pub(super) struct Indexing;

impl TaskClass for Indexing {
    fn parameters(&self, _: &Array, given: &Array) -> Array {
        let storage = value(given, "storageUid", "file_storage").cloned();
        // The default of a new task is not that of a stored one
        let default = if given.is_empty() { -1 } else { 0 };
        array([("file_storage", storage.unwrap_or(default.into()))])
    }

    fn execute(&self, task: &Task, context: &CommandContext) -> Result<bool> {
        let class = "FileStorageIndexingTask";
        let result = with_storage(class, 1615020908, task, context, |fal, storage| {
            indexer::process_changes_in_storages(fal, storage)
        })?;
        result.transpose()?;
        Ok(true)
    }
}

pub(super) struct Extraction;

impl TaskClass for Extraction {
    fn parameters(&self, _: &Array, given: &Array) -> Array {
        let count = int(given, "maxFileCount", "max_file_count", 100);
        array([
            (
                "file_storage",
                int(given, "storageUid", "file_storage", -1).into(),
            ),
            ("max_file_count", count.into()),
        ])
    }

    fn execute(&self, task: &Task, context: &CommandContext) -> Result<bool> {
        let count = int(&task.parameters, "", "max_file_count", 100);
        let class = "FileStorageExtractionTask";
        let result = with_storage(class, 1615020909, task, context, |fal, storage| {
            indexer::run_metadata_extraction(fal, storage, count)
        })?;
        match result {
            None => Ok(false),
            Some(Ok(())) => Ok(true),
            // An exception only makes the task fail, others are errors of the port
            Some(Err(error)) => match Error::from(error) {
                Error::Exception(_) => Ok(false),
                error => Err(error),
            },
        }
    }
}

pub(super) struct RecyclerGarbageCollection;

impl TaskClass for RecyclerGarbageCollection {
    fn parameters(&self, _: &Array, given: &Array) -> Array {
        let days = int(given, "numberOfDays", "number_of_days", 0);
        array([("number_of_days", days.into())])
    }

    fn execute(&self, task: &Task, context: &CommandContext) -> Result<bool> {
        let files = context.extbase.services().files()?;
        let fal = files.fal();
        let mut recyclers = Vec::new();
        for storage in storage_repository::find_all(&fal)? {
            if storage.is_browsable(&fal) {
                find_recyclers(&fal, &storage, &mut recyclers)?;
            }
        }
        let days = int(&task.parameters, "", "number_of_days", 0);
        let before = context.extbase.services().exec_time() - days * 86400;
        let mut is_success = true;
        for recycler in recyclers {
            is_success &= clean_up(&fal, &recycler, before, 0)?;
        }
        Ok(is_success)
    }
}

/// `findRecyclerFolders()`: at any depth, but not in processing folders and not in recyclers.
fn find_recyclers(
    fal: &Fal,
    storage: &Rc<ResourceStorage>,
    recyclers: &mut Vec<Folder>,
) -> Result<()> {
    let root = storage.root_level_folder(false);
    let mut open = vec![root.identifier().to_string()];
    while let Some(identifier) = open.pop() {
        for identifier in storage.folder_identifiers_in_folder(fal, &identifier, true, false)? {
            let name = typo3_php::standard::basename(&identifier).to_string();
            let folder = Folder::new(storage.clone(), &identifier, &name);
            match folder.role(fal)?.as_str() {
                folder_role::RECYCLER => recyclers.push(folder),
                folder_role::PROCESSING => {}
                _ => open.push(identifier),
            }
        }
    }
    Ok(())
}

/// `cleanupRecycledFiles()`: files that are older than `before`, and folders that are empty then. A file in a
/// folder counts as recycled with that folder. What cannot be removed stays, and the task fails.
fn clean_up(fal: &Fal, folder: &Folder, before: i64, recycled_at: i64) -> Result<bool> {
    let mut is_success = true;
    let storage = folder.storage();
    let filters = FilterMode::UseOwnAndStorageFilters;
    for file in folder.files(fal, 0, 0, filters, false, "", false)?.values() {
        let remove = || -> Result<()> {
            let times = ["mtime", "ctime"];
            let info = storage.file_info_by_identifier(fal, &file.identifier(), &times)?;
            let time = |name: &str| get(&info, name).map_or(0, to_int);
            if before > recycled_at.max(time("mtime")).max(time("ctime")) {
                file.delete(fal)?;
            }
            Ok(())
        };
        is_success &= is_done(remove())?;
    }
    for subfolder in folder.subfolders(fal, 0, 0, filters, false)?.values() {
        let recycled_at = recycled_at.max(subfolder.creation_time(fal)?);
        is_success &= clean_up(fal, subfolder, before, recycled_at)?;
        let remove = || -> Result<()> {
            let is_empty = subfolder.file_count(fal, false)? == 0
                && subfolder.subfolders(fal, 0, 0, filters, false)?.is_empty();
            if is_empty {
                subfolder.delete(fal, true)?;
            }
            Ok(())
        };
        is_success &= is_done(remove())?;
    }
    Ok(is_success)
}

/// Whether nothing was thrown that the original catches.
fn is_done(result: Result<()>) -> Result<bool> {
    match result {
        Ok(()) => Ok(true),
        Err(Error::Exception(error)) if !typo3_extbase::is_php_error(&error.class) => Ok(false),
        Err(error) => Err(error),
    }
}
