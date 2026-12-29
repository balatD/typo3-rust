//! The core listeners of the resource events: `SvgEventListener`, `FileDeletionAspect`,
//! `SynchronizeFolderRelations` and the cache tag flushing of `frontend.cache.autoTagging`.

use std::rc::Rc;

use typo3_database::{Restriction, Row};

use crate::file::{AnyFile, File};
use crate::folder::{FilterMode, Folder};
use crate::processing::repository as processed_files;
use crate::values::{int_at, string_at};
use crate::{Error, Fal, index};

/// `SvgSanitizer::sanitizeContent()`.
fn sanitize_svg(contents: &[u8]) -> Result<Vec<u8>, Error> {
    let sanitized = typo3_svg::sanitize_content(contents, false, false);
    // The commands of the backend refuse the file with a message then
    let sanitized = sanitized.map_err(|what| {
        let message = format!("The file cannot be sanitized: {}", what.0);
        Error::exception(crate::class::RUNTIME, 0, message)
    })?;
    Ok(sanitized.into_bytes())
}

/// `FlushCacheTagForFile`/`FlushCacheTagForFolder` with `frontend.cache.autoTagging`.
fn flush_files(fal: &Fal, uids: impl IntoIterator<Item = i64>) {
    flush_tags(
        fal,
        uids.into_iter()
            .map(|uid| format!("sys_file_{uid}"))
            .collect(),
    );
}

/// `FlushCacheTagForMetaData`.
pub(crate) fn flush_metadata(fal: &Fal, file_uid: i64, metadata_uid: Option<i64>) {
    let mut tags = vec![format!("sys_file_{file_uid}")];
    tags.extend(metadata_uid.map(|uid| format!("sys_file_metadata_{uid}")));
    flush_tags(fal, tags);
}

fn flush_tags(fal: &Fal, tags: Vec<String>) {
    if let Some(caches) = fal
        .page_caches
        .filter(|_| fal.configuration.auto_tagging && !tags.is_empty())
    {
        caches.flush_by_tags(&tags);
    }
}

/// `BeforeFileAddedEvent`: `SvgEventListener::beforeFileAdded()`.
pub fn before_file_added(fal: &Fal, local_path: &str) -> Result<(), Error> {
    if crate::mime::is_svg_path(fal, local_path)? {
        let Ok(contents) = fal.fs().read(local_path) else {
            return Ok(());
        };
        let sanitized = sanitize_svg(&contents)?;
        if sanitized != contents {
            // The original goes on with a warning and the file as it is
            fal.fs().write(local_path, &sanitized).map_err(|error| {
                Error::unsupported(format!(
                    "sanitizing {local_path}, which is read-only ({error})"
                ))
            })?;
        }
    }
    Ok(())
}

/// The original sanitizes contents that are already stored. Those it can read and this port cannot must not get
/// that far.
pub fn check_contents(fal: &Fal, file: &AnyFile, contents: &[u8]) -> Result<(), Error> {
    if crate::mime::is_svg_file(fal, file)? || crate::mime::is_svg_content(contents) {
        sanitize_svg(contents)?;
    }
    Ok(())
}

/// `BeforeFileReplacedEvent`: `SvgEventListener::beforeFileReplaced()`.
pub fn before_file_replaced(fal: &Fal, local_path: &str) -> Result<(), Error> {
    before_file_added(fal, local_path)
}

/// `AfterFileContentsSetEvent`: `SvgEventListener::afterFileContentsSet()`, cache tags.
pub fn after_file_contents_set(fal: &Fal, file: &AnyFile, contents: &[u8]) -> Result<(), Error> {
    if crate::mime::is_svg_file(fal, file)? {
        let sanitized = sanitize_svg(contents)?;
        if sanitized != contents {
            file.storage().set_file_contents(fal, file, &sanitized)?;
        }
    }
    flush_files(fal, [file.uid()]);
    Ok(())
}

/// `AfterFileAddedEvent`: `FileDeletionAspect::cleanupProcessedFilesPostFileAdd()`.
pub fn after_file_added(fal: &Fal, file: &Rc<File>) -> Result<(), Error> {
    cleanup_processed_files(fal, file)
}

/// `AfterFileReplacedEvent`: `FileDeletionAspect::cleanupProcessedFilesPostFileReplace()`, cache
/// tags.
pub fn after_file_replaced(fal: &Fal, file: &AnyFile) -> Result<(), Error> {
    if let AnyFile::File(file) = file {
        cleanup_processed_files(fal, file)?;
    }
    flush_files(fal, [file.uid()]);
    Ok(())
}

/// `AfterFileMovedEvent`: `FileDeletionAspect::cleanupProcessedFilesPostFileMove()`, cache tags.
pub fn after_file_moved(fal: &Fal, file: &AnyFile, original_folder: &Folder) -> Result<(), Error> {
    if file.storage().uid() != original_folder.storage().uid()
        && let AnyFile::File(file) = file
    {
        cleanup_processed_files(fal, file)?;
    }
    flush_files(fal, [file.uid()]);
    Ok(())
}

/// `AfterFileRenamedEvent`: cache tags.
pub fn after_file_renamed(fal: &Fal, file: &AnyFile) {
    flush_files(fal, [file.uid()]);
}

/// `AfterFileDeletedEvent`: `FileDeletionAspect::removeFromRepositoryAfterFileDeleted()`, cache
/// tags.
pub fn after_file_deleted(fal: &Fal, file: &AnyFile) -> Result<(), Error> {
    remove_from_repository(fal, file)?;
    flush_files(fal, [file.uid()]);
    Ok(())
}

/// `FileDeletionAspect::removeFromRepository()`.
fn remove_from_repository(fal: &Fal, file: &AnyFile) -> Result<(), Error> {
    match file {
        AnyFile::File(file) => {
            cleanup_processed_files(fal, file)?;
            cleanup_category_references(fal, file)?;
            index::file_index_repository::remove(fal, file.uid())?;
            index::metadata_repository::remove_by_file_uid(fal, file.uid())?;
            let mut identifiers = Row::new();
            identifiers.insert("uid_local".into(), file.uid().into());
            fal.connection.delete("sys_file_reference", &identifiers)?;
        }
        AnyFile::Processed(processed) => processed_files::remove(fal, processed)?,
    }
    Ok(())
}

/// `FileDeletionAspect::cleanupCategoryReferences()`.
fn cleanup_category_references(fal: &Fal, file: &Rc<File>) -> Result<(), Error> {
    let metadata = file.metadata(fal)?;
    let uid = if crate::values::get(&metadata, "_ORIG_uid").is_some_and(|value| !value.is_null()) {
        int_at(&metadata, "_ORIG_uid")
    } else {
        int_at(&metadata, "uid")
    };
    if uid <= 0 {
        return Ok(());
    }
    let mut identifiers = Row::new();
    identifiers.insert("uid_foreign".into(), uid.into());
    identifiers.insert("tablenames".into(), "sys_file_metadata".into());
    fal.connection
        .delete("sys_category_record_mm", &identifiers)?;
    Ok(())
}

/// `FileDeletionAspect::cleanupProcessedFiles()`.
fn cleanup_processed_files(fal: &Fal, file: &Rc<File>) -> Result<(), Error> {
    for processed in processed_files::find_all_by_original_file(fal, file)? {
        if processed.exists(fal)? {
            processed.delete(fal, true)?;
        }
        remove_from_repository(fal, &AnyFile::Processed(processed))?;
    }
    Ok(())
}

/// `BeforeFolderMovedEvent` for a folder with these files.
pub fn before_folder_moved(fal: &Fal, files: impl IntoIterator<Item = i64>) {
    flush_files(fal, files);
}

/// A message of the flash message queue (`FlashMessageService`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlashMessage {
    pub message: String,
    pub title: String,
    /// `ContextualFeedbackSeverity` value.
    pub severity: i64,
    pub store_in_session: bool,
}

/// `AfterFolderRenamedEvent`: `SynchronizeFolderRelations` (file collections and file mounts).
pub fn after_folder_renamed(fal: &Fal, folder: &Folder, source: &Folder) -> Result<(), Error> {
    synchronize_file_collections_after_rename(fal, folder, source)?;
    synchronize_filemounts_after_rename(fal, folder, source)?;
    if fal.page_caches.is_some() && fal.configuration.auto_tagging {
        let mode = FilterMode::UseOwnAndStorageFilters;
        let files = folder.files(fal, 0, 0, mode, true, "", false)?;
        flush_files(fal, files.values().map(|file| file.uid()));
    }
    Ok(())
}

/// `SynchronizeFolderRelations::synchronizeFileCollectionsAfterRename()`.
pub fn synchronize_file_collections_after_rename(
    fal: &Fal,
    folder: &Folder,
    source: &Folder,
) -> Result<(), Error> {
    synchronize(
        fal,
        "sys_file_collection",
        "folder_identifier",
        &source.combined_identifier(),
        &folder.combined_identifier(),
        true,
    )
}

/// `SynchronizeFolderRelations::synchronizeFilemountsAfterRename()`.
pub fn synchronize_filemounts_after_rename(
    fal: &Fal,
    folder: &Folder,
    source: &Folder,
) -> Result<(), Error> {
    let storage = source.storage().uid();
    synchronize(
        fal,
        "sys_filemounts",
        "identifier",
        &format!("{storage}:{}", source.identifier()),
        folder.identifier(),
        false,
    )
}

fn synchronize(
    fal: &Fal,
    table: &str,
    field: &str,
    source: &str,
    target: &str,
    collections: bool,
) -> Result<(), Error> {
    let mut query = fal.query_with(&[Restriction::Deleted]);
    let like = fal.connection.quote(&format!("{source}%"));
    let mut conditions = vec![query.expr().like(field, &like)];
    if collections {
        let parameter = query.create_named_parameter("folder");
        conditions.push(query.expr().eq("type", &parameter));
    }
    let condition = query.expr().and(conditions);
    query
        .select(&["uid", field])
        .from(table, None)
        .and_where(condition);
    let rows: Vec<_> = query.fetch_all()?.iter().map(|row| fal.row(row)).collect();
    let mut synchronized = 0;
    for row in rows {
        let value = string_at(&row, field);
        let new_value = if collections {
            replace_prefix(&value, source, target)
        } else {
            let Some((base, path)) = value.split_once(':') else {
                continue;
            };
            let path = replace_prefix(
                path.trim(),
                source.split_once(':').map_or(source, |(_, path)| path),
                target,
            );
            if path.is_empty() {
                continue;
            }
            format!("{}:{path}", base.trim())
        };
        if new_value.is_empty() {
            continue;
        }
        let mut update = fal.query_with(&[Restriction::Deleted]);
        let parameter = update.create_named_parameter(int_at(&row, "uid"));
        let condition = update.expr().eq("uid", &parameter);
        update
            .update(table)
            .set(field, new_value.as_str())
            .and_where(condition);
        synchronized += update.execute_statement()?;
    }
    if synchronized > 0 {
        let label = "LLL:EXT:core/Resources/Private/Language/locallang_misc.xlf:synchronizeFolderRelations.afterFolderRenamed";
        let Some(translate) = &fal.translate else {
            return Err(Error::unsupported(
                "the flash message of synchronized folder relations (LanguageService)",
            ));
        };
        let title = fal
            .tca
            .ctrl(table)
            .and_then(|ctrl| ctrl.get("title"))
            .and_then(|title| title.as_str())
            .map(translate)
            .unwrap_or_default();
        let message = typo3_php::format::sprintf(
            translate(label).as_bytes(),
            &[
                typo3_php::Value::Int(synchronized as i64),
                typo3_php::Value::from(title.as_str()),
            ],
            typo3_php::format::FormatArguments::Variadic,
            &mut typo3_php::Warnings(&mut Vec::new()),
        )
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .unwrap_or_default();
        fal.flash_messages.borrow_mut().push(FlashMessage {
            message,
            title: String::new(),
            severity: 0,
            store_in_session: true,
        });
    }
    Ok(())
}

/// `preg_replace('/^' . preg_quote($source) . '/', $target, $value)`.
fn replace_prefix(value: &str, source: &str, target: &str) -> String {
    match value.strip_prefix(source) {
        Some(rest) => format!("{target}{rest}"),
        None => value.to_string(),
    }
}
