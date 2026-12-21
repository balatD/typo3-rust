//! `Functional\Resource\ResourceStorageTest`.

use std::rc::Rc;

use serde_json::Value as Json;
use typo3_php::Value;
use typo3_resource::file::{AnyFile, File};
use typo3_resource::storage::{DuplicationBehavior, ResourceStorage, UploadedFile};
use typo3_resource::{Fal, Folder, storage_repository};

use super::common::{MockDriver, arr, local_driver, s, storage};
use crate::oracle::{Instance, Outcome, TestFn};
use crate::{check, check_eq};

const BASE: &str = "/instance/resource-storage-test";

pub fn tests() -> Vec<(&'static str, TestFn)> {
    vec![
        (
            "addFileFailsIfFileDoesNotExist",
            add_file_fails_if_file_does_not_exist,
        ),
        (
            "getPublicUrlReturnsNullIfStorageIsNotOnline",
            get_public_url_returns_null_if_storage_is_not_online,
        ),
        (
            "markAsTemporaryOfflineDoesNotWriteTheStorageRecord",
            mark_as_temporary_offline_does_not_write_the_storage_record,
        ),
        (
            "temporaryOfflineStateIsSharedAcrossInstancesUntilCachesAreFlushed",
            temporary_offline_state_is_shared,
        ),
        (
            "temporaryOfflineStateExpiresAfterFiveMinutes",
            temporary_offline_state_expires,
        ),
        (
            "offlineStateIsNotPersistedInRegistry",
            offline_state_is_not_persisted_in_registry,
        ),
        (
            "checkFolderPermissionsRespectsFilesystemPermissions",
            check_folder_permissions_respects_filesystem_permissions,
        ),
        (
            "checkUserActionPermissionsAlwaysReturnsTrueIfNoUserPermissionsAreSet",
            check_user_action_permissions_true_without_permissions,
        ),
        (
            "checkUserActionPermissionReturnsFalseIfPermissionIsSetToZero",
            check_user_action_permission_set_to_zero,
        ),
        (
            "checkUserActionPermissionAcceptsArbitrarilyCasedArguments",
            check_user_action_permission_cased,
        ),
        (
            "userActionIsDisallowedIfPermissionIsSetToFalse",
            user_action_disallowed_if_false,
        ),
        (
            "userActionIsDisallowedIfPermissionIsNotSet",
            user_action_disallowed_if_not_set,
        ),
        (
            "metaDataEditIsNotAllowedWhenWhenNoFileMountsAreSet",
            metadata_edit_not_allowed_without_mounts,
        ),
        (
            "getEvaluatePermissionsWhenSetFalse",
            evaluate_permissions_false,
        ),
        (
            "getEvaluatePermissionsWhenSetTrue",
            evaluate_permissions_true,
        ),
        (
            "deleteFolderThrowsExceptionIfFolderIsNotEmptyAndRecursiveDeleteIsDisabled",
            delete_folder_throws_if_not_empty,
        ),
        (
            "pathAndNameOfUploadedFileIsResolved",
            path_and_name_of_uploaded_file_is_resolved,
        ),
        (
            "moveFileToAnotherStorageRemovesProcessedFilesOfTheSourceStorage",
            move_file_to_another_storage_removes_processed_files,
        ),
        (
            "getProcessingFolderReturnsFolderCreatedByAParallelRequest",
            processing_folder_created_by_parallel_request,
        ),
    ]
}

/// The `setUp()` of the test class (the directory is part of the recorded instance).
fn set_up(_t: &Instance, fal: &Fal) {
    fal.hash_cache_flush();
}

fn testing_storage(fal: &Fal) -> Rc<ResourceStorage> {
    storage(
        fal,
        local_driver(BASE),
        arr(&[("uid", Value::Int(1)), ("name", s("testing"))]),
    )
    .expect("storage")
}

fn add_file_fails_if_file_does_not_exist(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    set_up(t, &fal);
    let subject = testing_storage(&fal);
    let folder = Folder::new(subject.clone(), "someName", "someName");
    subject.add_file(
        &fal,
        "/some/random/file",
        &folder,
        "",
        DuplicationBehavior::Rename,
        true,
    )?;
    Ok(())
}

fn get_public_url_returns_null_if_storage_is_not_online(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    set_up(t, &fal);
    let subject = testing_storage(&fal);
    let file = File::new(
        arr(&[("identifier", s("myIdentifier")), ("name", s("myName"))]),
        subject.clone(),
        Default::default(),
    );
    subject.mark_as_permanently_offline(&fal)?;
    check!(
        subject
            .public_url(&fal, typo3_resource::storage::UrlResource::File(&file))?
            .is_none()
    );
    Ok(())
}

fn create_testing_storage(fal: &Fal) -> Result<i64, typo3_resource::Error> {
    storage_repository::create_local_storage(fal, "testing", BASE, "absolute", "", false)
}

fn mark_as_temporary_offline_does_not_write_the_storage_record(
    t: &Instance,
    _: &[Json],
) -> Outcome {
    let fal = t.fal();
    set_up(t, &fal);
    let uid = create_testing_storage(&fal)?;
    let subject = storage_repository::find_by_uid(&fal, uid)?.expect("storage");
    check!(subject.is_online(&fal));
    subject.mark_as_temporary_offline(&fal);
    check!(!subject.is_online(&fal));
    let rows = t
        .connection
        .fetch_all(
            "SELECT is_online FROM sys_file_storage WHERE uid = :uid",
            &[(":uid".into(), uid.into())],
        )
        .expect("query");
    check_eq!(rows[0]["is_online"].as_int(), 1);
    Ok(())
}

fn temporary_offline_state_is_shared(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    set_up(t, &fal);
    let uid = create_testing_storage(&fal)?;
    storage_repository::find_by_uid(&fal, uid)?
        .expect("storage")
        .mark_as_temporary_offline(&fal);
    storage_repository::flush(&fal);
    check!(
        !storage_repository::find_by_uid(&fal, uid)?
            .expect("storage")
            .is_online(&fal)
    );
    fal.hash_cache_flush();
    storage_repository::flush(&fal);
    check!(
        storage_repository::find_by_uid(&fal, uid)?
            .expect("storage")
            .is_online(&fal)
    );
    Ok(())
}

fn temporary_offline_state_expires(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    set_up(t, &fal);
    let uid = create_testing_storage(&fal)?;
    storage_repository::find_by_uid(&fal, uid)?
        .expect("storage")
        .mark_as_temporary_offline(&fal);
    storage_repository::flush(&fal);
    check!(
        !storage_repository::find_by_uid(&fal, uid)?
            .expect("storage")
            .is_online(&fal)
    );
    let original = fal.exec_time();
    fal.exec_time.set(original + 299);
    storage_repository::flush(&fal);
    let still_offline = !storage_repository::find_by_uid(&fal, uid)?
        .expect("storage")
        .is_online(&fal);
    fal.exec_time.set(original + 301);
    storage_repository::flush(&fal);
    let online = storage_repository::find_by_uid(&fal, uid)?
        .expect("storage")
        .is_online(&fal);
    fal.exec_time.set(original);
    check!(still_offline);
    check!(online);
    Ok(())
}

fn offline_state_is_not_persisted_in_registry(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    set_up(t, &fal);
    let uid = create_testing_storage(&fal)?;
    storage_repository::find_by_uid(&fal, uid)?
        .expect("storage")
        .mark_as_temporary_offline(&fal);
    let rows = t
        .connection
        .fetch_all(
            "SELECT COUNT(*) AS c FROM sys_registry WHERE entry_namespace = 'core'",
            &[],
        )
        .expect("query");
    check_eq!(rows[0]["c"].as_int(), 0);
    Ok(())
}

/// The mocked `isWritable()`, `isBrowsable()` and `checkUserActionPermission()` are the record
/// flags of a writable, browsable and online storage without permission evaluation.
fn check_folder_permissions_respects_filesystem_permissions(
    t: &Instance,
    arguments: &[Json],
) -> Outcome {
    let fal = t.fal();
    set_up(t, &fal);
    let action = arguments[0].as_str().unwrap_or_default();
    let read = arguments[1]["r"].as_bool().unwrap_or(false);
    let write = arguments[1]["w"].as_bool().unwrap_or(false);
    let expected = arguments[2].as_bool().unwrap_or(false);
    let mut driver = MockDriver::new(local_driver(BASE));
    driver.permissions = Some((read, write));
    let subject = storage(
        &fal,
        Rc::new(driver),
        arr(&[
            ("uid", Value::Int(1)),
            ("is_writable", Value::Int(1)),
            ("is_browsable", Value::Int(1)),
            ("is_online", Value::Int(1)),
        ]),
    )?;
    let folder = Folder::new(subject.clone(), "", "");
    check_eq!(
        subject.check_folder_action_permission(&fal, action, Some(&folder))?,
        expected
    );
    Ok(())
}

fn check_user_action_permissions_true_without_permissions(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    set_up(t, &fal);
    let subject = testing_storage(&fal);
    check!(subject.check_user_action_permission("read", "folder"));
    Ok(())
}

fn check_user_action_permission_set_to_zero(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    set_up(t, &fal);
    let subject = testing_storage(&fal);
    subject.set_user_permissions(arr(&[
        ("readFolder", Value::Bool(true)),
        ("writeFile", Value::Bool(true)),
    ]));
    check!(subject.check_user_action_permission("read", "folder"));
    Ok(())
}

fn check_user_action_permission_cased(t: &Instance, arguments: &[Json]) -> Outcome {
    let fal = t.fal();
    set_up(t, &fal);
    let subject = testing_storage(&fal);
    let permissions = arguments[0]
        .as_object()
        .map(|map| {
            map.iter()
                .map(|(k, v)| (k.as_str(), Value::Bool(v.as_bool().unwrap_or(false))))
                .collect::<typo3_php::Array>()
        })
        .unwrap_or_default();
    subject.set_user_permissions(permissions);
    check!(subject.check_user_action_permission(
        arguments[1].as_str().unwrap_or_default(),
        arguments[2].as_str().unwrap_or_default()
    ));
    Ok(())
}

fn user_action_disallowed_if_false(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    set_up(t, &fal);
    let subject = testing_storage(&fal);
    subject.set_evaluate_permissions(true);
    subject.set_user_permissions(arr(&[("readFolder", Value::Bool(false))]));
    check!(!subject.check_user_action_permission("read", "folder"));
    Ok(())
}

fn user_action_disallowed_if_not_set(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    set_up(t, &fal);
    let subject = testing_storage(&fal);
    subject.set_evaluate_permissions(true);
    subject.set_user_permissions(arr(&[("readFolder", Value::Bool(true))]));
    check!(!subject.check_user_action_permission("write", "folder"));
    Ok(())
}

fn metadata_edit_not_allowed_without_mounts(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    set_up(t, &fal);
    let subject = testing_storage(&fal);
    subject.set_evaluate_permissions(true);
    let file = File::new(
        arr(&[("identifier", s("/foo/bar.jpg"))]),
        subject.clone(),
        Default::default(),
    );
    check!(!subject.check_file_action_permission(&fal, "editMeta", &AnyFile::File(file))?);
    Ok(())
}

fn evaluate_permissions_false(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    set_up(t, &fal);
    let subject = testing_storage(&fal);
    subject.set_evaluate_permissions(false);
    check!(!subject.evaluate_permissions());
    Ok(())
}

fn evaluate_permissions_true(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    set_up(t, &fal);
    let subject = testing_storage(&fal);
    subject.set_evaluate_permissions(true);
    check!(subject.evaluate_permissions());
    Ok(())
}

/// The mocked `isFolderEmpty()` reports the folder as not empty; the mocked
/// `checkFolderActionPermission()` is the permission of a writable storage.
fn delete_folder_throws_if_not_empty(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    set_up(t, &fal);
    let mut driver = MockDriver::new(local_driver(BASE));
    driver.folder_empty = Some(false);
    let subject = storage(
        &fal,
        Rc::new(driver),
        arr(&[("uid", Value::Int(1)), ("is_writable", Value::Int(1))]),
    )?;
    let folder = Folder::new(subject.clone(), "", "");
    subject.delete_folder(&fal, &folder, false)?;
    Ok(())
}

fn path_and_name_of_uploaded_file_is_resolved(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    set_up(t, &fal);
    let subject = testing_storage(&fal);
    let path = format!("{BASE}/source.txt");
    let upload = UploadedFile {
        temporary_path: path.clone(),
        size: 0,
        error: 0,
        client_filename: "directory//up\0loaded.txt".into(),
        client_media_type: "text/plain".into(),
        is_array: false,
    };
    check_eq!(upload.temporary_path.clone(), path);
    check_eq!(
        subject.uploaded_target_file_name(&fal, &upload, None)?,
        "directory__up_loaded.txt"
    );
    Ok(())
}

fn create_local_storage(
    t: &Instance,
    fal: &Fal,
    name: &str,
) -> Result<Rc<ResourceStorage>, typo3_resource::Error> {
    let base = format!("{BASE}/{name}");
    t.mkdir(&base);
    let uid = storage_repository::create_local_storage(fal, name, &base, "absolute", "", false)?;
    storage_repository::flush(fal);
    Ok(storage_repository::find_by_uid(fal, uid)?.expect("storage"))
}

fn move_file_to_another_storage_removes_processed_files(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    set_up(t, &fal);
    let source = create_local_storage(t, &fal, "source")?;
    t.touch(&format!("{BASE}/source/photo.png"));
    let file = source
        .file_by_identifier(&fal, "/photo.png")?
        .expect("file");
    let processed = format!("{BASE}/source/_processed_/a/b/csm_photo_0123456789.png");
    fal.fs().mkdir_deep(
        &fal.configuration,
        &format!("{BASE}/source/_processed_/a/b"),
    )?;
    t.touch(&processed);
    let configuration = typo3_php::serialize::serialize(&Value::Array(arr(&[("width", s("100"))])));
    let mut row = typo3_database::Row::new();
    row.insert("storage".into(), source.uid().into());
    row.insert("original".into(), file.uid().into());
    row.insert(
        "identifier".into(),
        "/_processed_/a/b/csm_photo_0123456789.png".into(),
    );
    row.insert("name".into(), "csm_photo_0123456789.png".into());
    row.insert(
        "configuration".into(),
        String::from_utf8_lossy(&configuration).into_owned().into(),
    );
    row.insert("configurationsha1".into(), hex_sha1(&configuration).into());
    row.insert(
        "originalfilesha1".into(),
        file.into_file().expect("file").sha1(&fal)?.into(),
    );
    row.insert("task_type".into(), "Image.CropScaleMask".into());
    row.insert("checksum".into(), "0123456789".into());
    t.connection
        .insert_typed("sys_file_processedfile", &row)
        .expect("insert");
    let file = source
        .file_by_identifier(&fal, "/photo.png")?
        .expect("file");
    let subject = create_local_storage(t, &fal, "target")?;
    subject.move_file(
        &fal,
        &file,
        &subject.root_level_folder(false),
        None,
        DuplicationBehavior::Rename,
    )?;
    let rows = t
        .connection
        .fetch_all(
            "SELECT COUNT(*) AS c FROM sys_file_processedfile WHERE original = :uid",
            &[(":uid".into(), file.uid().into())],
        )
        .expect("query");
    check_eq!(rows[0]["c"].as_int(), 0);
    check!(!t.file_exists(&processed));
    Ok(())
}

fn hex_sha1(data: &[u8]) -> String {
    use sha1::Digest;
    sha1::Sha1::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn processing_folder_created_by_parallel_request(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    set_up(t, &fal);
    t.mkdir(&format!("{BASE}/_processed_"));
    let driver = MockDriver::new(local_driver(BASE));
    driver.processing_folder_missing_once.set(true);
    let subject = storage(
        &fal,
        Rc::new(driver),
        arr(&[
            ("uid", Value::Int(1)),
            ("name", s("testing")),
            ("is_writable", Value::Bool(true)),
            ("is_browsable", Value::Bool(true)),
            ("is_online", Value::Bool(true)),
        ]),
    )?;
    let folder = subject.processing_folder(&fal, None)?;
    check!(!folder.is_inaccessible());
    check_eq!(folder.identifier(), "/_processed_/");
    Ok(())
}
