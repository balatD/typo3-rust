//! `Functional\Resource\StorageRepositoryTest`.

use std::rc::Rc;

use serde_json::Value as Json;
use typo3_php::{Array, Value};
use typo3_resource::driver::Capabilities;
use typo3_resource::file::AnyFile;
use typo3_resource::filter::{FilterResult, NameFilter};
use typo3_resource::search::FileSearchDemand;
use typo3_resource::storage::{DuplicationBehavior, ResourceStorage};
use typo3_resource::{Fal, Folder, factory, folder_role, storage_repository};

use super::common::{arr, s};
use crate::oracle::{Failure, Instance, Outcome, TestFn};
use crate::{check, check_eq};

const STORAGE_CSV: &str = "typo3/sysext/core/Tests/Functional/Fixtures/sys_file_storage.csv";
const USERS_CSV: &str = "typo3/sysext/core/Tests/Functional/Fixtures/be_users.csv";

pub fn tests() -> Vec<(&'static str, TestFn)> {
    vec![
        ("bestStorageIsResolved", best_storage_is_resolved),
        (
            "getNestedProcessingFolderTest",
            get_nested_processing_folder,
        ),
        (
            "isWithinFileMountBoundariesRespectsReadOnlyFileMounts",
            is_within_file_mount_boundaries_respects_read_only_mounts,
        ),
        ("getProcessingRootFolderTest", get_processing_root_folder),
        (
            "getRoleReturnsDefaultForRegularFolders",
            get_role_returns_default_for_regular_folders,
        ),
        (
            "replaceFileFailsIfLocalFileDoesNotExist",
            replace_file_fails_if_local_file_does_not_exist,
        ),
        (
            "createFolderThrowsExceptionIfParentFolderDoesNotExist",
            create_folder_throws_if_parent_does_not_exist,
        ),
        (
            "deleteFileMovesFileToRecyclerFolderIfAvailable",
            delete_file_moves_file_to_recycler,
        ),
        (
            "deleteFolderMovesFolderToRecyclerFolderIfAvailable",
            delete_folder_moves_folder_to_recycler,
        ),
        (
            "deleteFolderRemovesFolderWithinRecyclerFolder",
            delete_folder_removes_folder_within_recycler,
        ),
        (
            "deleteFileUnlinksFileIfNoRecyclerFolderAvailable",
            delete_file_unlinks_without_recycler,
        ),
        (
            "searchFilesFindsFilesInFolder",
            search_files_finds_files_in_folder,
        ),
        (
            "copyFolderThrowsErrorWhenFolderAlreadyExistsInTargetFolderAndConflictModeIsCancel",
            copy_folder_cancel,
        ),
        (
            "copyFolderGeneratesNewFolderNameWhenFolderAlreadyExistsInTargetFolderAndConflictModeIsRename",
            copy_folder_rename,
        ),
        (
            "copyFolderThrowsErrorWhenTargetFolderIsWithinFolderToCopy",
            copy_folder_into_itself,
        ),
        (
            "copyFolderReportsTargetWithinFolderToCopyBeforeNameConflict",
            copy_folder_into_itself_before_conflict,
        ),
        (
            "copyFileThrowsErrorWhenFileWithSameNameAlreadyExistsInTargetFolderAndConflictModeIsCancel",
            copy_file_cancel,
        ),
        (
            "copyFileGeneratesNewFileNameWhenFileAlreadyExistsInTargetFolderAndConflictModeIsRename",
            copy_file_rename,
        ),
        ("copyFileCopiesMetadata", copy_file_copies_metadata),
        (
            "copyFileCopiesTranslatedMetadata",
            copy_file_copies_translated_metadata,
        ),
        (
            "getDefaultStorageUidReturnsUidOfDefaultStorageWithoutInstantiatingStorages",
            default_storage_uid_without_instances,
        ),
        (
            "getDefaultStorageUidReturnsNullIfNoStorageIsDefault",
            default_storage_uid_null,
        ),
        (
            "getDefaultStorageUidCreatesDefaultStorageIfNoStorageExists",
            default_storage_uid_creates_storage,
        ),
    ]
}

/// The imports and the backend user most tests start with.
fn prepare<'t>(t: &'t Instance, storages: bool) -> Fal<'t> {
    let mut fal = t.fal();
    if storages {
        t.import_csv(STORAGE_CSV);
    }
    t.import_csv(USERS_CSV);
    t.set_up_backend_user(&mut fal, 1);
    fal
}

fn storage(fal: &Fal, uid: i64) -> Result<Rc<ResourceStorage>, Failure> {
    storage_repository::find_by_uid(fal, uid)?
        .ok_or_else(|| Failure::Assertion(format!("no storage {uid}")))
}

fn file(fal: &Fal, identifier: &str) -> Result<AnyFile, Failure> {
    factory::get_file_object_from_combined_identifier(fal, identifier)?
        .ok_or_else(|| Failure::Assertion(format!("no file {identifier}")))
}

fn best_storage_is_resolved(t: &Instance, arguments: &[Json]) -> Outcome {
    let mut fal = t.fal();
    t.import_csv(USERS_CSV);
    t.set_up_backend_user(&mut fal, 1);
    let public = "/instance";
    t.mkdir_quiet("/instance/documents");
    t.mkdir_quiet("/instance/fileadmin/nested");
    t.mkdir_quiet("/instance/files");
    t.mkdir_quiet("/instance/docs");
    t.mkdir_quiet("/instance/files/nested");
    for name in ["fileadmin/", "documents/", "fileadmin/nested/"] {
        storage_repository::create_local_storage(
            &fal,
            &format!("rel:{name}"),
            name,
            "relative",
            "",
            false,
        )?;
    }
    for name in ["files/", "docs/", "files/nested"] {
        let absolute = format!("{public}/{name}");
        storage_repository::create_local_storage(
            &fal,
            &format!("abs:{absolute}"),
            &absolute,
            "absolute",
            "",
            false,
        )?;
    }
    let mut identifier = arguments[0]
        .as_str()
        .unwrap_or_default()
        .replace("{public}", public);
    let storage =
        storage_repository::get_storage_object(&fal, 0, Array::new(), Some(&mut identifier))?;
    check_eq!(
        format!("{}:{identifier}", storage.uid()),
        arguments[1].as_str().unwrap_or_default()
    );
    Ok(())
}

fn get_nested_processing_folder(t: &Instance, _: &[Json]) -> Outcome {
    let fal = prepare(t, true);
    let subject = storage(&fal, 1)?;
    subject.set_evaluate_permissions(false);
    t.mkdir("/instance/fileadmin/_processed_");
    t.mkdir("/instance/fileadmin/aDirectory");
    t.mkdir("/instance/typo3temp/assets/_processed_");
    t.file_put_contents("/instance/fileadmin/aDirectory/bar.txt", "myData");
    subject.add_file_mount(
        &fal,
        "/aDirectory/",
        Some(arr(&[("read_only", Value::Bool(false))])),
    )?;
    let file = file(&fal, "1:/aDirectory/bar.txt")?
        .into_file()
        .expect("file");
    let root = subject.processing_folder(&fal, None)?;
    let mut folder = subject.processing_folder(&fal, Some(&file))?;
    check!(root != folder);
    for _ in 0..typo3_resource::storage::PROCESSING_FOLDER_LEVELS {
        folder = folder.parent_folder(&fal)?;
    }
    check!(root == folder);
    Ok(())
}

fn is_within_file_mount_boundaries_respects_read_only_mounts(
    t: &Instance,
    arguments: &[Json],
) -> Outcome {
    let target = arguments[0].as_str().unwrap_or_default();
    let mount = arguments[1].as_str().unwrap_or_default();
    let read_only = arguments[2].as_bool().unwrap_or(false);
    let write = arguments[3].as_bool().unwrap_or(false);
    let expected = arguments[4].as_bool().unwrap_or(false);
    t.import_csv(STORAGE_CSV);
    let mut fal = t.fal();
    t.import_csv(USERS_CSV);
    t.set_up_backend_user(&mut fal, 1);
    t.mkdir("/instance/fileadmin/_processed_");
    t.mkdir(&format!("/instance/fileadmin/{target}"));
    if mount != target {
        t.mkdir(&format!("/instance/fileadmin/{mount}"));
    }
    t.file_put_contents(&format!("/instance/fileadmin/{target}/bar.txt"), "myData");
    let file = file(&fal, &format!("1:/{target}/bar.txt"))?;
    let subject = storage(&fal, 1)?;
    subject.set_evaluate_permissions(true);
    subject.add_file_mount(
        &fal,
        &format!("/{mount}/"),
        Some(arr(&[("read_only", Value::Bool(read_only))])),
    )?;
    check_eq!(
        subject.is_within_file_mount_boundaries(&fal, &file.identifier(), write)?,
        expected
    );
    Ok(())
}

fn get_processing_root_folder(t: &Instance, _: &[Json]) -> Outcome {
    let fal = prepare(t, true);
    let subject = storage(&fal, 1)?;
    let folder = subject.processing_folder(&fal, None)?;
    check_eq!(folder.identifier(), "/temp/assets/_processed_/");
    Ok(())
}

fn get_role_returns_default_for_regular_folders(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    let identifier = fal.unique_id("");
    t.import_csv(STORAGE_CSV);
    let mut fal = fal;
    t.import_csv(USERS_CSV);
    t.set_up_backend_user(&mut fal, 1);
    let subject = storage(&fal, 1)?;
    let folder = Folder::new(subject.clone(), &format!("/foo/{identifier}/"), &identifier);
    check_eq!(subject.role(&fal, &folder)?, folder_role::DEFAULT);
    Ok(())
}

fn replace_file_fails_if_local_file_does_not_exist(t: &Instance, _: &[Json]) -> Outcome {
    let fal = prepare(t, true);
    let subject = storage(&fal, 1)?;
    t.mkdir("/instance/fileadmin/foo");
    t.file_put_contents("/instance/fileadmin/foo/bar.txt", "myData");
    let file = file(&fal, "1:/foo/bar.txt")?;
    subject.replace_file(&fal, &file, &format!("/instance/{}", fal.unique_id("")))?;
    Ok(())
}

fn create_folder_throws_if_parent_does_not_exist(t: &Instance, _: &[Json]) -> Outcome {
    let fal = prepare(t, true);
    let subject = storage(&fal, 1)?;
    subject.create_folder(
        &fal,
        "newFolder",
        Some(&Folder::new(subject.clone(), "/foo/", "foo")),
    )?;
    Ok(())
}

fn delete_file_moves_file_to_recycler(t: &Instance, _: &[Json]) -> Outcome {
    let fal = prepare(t, true);
    let subject = storage(&fal, 1)?;
    t.mkdir("/instance/fileadmin/foo");
    t.mkdir("/instance/fileadmin/_recycler_");
    t.file_put_contents("/instance/fileadmin/foo/bar.txt", "myData");
    let file = file(&fal, "1:/foo/bar.txt")?;
    subject.delete_file(&fal, &file)?;
    check!(t.file_exists("/instance/fileadmin/_recycler_/bar.txt"));
    check!(!t.file_exists("/instance/fileadmin/foo/bar.txt"));
    Ok(())
}

fn delete_folder_moves_folder_to_recycler(t: &Instance, _: &[Json]) -> Outcome {
    let fal = prepare(t, true);
    let subject = storage(&fal, 1)?;
    t.mkdir("/instance/fileadmin/foo");
    t.mkdir("/instance/fileadmin/_recycler_");
    t.file_put_contents("/instance/fileadmin/foo/bar.txt", "myData");
    let folder = factory::get_folder_object_from_combined_identifier(&fal, "1:/foo")?;
    subject.delete_folder(&fal, &folder, true)?;
    check!(t.file_exists("/instance/fileadmin/_recycler_/foo/bar.txt"));
    check!(!t.file_exists("/instance/fileadmin/foo/bar.txt"));
    check!(!t.is_dir("/instance/fileadmin/foo"));
    Ok(())
}

fn delete_folder_removes_folder_within_recycler(t: &Instance, _: &[Json]) -> Outcome {
    let fal = prepare(t, true);
    let subject = storage(&fal, 1)?;
    t.mkdir("/instance/fileadmin/_recycler_");
    t.mkdir_recursive("/instance/fileadmin/foo/_recycler_/bar");
    t.file_put_contents("/instance/fileadmin/foo/_recycler_/bar/baz.txt", "myData");
    let folder =
        factory::get_folder_object_from_combined_identifier(&fal, "1:/foo/_recycler_/bar")?;
    subject.delete_folder(&fal, &folder, true)?;
    check!(!t.is_dir("/instance/fileadmin/foo/_recycler_/bar"));
    check!(!t.is_dir("/instance/fileadmin/_recycler_/bar"));
    Ok(())
}

fn delete_file_unlinks_without_recycler(t: &Instance, _: &[Json]) -> Outcome {
    let fal = prepare(t, true);
    let subject = storage(&fal, 1)?;
    t.mkdir("/instance/fileadmin/foo");
    t.file_put_contents("/instance/fileadmin/foo/bar.txt", "myData");
    let file = file(&fal, "1:/foo/bar.txt")?;
    subject.delete_file(&fal, &file)?;
    check!(!t.file_exists("/instance/fileadmin/foo/bar.txt"));
    Ok(())
}

fn search_files_finds_files_in_folder(t: &Instance, arguments: &[Json]) -> Outcome {
    let term = arguments[0].as_str().unwrap_or_default();
    let folder = arguments[1].as_str();
    let recursive = arguments[2].as_bool().unwrap_or(false);
    let filters: Vec<NameFilter> = arguments[3]
        .as_array()
        .into_iter()
        .flatten()
        .map(|_| {
            NameFilter::callback("Closure", |_, name, _, _, _| {
                Ok(if name.contains("blupp") {
                    FilterResult::Keep
                } else {
                    FilterResult::Exclude
                })
            })
        })
        .collect();
    let expected: Vec<String> = arguments[4]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect();
    t.import_csv(STORAGE_CSV);
    t.import_csv("typo3/sysext/core/Tests/Functional/Resource/Fixtures/FileSearch.csv");
    let mut fal = t.fal();
    t.import_csv(USERS_CSV);
    t.set_up_backend_user(&mut fal, 1);
    let subject = storage(&fal, 1)?;
    subject.set_file_and_folder_name_filters(filters);
    for directory in ["bar", "bar/bla", "baz", "baz/bla"] {
        t.mkdir(&format!("/instance/fileadmin/{directory}"));
    }
    t.file_put_contents("/instance/fileadmin/bar/bla/foo.txt", "myData");
    t.file_put_contents("/instance/fileadmin/baz/bla/baz.txt", "myData");
    t.file_put_contents("/instance/fileadmin/bar/blupp.txt", "myData");
    let folder = match folder {
        Some(folder) => Some(factory::get_folder_object_from_combined_identifier(
            &fal,
            &format!("1:{folder}"),
        )?),
        None => None,
    };
    let mut demand = FileSearchDemand::for_search_term(term);
    if recursive {
        demand = demand.with_recursive();
    }
    for round in 0..2 {
        if round == 1 {
            subject.capabilities().add_capabilities(&[
                Capabilities::BROWSABLE,
                Capabilities::PUBLIC,
                Capabilities::WRITABLE,
            ]);
        }
        let result =
            typo3_resource::search::search_files(&fal, &subject, &demand, folder.as_ref(), true)?;
        let mut expected_files = Vec::new();
        for identifier in &expected {
            match subject.get_file(&fal, identifier)? {
                Some(AnyFile::File(file)) => expected_files.push(file),
                _ => return Err(Failure::Assertion(format!("no file {identifier}"))),
            }
        }
        check_eq!(result.len(), expected_files.len());
        for (actual, expected) in result.iter().zip(&expected_files) {
            check!(
                Rc::ptr_eq(actual, expected),
                "{} is not the same object as {}",
                actual.identifier(),
                expected.identifier()
            );
        }
    }
    Ok(())
}

fn foo_folder_and_root(t: &Instance, fal: &Fal) -> Result<(Folder, Folder), Failure> {
    let _ = t;
    Ok((
        factory::get_folder_object_from_combined_identifier(fal, "1:/foo")?,
        factory::get_folder_object_from_combined_identifier(fal, "1:/")?,
    ))
}

fn copy_folder_cancel(t: &Instance, _: &[Json]) -> Outcome {
    let fal = prepare(t, true);
    let subject = storage(&fal, 1)?;
    t.mkdir("/instance/fileadmin/foo");
    let (folder, target) = foo_folder_and_root(t, &fal)?;
    subject.copy_folder(&fal, &folder, &target, None, DuplicationBehavior::Cancel)?;
    Ok(())
}

fn copy_folder_rename(t: &Instance, _: &[Json]) -> Outcome {
    let fal = prepare(t, true);
    let subject = storage(&fal, 1)?;
    t.mkdir("/instance/fileadmin/foo");
    let (folder, target) = foo_folder_and_root(t, &fal)?;
    subject.copy_folder(&fal, &folder, &target, None, DuplicationBehavior::Rename)?;
    let copy = factory::get_folder_object_from_combined_identifier(&fal, "1:/foo_01")?;
    check_eq!(copy.identifier(), "/foo_01/");
    Ok(())
}

fn copy_folder_into_itself(t: &Instance, _: &[Json]) -> Outcome {
    let fal = prepare(t, false);
    let subject = storage(&fal, 1)?;
    t.mkdir_recursive("/instance/fileadmin/foo/sub");
    let folder = factory::get_folder_object_from_combined_identifier(&fal, "1:/foo")?;
    let target = factory::get_folder_object_from_combined_identifier(&fal, "1:/foo/sub")?;
    subject.copy_folder(&fal, &folder, &target, None, DuplicationBehavior::Rename)?;
    Ok(())
}

fn copy_folder_into_itself_before_conflict(t: &Instance, _: &[Json]) -> Outcome {
    let fal = prepare(t, false);
    let subject = storage(&fal, 1)?;
    t.mkdir_recursive("/instance/fileadmin/foo/sub/foo");
    let folder = factory::get_folder_object_from_combined_identifier(&fal, "1:/foo")?;
    let target = factory::get_folder_object_from_combined_identifier(&fal, "1:/foo/sub")?;
    subject.copy_folder(&fal, &folder, &target, None, DuplicationBehavior::Cancel)?;
    Ok(())
}

fn two_files(t: &Instance) {
    t.mkdir("/instance/fileadmin/foo");
    t.file_put_contents("/instance/fileadmin/foo/bar.txt", "Temp file 1");
    t.file_put_contents("/instance/fileadmin/bar.txt", "Temp file 2");
}

fn copy_file_cancel(t: &Instance, _: &[Json]) -> Outcome {
    let fal = prepare(t, true);
    two_files(t);
    let subject = storage(&fal, 1)?;
    let file = file(&fal, "1:/foo/bar.txt")?;
    let target = factory::get_folder_object_from_combined_identifier(&fal, "1:/")?;
    subject.copy_file(&fal, &file, &target, None, DuplicationBehavior::Cancel)?;
    Ok(())
}

fn copy_file_rename(t: &Instance, _: &[Json]) -> Outcome {
    let fal = prepare(t, true);
    two_files(t);
    let subject = storage(&fal, 1)?;
    let file = file(&fal, "1:/foo/bar.txt")?;
    let target = factory::get_folder_object_from_combined_identifier(&fal, "1:/")?;
    subject.copy_file(&fal, &file, &target, None, DuplicationBehavior::Rename)?;
    check!(matches!(
        self::file(&fal, "1:/bar_01.txt")?,
        AnyFile::File(_)
    ));
    Ok(())
}

fn copy_file_copies_metadata(t: &Instance, _: &[Json]) -> Outcome {
    let fal = prepare(t, true);
    t.mkdir("/instance/fileadmin/foo");
    t.file_put_contents("/instance/fileadmin/foo/bar.txt", "Temp file");
    let subject = storage(&fal, 1)?;
    let metadata = arr(&[
        ("title", s("Temp file title")),
        ("description", s("Temp file description")),
    ]);
    let source = file(&fal, "1:/foo/bar.txt")?.into_file().expect("file");
    source.metadata_add(metadata);
    let target = factory::get_folder_object_from_combined_identifier(&fal, "1:/")?;
    let copy = subject.copy_file(
        &fal,
        &AnyFile::File(source.clone()),
        &target,
        None,
        DuplicationBehavior::Rename,
    )?;
    let source_metadata = source.metadata(&fal)?;
    let copy_metadata = copy.metadata(&fal)?;
    let get = |array: &Array, key: &str| {
        typo3_resource::values::get(array, key)
            .cloned()
            .unwrap_or(Value::Null)
    };
    let loose_equal = |a: &Value, b: &Value| {
        typo3_php::compare::equals(a, b, &mut typo3_php::Warnings(&mut Vec::new()))
    };
    check!(!loose_equal(
        &get(&source_metadata, "file"),
        &get(&copy_metadata, "file")
    ));
    check!(!loose_equal(
        &get(&source_metadata, "uid"),
        &get(&copy_metadata, "uid")
    ));
    check!(loose_equal(
        &get(&copy_metadata, "title"),
        &s("Temp file title")
    ));
    check!(loose_equal(
        &get(&copy_metadata, "description"),
        &s("Temp file description")
    ));
    Ok(())
}

fn copy_file_copies_translated_metadata(t: &Instance, _: &[Json]) -> Outcome {
    let mut fal = t.fal();
    t.import_csv(USERS_CSV);
    t.set_up_backend_user(&mut fal, 1);
    t.mkdir("/instance/fileadmin/foo");
    t.file_put_contents("/instance/fileadmin/foo/bar.txt", "Temp file");
    let subject = storage(&fal, 1)?;
    let source = file(&fal, "1:/foo/bar.txt")?.into_file().expect("file");
    source.metadata_add(arr(&[("title", s("English title"))]));
    source.metadata_save(&fal)?;
    let parent = typo3_resource::values::int_at(&source.metadata(&fal)?, "uid");
    let mut row = typo3_database::Row::new();
    row.insert("file".into(), source.uid().into());
    row.insert("sys_language_uid".into(), 1.into());
    row.insert("l10n_parent".into(), parent.into());
    row.insert("title".into(), "German title".into());
    row.insert("l10n_diffsource".into(), "".into());
    t.connection
        .insert_typed("sys_file_metadata", &row)
        .expect("insert");
    let target = factory::get_folder_object_from_combined_identifier(&fal, "1:/")?;
    let copy = subject.copy_file(
        &fal,
        &AnyFile::File(source),
        &target,
        None,
        DuplicationBehavior::Rename,
    )?;
    let rows = t
        .connection
        .fetch_all(
            "SELECT uid, sys_language_uid, l10n_parent, title FROM sys_file_metadata WHERE file = :file ORDER BY sys_language_uid ASC",
            &[(":file".into(), copy.uid().into())],
        )
        .expect("query");
    check_eq!(rows.len(), 2);
    check_eq!(rows[0]["title"].as_string(), "English title");
    check_eq!(rows[1]["sys_language_uid"].as_int(), 1);
    check_eq!(rows[0]["uid"].as_int(), rows[1]["l10n_parent"].as_int());
    check_eq!(rows[1]["title"].as_string(), "German title");
    Ok(())
}

fn default_storage_uid_without_instances(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    t.import_csv(STORAGE_CSV);
    t.connection
        .execute_batch("UPDATE sys_file_storage SET is_default = 1 WHERE uid = 1")
        .expect("update");
    storage_repository::flush(&fal);
    check_eq!(storage_repository::default_storage_uid(&fal)?, Some(1));
    check!(storage_repository::instantiated_storages(&fal).is_empty());
    Ok(())
}

fn default_storage_uid_null(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    t.import_csv(STORAGE_CSV);
    storage_repository::flush(&fal);
    check_eq!(storage_repository::default_storage_uid(&fal)?, None);
    Ok(())
}

fn default_storage_uid_creates_storage(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    storage_repository::flush(&fal);
    let uid = storage_repository::default_storage_uid(&fal)?;
    check!(uid.is_some());
    let rows = t
        .connection
        .fetch_all("SELECT uid, is_default FROM sys_file_storage", &[])
        .expect("query");
    check_eq!(rows.len(), 1);
    check_eq!(Some(rows[0]["uid"].as_int()), uid);
    check_eq!(rows[0]["is_default"].as_int(), 1);
    Ok(())
}
