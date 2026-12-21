//! `Functional\Resource\Index\*`, `Search\FileSearchQueryTest` and
//! `Service\ResourceConsistencyServiceTest`.

use std::rc::Rc;

use serde_json::Value as Json;
use typo3_php::Value;
use typo3_resource::index::{file_index_repository, indexer, metadata_repository};
use typo3_resource::mime::{self, ExceptionItem, ExceptionResource};
use typo3_resource::search::{self, FileSearchDemand};
use typo3_resource::storage::{Consistency, ResourceStorage};
use typo3_resource::values::{int_at, string_at};
use typo3_resource::{Fal, storage_repository};

use super::common::{arr, local_driver, s, storage};
use crate::oracle::{Failure, Instance, Outcome, TestFn};
use crate::{check, check_eq};

const INDEX_FIXTURES: &str = "typo3/sysext/core/Tests/Functional/Resource/Index/Fixtures";

pub fn file_index_repository() -> Vec<(&'static str, TestFn)> {
    vec![
        (
            "findInStorageWithIndexOutstandingExcludesMissingFiles",
            outstanding_excludes_missing,
        ),
        (
            "findInStorageWithIndexOutstandingExcludesAlreadyIndexedFiles",
            outstanding_excludes_indexed,
        ),
    ]
}

pub fn indexer() -> Vec<(&'static str, TestFn)> {
    vec![
        ("processChangesInStoragesIndexesNewFiles", indexes_new_files),
        (
            "processChangesInStoragesUpdatesFilesWithChangedModificationTime",
            updates_changed_files,
        ),
        (
            "processChangesInStoragesMarksDeletedFilesAsMissing",
            marks_deleted_files,
        ),
        (
            "processChangesInStoragesUnmarksReappearingFilesAsMissing",
            unmarks_reappearing_files,
        ),
        (
            "processChangesInStoragesKeepsRecordOfMovedFile",
            keeps_record_of_moved_file,
        ),
        (
            "processChangesInStoragesDoesNotTouchRecordsOfOtherStorages",
            does_not_touch_other_storages,
        ),
    ]
}

pub fn metadata_repository() -> Vec<(&'static str, TestFn)> {
    vec![
        (
            "canUpdateAnExistingFieldWithEmptyValue",
            update_with_empty_value,
        ),
        (
            "canUpdateAnExistingFieldWithNewValue",
            update_with_new_value,
        ),
        ("updateCropsValueToMaximumLengthOfField", update_crops_value),
        (
            "updateCropsMultibyteValueByCharacters",
            update_crops_multibyte_value,
        ),
        (
            "updateKeepsValueWithinMaximumLengthOfField",
            update_keeps_value,
        ),
        (
            "updateCropsMultibyteValueOfTextFieldWithoutSplittingCharacters",
            update_crops_text_field,
        ),
        (
            "createMetaDataRecordCropsValueToMaximumLengthOfField",
            create_crops_value,
        ),
        (
            "copyTranslationsCopiesLiveTranslationsToTargetFile",
            copy_translations_live,
        ),
        (
            "copyTranslationsKeepsExistingTranslationsOfTargetFile",
            copy_translations_keeps_existing,
        ),
    ]
}

pub fn file_search_query() -> Vec<(&'static str, TestFn)> {
    vec![(
        "countMatchesNumberOfFoundFilesWhenIdentifierExistsInMultipleStorages",
        count_matches_found_files,
    )]
}

pub fn resource_consistency_service() -> Vec<(&'static str, TestFn)> {
    vec![
        ("validationSucceeds", validation_succeeds),
        ("validationFails", validation_fails),
        (
            "shallValidateConsidersExceptionItems",
            shall_validate_considers_exception_items,
        ),
    ]
}

/// A storage of which only the uid counts (the mocks of the upstream tests).
fn uid_storage(fal: &Fal, uid: i64) -> Result<Rc<ResourceStorage>, Failure> {
    Ok(storage(
        fal,
        local_driver(""),
        arr(&[("uid", Value::Int(uid))]),
    )?)
}

fn outstanding(t: &Instance, uid: i64, expected: i64) -> Outcome {
    t.import_csv(&format!("{INDEX_FIXTURES}/FilesForIndexOutstanding.csv"));
    let fal = t.fal();
    let storage = uid_storage(&fal, uid)?;
    let result = file_index_repository::find_in_storage_with_index_outstanding(&fal, &storage, -1)?;
    check_eq!(result.len(), 1);
    check_eq!(int_at(&result[0], "uid"), expected);
    Ok(())
}

fn outstanding_excludes_missing(t: &Instance, _: &[Json]) -> Outcome {
    outstanding(t, 1, 1)
}

fn outstanding_excludes_indexed(t: &Instance, _: &[Json]) -> Outcome {
    outstanding(t, 2, 3)
}

const INDEXER_BASE: &str = "/instance/indexer-test";

fn indexer_storage(t: &Instance, fal: &Fal) -> Result<Rc<ResourceStorage>, Failure> {
    let rows = t
        .connection
        .fetch_all(
            "SELECT uid FROM sys_file_storage WHERE name = 'indexer-test'",
            &[],
        )
        .expect("query");
    let uid = rows.first().map(|row| row["uid"].as_int()).unwrap_or(0);
    let storage = storage_repository::find_by_uid(fal, uid)?
        .ok_or_else(|| Failure::Assertion("no storage".into()))?;
    storage.set_evaluate_permissions(false);
    Ok(storage)
}

fn run_indexer(fal: &Fal, storage: &Rc<ResourceStorage>) -> Outcome {
    fal.runtime_cache_flush();
    indexer::process_changes_in_storages(fal, storage)?;
    Ok(())
}

fn records(t: &Instance, storage: &ResourceStorage) -> Vec<(String, typo3_database::Row)> {
    t.connection
        .fetch_all(
            "SELECT * FROM sys_file WHERE storage = :storage ORDER BY identifier ASC",
            &[(":storage".into(), storage.uid().into())],
        )
        .expect("query")
        .into_iter()
        .map(|row| (row["identifier"].as_string(), row))
        .collect()
}

fn record<'r>(
    records: &'r [(String, typo3_database::Row)],
    identifier: &str,
) -> Result<&'r typo3_database::Row, Failure> {
    records
        .iter()
        .find(|(existing, _)| existing == identifier)
        .map(|(_, row)| row)
        .ok_or_else(|| Failure::Assertion(format!("no record {identifier}")))
}

fn indexes_new_files(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    let storage = indexer_storage(t, &fal)?;
    t.file_put_contents(&format!("{INDEXER_BASE}/a.txt"), "a");
    t.mkdir(&format!("{INDEXER_BASE}/sub"));
    t.file_put_contents(&format!("{INDEXER_BASE}/sub/b.txt"), "bb");
    run_indexer(&fal, &storage)?;
    let records = records(t, &storage);
    check_eq!(
        records
            .iter()
            .map(|(identifier, _)| identifier.as_str())
            .collect::<Vec<_>>(),
        vec!["/a.txt", "/sub/b.txt"]
    );
    check_eq!(record(&records, "/a.txt")?["size"].as_int(), 1);
    check_eq!(record(&records, "/sub/b.txt")?["size"].as_int(), 2);
    check_eq!(record(&records, "/a.txt")?["missing"].as_int(), 0);
    Ok(())
}

fn updates_changed_files(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    let storage = indexer_storage(t, &fal)?;
    let path = format!("{INDEXER_BASE}/a.txt");
    t.file_put_contents(&path, "a");
    fal.fs().touch(&path, Some(fal.now() - 100));
    run_indexer(&fal, &storage)?;
    let uid = record(&records(t, &storage), "/a.txt")?["uid"].as_int();
    t.file_put_contents(&path, "changed");
    fal.fs().touch(&path, Some(fal.now()));
    run_indexer(&fal, &storage)?;
    let records = records(t, &storage);
    let record = record(&records, "/a.txt")?;
    check_eq!(record["uid"].as_int(), uid);
    check_eq!(record["size"].as_int(), 7);
    check_eq!(record["sha1"].as_string(), sha1_hex(b"changed"));
    Ok(())
}

fn sha1_hex(data: &[u8]) -> String {
    use sha1::Digest;
    sha1::Sha1::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn marks_deleted_files(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    let storage = indexer_storage(t, &fal)?;
    t.file_put_contents(&format!("{INDEXER_BASE}/a.txt"), "a");
    t.file_put_contents(&format!("{INDEXER_BASE}/b.txt"), "b");
    run_indexer(&fal, &storage)?;
    std::fs::remove_file(t.real(&format!("{INDEXER_BASE}/a.txt"))).expect("unlink");
    run_indexer(&fal, &storage)?;
    let records = records(t, &storage);
    check_eq!(record(&records, "/a.txt")?["missing"].as_int(), 1);
    check_eq!(record(&records, "/b.txt")?["missing"].as_int(), 0);
    Ok(())
}

fn unmarks_reappearing_files(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    let storage = indexer_storage(t, &fal)?;
    let path = format!("{INDEXER_BASE}/a.txt");
    t.file_put_contents(&path, "a");
    run_indexer(&fal, &storage)?;
    std::fs::remove_file(t.real(&path)).expect("unlink");
    run_indexer(&fal, &storage)?;
    t.file_put_contents(&path, "a");
    run_indexer(&fal, &storage)?;
    check_eq!(
        record(&records(t, &storage), "/a.txt")?["missing"].as_int(),
        0
    );
    Ok(())
}

fn keeps_record_of_moved_file(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    let storage = indexer_storage(t, &fal)?;
    t.file_put_contents(&format!("{INDEXER_BASE}/a.txt"), "moved content");
    run_indexer(&fal, &storage)?;
    let uid = record(&records(t, &storage), "/a.txt")?["uid"].as_int();
    t.mkdir(&format!("{INDEXER_BASE}/sub"));
    std::fs::rename(
        t.real(&format!("{INDEXER_BASE}/a.txt")),
        t.real(&format!("{INDEXER_BASE}/sub/a.txt")),
    )
    .expect("rename");
    run_indexer(&fal, &storage)?;
    let records = records(t, &storage);
    check_eq!(
        records
            .iter()
            .map(|(identifier, _)| identifier.as_str())
            .collect::<Vec<_>>(),
        vec!["/sub/a.txt"]
    );
    check_eq!(record(&records, "/sub/a.txt")?["uid"].as_int(), uid);
    check_eq!(record(&records, "/sub/a.txt")?["missing"].as_int(), 0);
    Ok(())
}

fn does_not_touch_other_storages(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    let storage = indexer_storage(t, &fal)?;
    let mut row = typo3_database::Row::new();
    row.insert("storage".into(), (storage.uid() + 1).into());
    row.insert("identifier".into(), "/a.txt".into());
    row.insert("identifier_hash".into(), sha1_hex(b"/a.txt").into());
    row.insert("missing".into(), 0.into());
    t.connection.insert_typed("sys_file", &row).expect("insert");
    t.file_put_contents(&format!("{INDEXER_BASE}/b.txt"), "b");
    run_indexer(&fal, &storage)?;
    let rows = t
        .connection
        .fetch_all(
            "SELECT missing FROM sys_file WHERE storage = :storage",
            &[(":storage".into(), (storage.uid() + 1).into())],
        )
        .expect("query");
    check_eq!(rows[0]["missing"].as_int(), 0);
    Ok(())
}

fn metadata(t: &Instance) -> Fal<'_> {
    t.import_csv(&format!("{INDEX_FIXTURES}/FileWithMetaData.csv"));
    t.fal()
}

fn update_value(t: &Instance, field: &str, value: &str, expected: &str) -> Outcome {
    let fal = metadata(t);
    let result = metadata_repository::update(&fal, 1, &arr(&[(field, s(value))]), None)?;
    check_eq!(string_at(&result, field), expected);
    Ok(())
}

fn update_with_empty_value(t: &Instance, _: &[Json]) -> Outcome {
    update_value(t, "copyright", "", "")
}

fn update_with_new_value(t: &Instance, _: &[Json]) -> Outcome {
    update_value(t, "copyright", "Something New", "Something New")
}

fn update_crops_value(t: &Instance, _: &[Json]) -> Outcome {
    let fal = metadata(t);
    let result =
        metadata_repository::update(&fal, 1, &arr(&[("creator", s(&"a".repeat(300)))]), None)?;
    check_eq!(string_at(&result, "creator"), "a".repeat(255));
    check_eq!(
        string_at(&metadata_repository::find_by_file_uid(&fal, 1)?, "creator"),
        "a".repeat(255)
    );
    Ok(())
}

fn update_crops_multibyte_value(t: &Instance, _: &[Json]) -> Outcome {
    update_value(t, "creator", &"联".repeat(300), &"联".repeat(255))
}

fn update_keeps_value(t: &Instance, _: &[Json]) -> Outcome {
    update_value(t, "creator", &"联".repeat(255), &"联".repeat(255))
}

fn update_crops_text_field(t: &Instance, _: &[Json]) -> Outcome {
    let fal = metadata(t);
    let value = "联".repeat(30000);
    metadata_repository::update(&fal, 1, &arr(&[("alternative", s(&value))]), None)?;
    let stored = string_at(
        &metadata_repository::find_by_file_uid(&fal, 1)?,
        "alternative",
    );
    check!(value.starts_with(&stored));
    Ok(())
}

fn create_crops_value(t: &Instance, _: &[Json]) -> Outcome {
    let fal = metadata(t);
    let result = metadata_repository::create_metadata_record(
        &fal,
        2,
        &arr(&[("creator", s(&"a".repeat(300)))]),
    )?;
    check_eq!(string_at(&result, "creator"), "a".repeat(255));
    Ok(())
}

fn copy_translations(t: &Instance, target: i64) -> Outcome {
    t.import_csv(&format!("{INDEX_FIXTURES}/FilesWithTranslatedMetaData.csv"));
    let fal = t.fal();
    metadata_repository::copy_translations(&fal, 1, target)?;
    Ok(())
}

fn copy_translations_live(t: &Instance, _: &[Json]) -> Outcome {
    copy_translations(t, 2)
}

fn copy_translations_keeps_existing(t: &Instance, _: &[Json]) -> Outcome {
    copy_translations(t, 3)
}

fn count_matches_found_files(t: &Instance, _: &[Json]) -> Outcome {
    let mut fal = t.fal();
    t.backend_user(&mut fal, 1);
    for (uid, storage) in [(1, 1), (2, 2), (3, 1)] {
        let identifier = if uid == 3 {
            "/unique-needle.txt"
        } else {
            "/needle.txt"
        };
        let mut row = typo3_database::Row::new();
        row.insert("uid".into(), uid.into());
        row.insert("storage".into(), storage.into());
        row.insert("identifier".into(), identifier.into());
        row.insert(
            "identifier_hash".into(),
            sha1_hex(identifier.as_bytes()).into(),
        );
        row.insert("folder_hash".into(), sha1_hex(b"/").into());
        row.insert("name".into(), identifier.trim_start_matches('/').into());
        row.insert("missing".into(), 0.into());
        t.connection.insert_typed("sys_file", &row).expect("insert");
        let mut metadata = typo3_database::Row::new();
        metadata.insert("uid".into(), uid.into());
        metadata.insert("file".into(), uid.into());
        t.connection
            .insert_typed("sys_file_metadata", &metadata)
            .expect("insert");
    }
    let demand = FileSearchDemand::for_search_term("needle");
    let count = search::count_files(&fal, &demand)?;
    let found = search::query_rows(&fal, &demand)?;
    check_eq!(found.len(), 3);
    check_eq!(found.len() as i64, count);
    Ok(())
}

fn validation(t: &Instance, arguments: &[Json]) -> Outcome {
    let fal = t.fal();
    let storage = uid_storage(&fal, 1)?;
    let path = format!("/instance{}", arguments[0].as_str().unwrap_or_default());
    mime::validate(
        &fal,
        &storage,
        Consistency::Path(&path),
        arguments[1].as_str().unwrap_or_default(),
    )?;
    Ok(())
}

fn validation_succeeds(t: &Instance, arguments: &[Json]) -> Outcome {
    validation(t, arguments)
}

fn validation_fails(t: &Instance, arguments: &[Json]) -> Outcome {
    validation(t, arguments)
}

fn shall_validate_considers_exception_items(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    let item = |storage: &Rc<ResourceStorage>| ExceptionItem {
        storage: storage.clone(),
        resource: ExceptionResource::Path("/image.png".into()),
        target_file_name: "target.png".into(),
    };
    let first = uid_storage(&fal, 1)?;
    let second = uid_storage(&fal, 2)?;
    mime::add_exception_item(&fal, item(&first));
    mime::add_exception_item(&fal, item(&second));
    check!(!mime::shall_validate(&fal, &item(&first)));
    check!(!mime::shall_validate(&fal, &item(&second)));
    check!(mime::shall_validate(&fal, &item(&first)));
    check!(mime::shall_validate(&fal, &item(&second)));
    Ok(())
}
