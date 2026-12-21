//! `FileRepositoryTest`, `MimeTypeCompatibilityTypeGuesserTest`, `SynchronizeFolderRelationsTest`
//! and `ResourceStorageMoveFileTest` of `Functional\Resource`.

use std::rc::Rc;

use serde_json::Value as Json;
use typo3_php::Value;
use typo3_resource::file::{AnyFile, File};
use typo3_resource::storage::DuplicationBehavior;
use typo3_resource::{
    ApplicationType, Fal, Folder, Request, events, file_repository, mime, storage_repository,
};

use super::common::{arr, local_driver, storage};
use crate::oracle::{Failure, Instance, Outcome, TestFn};
use crate::{check, check_eq};

pub fn file_repository() -> Vec<(&'static str, TestFn)> {
    vec![
        (
            "findByRelationReturnsReferenceOfMovedRecordOnlyOnceInWorkspace",
            find_by_relation_moved_record_in_workspace,
        ),
        (
            "findByRelationFindsReferencesByStoredFieldNameOutsideFrontend",
            find_by_relation_stored_field_name,
        ),
        (
            "findByRelationHonoursCustomFieldNameMappingOfTcaColumnOutsideFrontend",
            find_by_relation_custom_field_name,
        ),
        (
            "findByRelationIncludesHiddenFlexFormReferencesOutsideFrontend",
            find_by_relation_hidden_flex_form,
        ),
        (
            "findByRelationOmitsHiddenFlexFormReferencesInFrontend",
            find_by_relation_hidden_flex_form_in_frontend,
        ),
        (
            "findByRelationThrowsExceptionForUnknownTableOutsideFrontend",
            find_by_relation_unknown_table,
        ),
    ]
}

pub fn mime_type_compatibility_type_guesser() -> Vec<(&'static str, TestFn)> {
    vec![(
        "containerMimeTypeIsMappedByFileExtension",
        container_mime_type_is_mapped,
    )]
}

pub fn synchronize_folder_relations() -> Vec<(&'static str, TestFn)> {
    vec![
        (
            "synchronizeFilemountsAfterRenameTest",
            synchronize_filemounts,
        ),
        (
            "synchronizeFileCollectionsAfterRenameTest",
            synchronize_file_collections,
        ),
    ]
}

pub fn resource_storage_move_file() -> Vec<(&'static str, TestFn)> {
    vec![
        (
            "moveAndRenameFileKeepCreationDateOfIndexedFile",
            move_and_rename_keep_creation_date,
        ),
        (
            "moveFileToOtherStorageKeepsCreationDateOfIndexedFile",
            move_to_other_storage_keeps_creation_date,
        ),
    ]
}

fn frontend_request() -> Option<Request> {
    Some(Request {
        application: ApplicationType::Frontend,
        entry_script_url: "https://example.com/index.php".into(),
        eid: false,
    })
}

fn reference_uids(fal: &Fal, table: &str, field: &str, uid: i64) -> Result<Vec<i64>, Failure> {
    Ok(
        file_repository::find_by_relation(fal, table, field, uid, None)?
            .iter()
            .map(|reference| reference.uid())
            .collect(),
    )
}

fn find_by_relation_moved_record_in_workspace(t: &Instance, _: &[Json]) -> Outcome {
    let mut fal = t.fal();
    fal.request = frontend_request();
    fal.aspects.borrow_mut().workspace = 1;
    check_eq!(reference_uids(&fal, "tt_content", "image", 30)?.len(), 1);
    Ok(())
}

fn find_by_relation_stored_field_name(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    check_eq!(
        reference_uids(&fal, "tt_content", "settings.file", 40)?,
        vec![42]
    );
    Ok(())
}

fn find_by_relation_custom_field_name(t: &Instance, _: &[Json]) -> Outcome {
    let mut tables = t.tca_tables.clone();
    let config = serde_json::json!({
        "type": "file",
        "foreign_table": "sys_file_reference",
        "foreign_field": "uid_foreign",
        "foreign_sortby": "sorting_foreign",
        "foreign_table_field": "tablenames",
        "foreign_match_fields": {"fieldname": "stored_name", "tablenames": "tt_content"},
    });
    tables["tt_content"]["columns"]["custom_files"] = serde_json::json!({"config": config});
    let tca = typo3_core::Tca::new(tables.as_object().cloned().unwrap_or_default());
    let mut fal = Fal::new(
        &t.connection,
        &tca,
        &t.environment,
        t.configuration.clone(),
        t.start,
    );
    fal.case_sensitive_file_system = true;
    check_eq!(
        reference_uids(&fal, "tt_content", "custom_files", 40)?,
        vec![43]
    );
    Ok(())
}

fn find_by_relation_hidden_flex_form(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    check_eq!(
        reference_uids(&fal, "tt_content", "pi_flexform", 40)?,
        vec![40, 41]
    );
    Ok(())
}

fn find_by_relation_hidden_flex_form_in_frontend(t: &Instance, _: &[Json]) -> Outcome {
    let mut fal = t.fal();
    fal.request = frontend_request();
    check_eq!(
        reference_uids(&fal, "tt_content", "pi_flexform", 40)?,
        vec![40]
    );
    Ok(())
}

fn find_by_relation_unknown_table(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    file_repository::find_by_relation(&fal, "unknown_table", "image", 10, None)?;
    Ok(())
}

fn container_mime_type_is_mapped(t: &Instance, arguments: &[Json]) -> Outcome {
    let fal = t.fal();
    let detected = arguments[0].as_str().unwrap_or_default().to_string();
    let file_name = arguments[1].as_str().unwrap_or_default();
    check_eq!(
        mime::guess_compatible(&fal, Some(detected), file_name),
        arguments[2].as_str().map(str::to_string)
    );
    Ok(())
}

/// The `$GLOBALS['LANG']` of the test (labels of the default language).
fn translate(label: &str) -> String {
    match label {
        "LLL:EXT:core/Resources/Private/Language/locallang_misc.xlf:synchronizeFolderRelations.afterFolderRenamed" => {
            "%d %s records referencing the renamed directory were updated.".into()
        }
        "LLL:EXT:core/Resources/Private/Language/locallang_tca.xlf:sys_filemounts" => {
            "File mount".into()
        }
        "LLL:EXT:core/Resources/Private/Language/locallang_tca.xlf:sys_file_collection" => {
            "File collection".into()
        }
        other => other.into(),
    }
}

fn renamed_event(fal: &Fal, target: &str) -> Result<(Folder, Folder), Failure> {
    let storage = storage(fal, local_driver(""), arr(&[("uid", Value::Int(1))]))?;
    Ok((
        Folder::new(storage.clone(), target, "renamed folder"),
        Folder::new(storage, "/foo/bar/", "some folder"),
    ))
}

fn synchronize(t: &Instance, csv: &str, file_mounts: bool, expected: &str) -> Outcome {
    let mut fal = t.fal();
    fal.translate = Some(Box::new(translate));
    t.import_csv(csv);
    let run = |fal: &Fal, target: &str| -> Outcome {
        let (folder, source) = renamed_event(fal, target)?;
        if file_mounts {
            events::synchronize_filemounts_after_rename(fal, &folder, &source)?;
        } else {
            events::synchronize_file_collections_after_rename(fal, &folder, &source)?;
        }
        Ok(())
    };
    run(&fal, "/foo/bar/")?;
    run(&fal, "/foo/renamed/")?;
    let messages = fal.flash_messages.borrow();
    check!(!messages.is_empty());
    check!(
        messages[0].message.contains(expected),
        "{}",
        messages[0].message
    );
    Ok(())
}

fn synchronize_filemounts(t: &Instance, _: &[Json]) -> Outcome {
    synchronize(
        t,
        "typo3/sysext/core/Tests/Functional/Resource/Fixtures/FilemountsBase.csv",
        true,
        "6 File mount records",
    )
}

fn synchronize_file_collections(t: &Instance, _: &[Json]) -> Outcome {
    synchronize(
        t,
        "typo3/sysext/core/Tests/Functional/Resource/Fixtures/FileCollectionBase.csv",
        false,
        "5 File collection records",
    )
}

const CREATION_DATE: i64 = 1262304000;
const MOVE_BASE: &str = "/instance/resource-storage-move-file-test";

fn move_file_storage(
    t: &Instance,
    fal: &Fal,
) -> Result<Rc<typo3_resource::ResourceStorage>, Failure> {
    let rows = t
        .connection
        .fetch_all(
            "SELECT uid FROM sys_file_storage WHERE name = 'move-file-test'",
            &[],
        )
        .expect("query");
    let uid = rows.first().map(|row| row["uid"].as_int()).unwrap_or(0);
    storage_repository::find_by_uid(fal, uid)?
        .ok_or_else(|| Failure::Assertion("no storage".into()))
}

/// The file indexed with a fixed creation date, as a new object from its row.
fn indexed_file(
    t: &Instance,
    fal: &Fal,
    storage: &Rc<typo3_resource::ResourceStorage>,
) -> Result<Rc<File>, Failure> {
    t.file_put_contents(&format!("{MOVE_BASE}/source/file.txt"), "content");
    let folder = storage.get_folder(fal, "/source/", false)?;
    let Some(AnyFile::File(file)) = storage.file_in_folder(fal, "file.txt", &folder)? else {
        return Err(Failure::Assertion("no file".into()));
    };
    t.connection
        .execute_statement(
            "UPDATE sys_file SET creation_date = :date WHERE uid = :uid",
            &[
                (":date".into(), CREATION_DATE.into()),
                (":uid".into(), file.uid().into()),
            ],
        )
        .expect("update");
    let rows = t
        .connection
        .fetch_all(
            "SELECT * FROM sys_file WHERE uid = :uid",
            &[(":uid".into(), file.uid().into())],
        )
        .expect("query");
    Ok(File::new(
        typo3_resource::values::row_to_array(&rows[0]),
        storage.clone(),
        Default::default(),
    ))
}

fn creation_date(t: &Instance, uid: i64) -> (i64, i64) {
    let rows = t
        .connection
        .fetch_all(
            "SELECT storage, creation_date FROM sys_file WHERE uid = :uid",
            &[(":uid".into(), uid.into())],
        )
        .expect("query");
    (
        rows[0]["storage"].as_int(),
        rows[0]["creation_date"].as_int(),
    )
}

fn move_and_rename_keep_creation_date(t: &Instance, arguments: &[Json]) -> Outcome {
    let fal = t.fal();
    let storage = move_file_storage(t, &fal)?;
    let file = indexed_file(t, &fal, &storage)?;
    if arguments[0].as_str() == Some("move") {
        let target = storage.get_folder(&fal, "/target/", false)?;
        storage.move_file(
            &fal,
            &AnyFile::File(file.clone()),
            &target,
            None,
            DuplicationBehavior::Rename,
        )?;
    } else {
        storage.rename_file(
            &fal,
            &AnyFile::File(file.clone()),
            "renamed.txt",
            DuplicationBehavior::Rename,
        )?;
    }
    check_eq!(creation_date(t, file.uid()).1, CREATION_DATE);
    Ok(())
}

fn move_to_other_storage_keeps_creation_date(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    let storage = move_file_storage(t, &fal)?;
    let target_path = "/instance/resource-storage-move-file-test-target";
    t.mkdir(target_path);
    let outcome = (|| -> Outcome {
        let uid = storage_repository::create_local_storage(
            &fal,
            "move-file-test-target",
            target_path,
            "absolute",
            "",
            false,
        )?;
        let target = storage_repository::find_by_uid(&fal, uid)?
            .ok_or_else(|| Failure::Assertion("no storage".into()))?;
        let file = indexed_file(t, &fal, &storage)?;
        target.move_file(
            &fal,
            &AnyFile::File(file.clone()),
            &target.root_level_folder(true),
            None,
            DuplicationBehavior::Rename,
        )?;
        let (storage_uid, date) = creation_date(t, file.uid());
        check_eq!(storage_uid, target.uid());
        check_eq!(date, CREATION_DATE);
        Ok(())
    })();
    t.rmdir(target_path);
    outcome
}
