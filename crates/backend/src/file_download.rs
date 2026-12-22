//! `FileDownloadController` of `typo3/cms-filelist` (`file_download`): files and folders as a
//! ZIP archive.

use std::io::{Cursor, Write};
use std::rc::Rc;

use indexmap::IndexMap;
use typo3_frontend::Response;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};
use typo3_resource::factory::{FileOrFolder, retrieve_file_or_folder_object};
use typo3_resource::filter::FileExtensionFilter;
use typo3_resource::{AnyFile, Fal, File, FilterMode, Folder};
use zip::write::SimpleFileOptions;

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::fal::fal_error;
use crate::php::to_string;
use crate::shell::Shell;

/// `FileDownloadController::handleRequest()`.
pub(crate) fn handle_request(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let items = match request
        .body
        .as_ref()
        .and_then(|body| body.get(&Key::from("items")))
    {
        Some(Value::Array(items)) => items.clone(),
        None | Some(Value::Null) => Array::new(),
        Some(item) => [item.clone()].into_iter().collect(),
    };
    if items.is_empty() {
        return Ok(Response::new(400));
    }
    let mut filter = None;
    let ts_config = shell.ts_config()?;
    if let Some(Value::Array(configuration)) =
        ts_config.at(&["options.", "file_list.", "fileDownload."])
        && !configuration.is_empty()
    {
        if !configuration
            .get(&Key::from("enabled"))
            .is_none_or(Value::to_bool)
        {
            return Ok(Response::new(403));
        }
        let list = |name: &str| {
            configuration
                .get(&Key::from(name))
                .map(to_string)
                .unwrap_or_default()
        };
        let mut extensions = FileExtensionFilter::default();
        extensions.set_allowed_file_extensions(&list("allowedFileExtensions"));
        extensions.set_disallowed_file_extensions(&list("disallowedFileExtensions"));
        filter = Some(extensions);
    }
    let fal = crate::fal::fal(&shell)?;
    let fal = &fal.fal;
    let timezone = shell.utility().timezone;
    let archive_error = |error: String| Error::engine(format!("ZipArchive: {error}"));
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let mut files_added = 0;
    for (name, file) in collect_files(fal, &items)? {
        if !file
            .check_action_permission(fal, "read")
            .map_err(fal_error)?
            || filter
                .as_ref()
                .is_some_and(|filter| !filter.is_allowed(&file.extension()))
        {
            continue;
        }
        if matches!(Key::from(name.as_str()), Key::Int(_)) {
            return Err(Error::exception(
                "TypeError",
                0,
                "ZipArchive::addFile(): Argument #2 ($entryname) must be of type string, int given",
            ));
        }
        files_added += 1;
        let path = file.for_local_processing(fal, false).map_err(fal_error)?;
        let contents = fal
            .fs()
            .read(&path)
            .map_err(|error| archive_error(error.to_string()))?;
        let mut options = SimpleFileOptions::default();
        if let Some(time) = fal
            .fs()
            .mtime(&path)
            .and_then(|mtime| archive_time(mtime, timezone))
        {
            options = options.last_modified_time(time);
        }
        archive
            .start_file(name, options)
            .map_err(|error| archive_error(error.to_string()))?;
        archive
            .write_all(&contents)
            .map_err(|error| archive_error(error.to_string()))?;
    }
    if files_added == 0 {
        return Ok(crate::controller::json_response(
            "{\"success\":false,\"status\":\"noFiles\"}",
            200,
        ));
    }
    let archive = archive
        .finish()
        .map_err(|error| archive_error(error.to_string()))?
        .into_inner();
    let time =
        typo3_backend_utility::date::php_date("Y-m-d-His", scope.globals.exec_time, timezone);
    let mut response = Response::new(200)
        .with_header("Content-Type", "application/zip")
        .with_header(
            "Content-Disposition",
            &format!("attachment; filename=typo3_download_{time}.zip"),
        )
        .with_header("Content-Transfer-Encoding", "binary")
        .with_header("Pragma", "no-cache")
        .with_header("Cache-Control", "no-cache, no-store");
    response.binary_body = Some(archive);
    Ok(response)
}

/// The modification time of an archive entry, local time from 1980 on.
fn archive_time(mtime: i64, timezone: typo3_php::datetime::TimeZone) -> Option<zip::DateTime> {
    let time = typo3_backend_utility::date::php_date("Y n j G i s", mtime, timezone);
    let parts: Vec<u16> = time
        .split(' ')
        .filter_map(|part| part.parse().ok())
        .collect();
    let [year, month, day, hour, minute, second] = parts[..] else {
        return None;
    };
    zip::DateTime::from_date_and_time(
        year,
        month as u8,
        day as u8,
        hour as u8,
        minute as u8,
        second as u8,
    )
    .ok()
}

/// `collectFiles()`: the files by their name in the archive.
fn collect_files(fal: &Fal<'_>, items: &Array) -> Result<IndexMap<String, Rc<File>>, Error> {
    let mut files = IndexMap::new();
    for item in items.values() {
        match retrieve_file_or_folder_object(fal, &to_string(item)).map_err(fal_error)? {
            None => {}
            Some(FileOrFolder::Folder(folder)) => {
                if folder.storage().is_fallback_storage() {
                    continue;
                }
                let base = typo3_core::php::dirname(folder.identifier());
                let mut contained = Vec::new();
                files_recursive(fal, &folder, &mut contained)?;
                for file in contained {
                    let identifier = file.identifier();
                    let prefix = typo3_core::path::common_prefix(&[&base, &identifier]);
                    let name = &identifier[prefix.unwrap_or_default().len()..];
                    files.insert(name.to_string(), file);
                }
            }
            Some(FileOrFolder::File(AnyFile::File(file))) => {
                if !file.storage().is_fallback_storage() {
                    files.insert(file.name(), file);
                }
            }
            Some(FileOrFolder::File(AnyFile::Processed(_))) => {
                return Err(Error::unsupported("downloading processed files"));
            }
        }
    }
    Ok(files)
}

/// `getFilesAndFoldersRecursive()`.
fn files_recursive(fal: &Fal<'_>, folder: &Folder, files: &mut Vec<Rc<File>>) -> Result<(), Error> {
    let mode = FilterMode::UseOwnAndStorageFilters;
    let subfolders = folder.subfolders(fal, 0, 0, mode, false);
    for subfolder in subfolders.map_err(fal_error)?.values() {
        files_recursive(fal, subfolder, files)?;
    }
    let own = folder.files(fal, 0, 0, mode, false, "", false);
    files.extend(own.map_err(fal_error)?.into_values());
    Ok(())
}
