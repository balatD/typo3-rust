//! `Functional\Resource\Driver\LocalDriverTest`.

use serde_json::Value as Json;
use typo3_core::Environment;
use typo3_php::Value;
use typo3_resource::Fal;
use typo3_resource::driver::{Capabilities, Driver, LocalDriver};
use typo3_resource::error::{Error, class};
use typo3_resource::filter::{FilterResult, NameFilter};

use super::common::{arr, s};
use crate::oracle::{Failure, Instance, Outcome, TestFn};
use crate::{check, check_eq};

const BASE: &str = "/instance/local-driver-tests";

pub fn tests() -> Vec<(&'static str, TestFn)> {
    vec![
        (
            "calculatedBasePathRelativeIsSane",
            calculated_base_path_relative_is_sane,
        ),
        (
            "calculatedBasePathAbsoluteIsSane",
            calculated_base_path_absolute_is_sane,
        ),
        (
            "publicUrlIsCalculatedCorrectlyWithDifferentBasePathsAndBasUris",
            public_url_with_base_paths_and_uris,
        ),
        (
            "getDefaultFolderReturnsFolderForUserUploadPath",
            default_folder_is_user_upload,
        ),
        (
            "defaultLevelFolderFolderIsCreatedIfItDoesntExist",
            default_folder_is_created,
        ),
        (
            "getFolderInFolderReturnsCorrectFolderObject",
            folder_in_folder,
        ),
        (
            "createFolderCreatesFolderOnDisk",
            create_folder_creates_folder,
        ),
        (
            "createFolderReturnsFolderObject",
            create_folder_returns_identifier,
        ),
        (
            "createFolderSanitizesFolderNameBeforeCreation",
            create_folder_sanitizes_name,
        ),
        (
            "basePathIsNormalizedWithTrailingSlash",
            base_path_trailing_slash,
        ),
        (
            "noSecondSlashIsAddedIfBasePathAlreadyHasTrailingSlash",
            base_path_single_trailing_slash,
        ),
        (
            "getSpecificFileInformationReturnsRequestedFileInformation",
            specific_file_information,
        ),
        ("getAbsolutePathReturnsCorrectPath", absolute_path),
        ("addFileMovesFileToCorrectLocation", add_file_moves_file),
        ("addFileUsesFilenameIfGiven", add_file_uses_file_name),
        (
            "addFileFailsIfFileIsInDriverStorage",
            add_file_fails_in_storage,
        ),
        ("addFileReturnsFileIdentifier", add_file_returns_identifier),
        ("existenceChecksWorkForFilesAndFolders", existence_checks),
        (
            "existenceChecksInFolderWorkForFilesAndFolders",
            existence_checks_in_folder,
        ),
        (
            "getPublicUrlReturnsCorrectUriForConfiguredBaseUri",
            public_url_for_configured_base_uri,
        ),
        (
            "getPublicUrlReturnsValidUrlContainingSpecialCharacters",
            public_url_with_special_characters,
        ),
        (
            "fileContentsCanBeWrittenAndRead",
            file_contents_written_and_read,
        ),
        (
            "setFileContentsReturnsNumberOfBytesWrittenToFile",
            set_file_contents_returns_bytes,
        ),
        ("newFilesCanBeCreated", new_files_can_be_created),
        ("createdFilesAreEmpty", created_files_are_empty),
        (
            "createFileFixesPermissionsOnCreatedFile",
            create_file_fixes_permissions,
        ),
        ("getFileReturnsCorrectIdentifier", file_info_identifier),
        (
            "getFileThrowsExceptionIfFileDoesNotExist",
            file_info_missing,
        ),
        (
            "getFilesInFolderReturnsEmptyArrayForEmptyDirectory",
            files_in_empty_folder,
        ),
        ("getFileListReturnsAllFilesInDirectory", files_in_folder),
        (
            "getFileListReturnsAllFilesInSubdirectoryIfRecursiveParameterIsSet",
            files_in_folder_recursive,
        ),
        (
            "getFileListFailsIfDirectoryDoesNotExist",
            files_in_missing_folder,
        ),
        (
            "getFileInFolderCallsConfiguredCallbackFunctionWithGivenItemName",
            files_in_folder_callback,
        ),
        (
            "getFileListFiltersItemsWithGivenFilterMethods",
            files_in_folder_filtered,
        ),
        (
            "getFolderListReturnsAllDirectoriesInDirectory",
            folders_in_folder,
        ),
        (
            "getFolderListReturnsHiddenFoldersByDefault",
            folders_in_folder_hidden,
        ),
        (
            "getFolderListLeavesOutNavigationalEntries",
            folders_in_folder_navigational,
        ),
        (
            "getFolderListFiltersItemsWithGivenFilterMethods",
            folders_in_folder_filtered,
        ),
        (
            "getFolderListFailsIfDirectoryDoesNotExist",
            folders_in_missing_folder,
        ),
        ("hashReturnsCorrectHashes", hashes),
        (
            "getFileForLocalProcessingReturnsOriginalFilepathForReadonlyAccess",
            local_processing_read_only,
        ),
        ("filesCanBeCopiedToATemporaryPath", copy_to_temporary_path),
        (
            "permissionsAreCorrectlyRetrievedForAllowedFile",
            permissions_of_file,
        ),
        (
            "permissionsAreCorrectlyRetrievedForAllowedFolder",
            permissions_of_folder,
        ),
        (
            "isWithinRecognizesFilesWithinFolderAndInOtherFolders",
            is_within,
        ),
        (
            "isWithinAcceptsFileAndFolderObjectsAsContent",
            is_within_folders,
        ),
        ("filesCanBeCopiedWithinStorage", copy_file_within_storage),
        ("filesCanBeMovedWithinStorage", move_file_within_storage),
        ("fileMetadataIsChangedAfterMovingFile", metadata_after_move),
        (
            "renamingFilesChangesFilenameOnDiskInRootFolder",
            rename_file_in_root,
        ),
        (
            "renamingFilesChangesFilenameOnDiskInSubFolder",
            rename_file_in_subfolder,
        ),
        (
            "renamingFilesFailsIfTargetFileExists",
            rename_file_existing_target,
        ),
        (
            "renamingFoldersChangesFolderNameOnDiskInRootFolder",
            rename_folder_in_root,
        ),
        (
            "renamingFoldersChangesFolderNameOnDiskInSubFolder",
            rename_folder_in_subfolder,
        ),
        (
            "renameFolderReturnsCorrectMappingInformationForAllFiles",
            rename_folder_mapping,
        ),
        ("isFolderEmptyReturnsTrueForEmptyFolder", folder_empty),
        ("isFolderEmptyReturnsFalseIfFolderHasFile", folder_with_file),
        (
            "isFolderEmptyReturnsFalseIfFolderHasSubfolder",
            folder_with_subfolder,
        ),
        ("foldersCanBeMovedWithinStorage", move_folder),
        (
            "moveFolderWithinStorageReturnsCorrectMappingInformationForAllFiles",
            move_folder_mapping,
        ),
        ("folderCanBeRenamedWhenMoving", move_folder_with_new_name),
        (
            "copyFolderWithinStorageCopiesSingleFileToNewFolderName",
            copy_folder_with_file,
        ),
        (
            "copyFolderWithinStorageCopiesSingleSubFolderToNewFolderName",
            copy_folder_with_subfolder,
        ),
        (
            "copyFolderWithinStorageCopiesFileInSingleSubFolderToNewFolderName",
            copy_folder_with_file_in_subfolder,
        ),
        ("sanitizeFileNameUTF8Filesystem", sanitize_utf8),
        ("sanitizeFileNameNonUTF8Filesystem", sanitize_non_utf8),
        (
            "sanitizeFileNameThrowsExceptionOnInvalidFileName",
            sanitize_invalid,
        ),
        (
            "applyFilterMethodsToDirectoryItemCallsFilterMethodIfClosure",
            filter_closure,
        ),
    ]
}

fn subject(fal: &Fal) -> Result<LocalDriver, Error> {
    let driver = LocalDriver::new(arr(&[("basePath", s(BASE))]));
    driver.process_configuration(fal)?;
    Ok(driver)
}

fn path(relative: &str) -> String {
    format!("{BASE}{relative}")
}

fn calculated_base_path_relative_is_sane(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    let driver = LocalDriver::new(Default::default());
    let base = driver.calculate_base_path(
        &fal,
        &arr(&[
            ("pathType", s("relative")),
            ("basePath", s("/typo3temp/var/tests/")),
        ]),
    )?;
    check!(!base.contains("//"));
    Ok(())
}

fn calculated_base_path_absolute_is_sane(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    let var = fal.var_path();
    let relative = var.replace(&t.environment.project_path, "");
    let segments = "/..".repeat(relative.matches('/').count() + 1);
    let driver = LocalDriver::new(Default::default());
    let base = driver.calculate_base_path(
        &fal,
        &arr(&[(
            "basePath",
            s(&format!("{var}/tests{segments}{relative}/tests/")),
        )]),
    )?;
    check!(!base.contains("/../"));
    Ok(())
}

fn public_url_with_base_paths_and_uris(t: &Instance, arguments: &[Json]) -> Outcome {
    let base_path = arguments[0].as_str().unwrap_or_default();
    let base_uri = arguments[1].as_str().unwrap_or_default();
    let file_name = arguments[2].as_str().unwrap_or_default();
    let expected_public = arguments[3].as_bool().unwrap_or(false);
    let expected_url = arguments[4].as_str();
    let project = path("/app");
    let public = format!("{project}/public");
    t.mkdir(&project);
    t.mkdir(&public);
    t.mkdir_recursive(&format!("{public}{base_path}"));
    let environment = Environment {
        project_path: project,
        public_path: public,
        mounts: t.environment.mounts.clone(),
        mtimes: Default::default(),
    };
    let mut fal = Fal::new(
        &t.connection,
        &t.tca,
        &environment,
        t.configuration.clone(),
        t.start,
    );
    fal.case_sensitive_file_system = true;
    fal.var_path = "/instance/typo3temp/var".into();
    let driver = LocalDriver::new(arr(&[
        ("pathType", s("relative")),
        ("basePath", s(base_path)),
        ("baseUri", s(base_uri)),
    ]));
    driver.process_configuration(&fal)?;
    check_eq!(driver.has_capability(Capabilities::PUBLIC), expected_public);
    check_eq!(driver.create_file(&fal, file_name, "/")?, file_name);
    check_eq!(driver.public_url(file_name).as_deref(), expected_url);
    Ok(())
}

fn default_folder_is_user_upload(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    check_eq!(subject(&fal)?.default_folder(&fal)?, "/user_upload/");
    Ok(())
}

fn default_folder_is_created(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    let folder = subject(&fal)?.default_folder(&fal)?;
    check!(t.file_exists(&format!("{BASE}/{folder}")));
    Ok(())
}

fn folder_in_folder(t: &Instance, _: &[Json]) -> Outcome {
    t.mkdir(&path("/someDir"));
    t.mkdir(&path("/someDir/someSubdir"));
    let fal = t.fal();
    check_eq!(
        subject(&fal)?.folder_in_folder("someSubdir", "/someDir/")?,
        "/someDir/someSubdir/"
    );
    Ok(())
}

fn some_folder(t: &Instance) {
    t.mkdir(&path("/some"));
    t.mkdir(&path("/some/folder"));
}

fn create_folder_creates_folder(t: &Instance, _: &[Json]) -> Outcome {
    some_folder(t);
    let fal = t.fal();
    subject(&fal)?.create_folder(&fal, "path", "/some/folder/", false)?;
    check!(t.file_exists(&path("/some/folder/path")));
    Ok(())
}

fn create_folder_returns_identifier(t: &Instance, _: &[Json]) -> Outcome {
    some_folder(t);
    let fal = t.fal();
    check_eq!(
        subject(&fal)?.create_folder(&fal, "path", "/some/folder/", false)?,
        "/some/folder/path/"
    );
    Ok(())
}

fn create_folder_sanitizes_name(t: &Instance, arguments: &[Json]) -> Outcome {
    some_folder(t);
    let fal = t.fal();
    subject(&fal)?.create_folder(
        &fal,
        arguments[0].as_str().unwrap_or_default(),
        "/some/folder/",
        false,
    )?;
    check!(t.file_exists(&path(&format!(
        "/some/folder/{}",
        arguments[1].as_str().unwrap_or_default()
    ))));
    Ok(())
}

fn base_path_trailing_slash(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    check!(subject(&fal)?.absolute_base_path_value().ends_with('/'));
    Ok(())
}

fn base_path_single_trailing_slash(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    check!(!subject(&fal)?.absolute_base_path_value().ends_with("//"));
    Ok(())
}

fn specific_file_information(t: &Instance, arguments: &[Json]) -> Outcome {
    let property = arguments[1].as_str().unwrap_or_default();
    let dummy =
        "/repository/typo3/sysext/core/Tests/Functional/Resource/Driver/Fixtures/Dummy.html";
    t.copy(dummy, &path("/Dummy.html"));
    let fal = t.fal();
    let expected = if ["mtime", "ctime", "atime"].contains(&property) {
        Value::Int(fal.fs().mtime(&path("/Dummy.html")).unwrap_or(0))
    } else {
        match &arguments[0] {
            Json::Number(n) => Value::Int(n.as_i64().unwrap_or(0)),
            other => s(other.as_str().unwrap_or_default()),
        }
    };
    let driver = subject(&fal)?;
    driver.set_storage_uid(5);
    let actual = driver.specific_file_information(&fal, &path("/Dummy.html"), "/", property)?;
    check!(
        typo3_php::compare::identical(&actual, &expected),
        "{actual:?} is not {expected:?}"
    );
    Ok(())
}

fn absolute_path(t: &Instance, _: &[Json]) -> Outcome {
    t.mkdir(&path("/someFolder"));
    t.file_put_contents(&path("/someFolder/file1.ext"), "asdfg");
    let fal = t.fal();
    check_eq!(
        subject(&fal)?.absolute_path("/someFolder/file1.ext")?,
        path("/someFolder/file1.ext")
    );
    Ok(())
}

fn source_and_target(t: &Instance) {
    t.mkdir(&path("/targetFolder"));
    t.mkdir(&path("/sourceFolder"));
    t.file_put_contents(&path("/sourceFolder/file"), "asdf");
}

fn add_file_moves_file(t: &Instance, _: &[Json]) -> Outcome {
    source_and_target(t);
    let fal = t.fal();
    subject(&fal)?.add_file(
        &fal,
        &path("/sourceFolder/file"),
        "/targetFolder/",
        "file",
        true,
    )?;
    check!(t.file_exists(&path("/targetFolder/file")));
    Ok(())
}

fn add_file_uses_file_name(t: &Instance, _: &[Json]) -> Outcome {
    source_and_target(t);
    let fal = t.fal();
    subject(&fal)?.add_file(
        &fal,
        &path("/sourceFolder/file"),
        "/targetFolder/",
        "targetFile",
        true,
    )?;
    check!(t.file_exists(&path("/targetFolder/targetFile")));
    Ok(())
}

fn add_file_fails_in_storage(t: &Instance, _: &[Json]) -> Outcome {
    t.mkdir(&path("/targetFolder"));
    t.file_put_contents(&path("/targetFolder/file"), "asdf");
    let fal = t.fal();
    let driver = subject(&fal)?;
    driver.set_storage_uid(5);
    driver.add_file(
        &fal,
        &path("/targetFolder/file"),
        "/targetFolder/",
        "file",
        true,
    )?;
    Ok(())
}

fn add_file_returns_identifier(t: &Instance, _: &[Json]) -> Outcome {
    source_and_target(t);
    let fal = t.fal();
    check_eq!(
        subject(&fal)?.add_file(
            &fal,
            &path("/sourceFolder/file"),
            "/targetFolder/",
            "file",
            true
        )?,
        "/targetFolder/file"
    );
    Ok(())
}

fn existence_checks(t: &Instance, _: &[Json]) -> Outcome {
    t.mkdir(&path("/folder"));
    t.file_put_contents(&path("/file"), "asdf");
    let fal = t.fal();
    let driver = subject(&fal)?;
    check!(driver.file_exists(&fal, "/file")?);
    check!(driver.folder_exists(&fal, "/folder/")?);
    check!(!driver.file_exists(&fal, "/nonexistingFile")?);
    check!(!driver.folder_exists(&fal, "/nonexistingFolder/")?);
    Ok(())
}

fn existence_checks_in_folder(t: &Instance, _: &[Json]) -> Outcome {
    t.mkdir(&path("/subfolder"));
    t.file_put_contents(&path("/subfolder/file"), "asdf");
    t.mkdir(&path("/subfolder/folder"));
    let fal = t.fal();
    let driver = subject(&fal)?;
    check!(driver.file_exists_in_folder(&fal, "file", "/subfolder/")?);
    check!(driver.folder_exists_in_folder(&fal, "folder", "/subfolder/")?);
    check!(!driver.file_exists_in_folder(&fal, "nonexistingFile", "/subfolder/")?);
    check!(!driver.folder_exists_in_folder(&fal, "nonexistingFolder", "/subfolder/")?);
    Ok(())
}

fn public_url_for_configured_base_uri(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    let base_uri = format!("https://example.org/foobar/{}", fal.unique_id("uri_"));
    let driver = LocalDriver::new(arr(&[("baseUri", s(&base_uri)), ("basePath", s(BASE))]));
    driver.process_configuration(&fal)?;
    check_eq!(
        driver.public_url("/file.ext"),
        Some(format!("{base_uri}/file.ext"))
    );
    check_eq!(
        driver.public_url("/subfolder/file2.ext"),
        Some(format!("{base_uri}/subfolder/file2.ext"))
    );
    Ok(())
}

/// `GeneralUtility::isValidUrl()`: parses as URL with scheme and host and only allowed
/// characters (the percent-encoded parts of the driver).
fn is_valid_url(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    !scheme.is_empty()
        && !rest.is_empty()
        && url
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~:/?#[]@!$&'()*+,;=%".contains(&b))
}

fn public_url_with_special_characters(t: &Instance, arguments: &[Json]) -> Outcome {
    let fal = t.fal();
    let base_uri = format!("https://example.org/foobar/{}", fal.unique_id("uri_"));
    let driver = LocalDriver::new(arr(&[("baseUri", s(&base_uri)), ("basePath", s(BASE))]));
    driver.process_configuration(&fal)?;
    let url = driver
        .public_url(arguments[0].as_str().unwrap_or_default())
        .unwrap_or_default();
    check!(is_valid_url(&url), "{url} is not valid");
    Ok(())
}

fn file_contents_written_and_read(t: &Instance, _: &[Json]) -> Outcome {
    t.file_put_contents(&path("/file.ext"), "asdf");
    let fal = t.fal();
    let driver = subject(&fal)?;
    check_eq!(driver.file_contents(&fal, "/file.ext")?, b"asdf".to_vec());
    driver.set_file_contents(&fal, "/file.ext", b"asdfgh")?;
    check_eq!(driver.file_contents(&fal, "/file.ext")?, b"asdfgh".to_vec());
    Ok(())
}

fn set_file_contents_returns_bytes(t: &Instance, _: &[Json]) -> Outcome {
    t.file_put_contents(&path("/file.ext"), "asdf");
    let fal = t.fal();
    check_eq!(
        subject(&fal)?.set_file_contents(&fal, "/file.ext", b"asdfgh")?,
        6
    );
    Ok(())
}

fn new_files_can_be_created(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    let driver = subject(&fal)?;
    driver.create_file(&fal, "testfile.txt", "/")?;
    check!(t.file_exists(&path("/testfile.txt")));
    check!(driver.file_exists(&fal, "/testfile.txt")?);
    Ok(())
}

fn created_files_are_empty(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    let driver = subject(&fal)?;
    driver.create_file(&fal, "testfile.txt", "/")?;
    check_eq!(t.read(&path("/testfile.txt")), "");
    check_eq!(driver.file_contents(&fal, "/testfile.txt")?.len(), 0);
    Ok(())
}

fn create_file_fixes_permissions(t: &Instance, _: &[Json]) -> Outcome {
    let mut fal = t.fal();
    fal.configuration.file_create_mask = "0646".into();
    t.mkdir(&path("/someDir"));
    subject(&fal)?.create_file(&fal, "testfile.txt", "/someDir")?;
    let mode = fal.fs().perms(&path("/someDir/testfile.txt")).unwrap_or(0) & 0o777;
    check_eq!(format!("{mode:o}").parse::<i64>().unwrap_or(0), 646);
    Ok(())
}

fn file_info_identifier(t: &Instance, _: &[Json]) -> Outcome {
    let fixtures = "/repository/typo3/sysext/core/Tests/Functional/Resource/Driver/Fixtures";
    t.copy(&format!("{fixtures}/Dummy.html"), &path("/Dummy.html"));
    t.copy(
        &format!("{fixtures}/LocalDriverFilenameFilter.php"),
        &path("/LocalDriverFilenameFilter.php"),
    );
    let fal = t.fal();
    let driver = subject(&fal)?;
    let info = driver.file_info_by_identifier(&fal, "Dummy.html", &[])?;
    check_eq!(
        typo3_resource::values::string_at(&info, "identifier"),
        "/Dummy.html"
    );
    let info = driver.file_info_by_identifier(&fal, "LocalDriverFilenameFilter.php", &[])?;
    check_eq!(
        typo3_resource::values::string_at(&info, "identifier"),
        "/LocalDriverFilenameFilter.php"
    );
    Ok(())
}

fn file_info_missing(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    subject(&fal)?.file_info_by_identifier(&fal, "/some/file/at/a/random/path", &[])?;
    Ok(())
}

fn files_in_empty_folder(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    check!(
        subject(&fal)?
            .files_in_folder(&fal, "/", 0, 0, false, &[], "", false)?
            .is_empty()
    );
    Ok(())
}

fn files_in_folder(t: &Instance, _: &[Json]) -> Outcome {
    t.mkdir(&path("/aDir"));
    t.file_put_contents(&path("/file1"), "asdfg");
    t.file_put_contents(&path("/file2"), "fdsa");
    let fal = t.fal();
    check_eq!(
        subject(&fal)?.files_in_folder(&fal, "/", 0, 0, false, &[], "", false)?,
        vec!["/file1", "/file2"]
    );
    Ok(())
}

fn files_in_folder_recursive(t: &Instance, _: &[Json]) -> Outcome {
    t.mkdir(&path("/aDir"));
    t.file_put_contents(&path("/aDir/file3"), "asdfgh");
    t.mkdir(&path("/aDir/subDir"));
    t.file_put_contents(&path("/aDir/subDir/file4"), "asklfjklasjkl");
    t.file_put_contents(&path("/file1"), "asdfg");
    t.file_put_contents(&path("/file2"), "fdsa");
    let fal = t.fal();
    check_eq!(
        subject(&fal)?.files_in_folder(&fal, "/", 0, 0, true, &[], "", false)?,
        vec!["/file1", "/file2", "/aDir/file3", "/aDir/subDir/file4"]
    );
    Ok(())
}

fn files_in_missing_folder(t: &Instance, _: &[Json]) -> Outcome {
    t.file_put_contents(&path("/somefile"), "");
    let fal = t.fal();
    subject(&fal)?.files_in_folder(&fal, "somedir/", 0, 0, false, &[], "", false)?;
    Ok(())
}

fn files_in_folder_callback(t: &Instance, _: &[Json]) -> Outcome {
    t.file_put_contents(&path("/file2"), "fdsa");
    let fal = t.fal();
    let callback = NameFilter::callback(
        "TYPO3\\CMS\\Core\\Tests\\Functional\\Resource\\Driver\\LocalDriverTest::callbackStaticTestFunction",
        |_, name, _, _, _| {
            if name == "file2" {
                return Err(Error::exception(
                    class::INVALID_ARGUMENT,
                    1336159604,
                    "$itemName",
                ));
            }
            Ok(FilterResult::Keep)
        },
    );
    subject(&fal)?.files_in_folder(&fal, "/", 0, 0, false, &[callback], "", false)?;
    Ok(())
}

/// `LocalDriverFilenameFilter::filterFilename()`.
fn filename_filter() -> NameFilter {
    NameFilter::callback(
        "TYPO3\\CMS\\Core\\Tests\\Functional\\Resource\\Driver\\Fixtures\\LocalDriverFilenameFilter::filterFilename",
        |_, name, _, _, _| {
            Ok(if name == "fileA" || name == "folderA" {
                FilterResult::Exclude
            } else {
                FilterResult::Keep
            })
        },
    )
}

fn files_in_folder_filtered(t: &Instance, _: &[Json]) -> Outcome {
    t.file_put_contents(&path("/fileA"), "asdfg");
    t.file_put_contents(&path("/fileB"), "fdsa");
    let fal = t.fal();
    let files =
        subject(&fal)?.files_in_folder(&fal, "/", 0, 0, false, &[filename_filter()], "", false)?;
    check!(!files.contains(&"/fileA".to_string()));
    Ok(())
}

fn folders_in_folder(t: &Instance, _: &[Json]) -> Outcome {
    t.mkdir(&path("/dir1"));
    t.mkdir(&path("/dir2"));
    t.file_put_contents(&path("/file"), "asdfg");
    let fal = t.fal();
    check_eq!(
        subject(&fal)?.folders_in_folder(&fal, "/", 0, 0, false, &[], "", false)?,
        vec!["/dir1/", "/dir2/"]
    );
    Ok(())
}

fn folders_in_folder_hidden(t: &Instance, _: &[Json]) -> Outcome {
    t.mkdir(&path("/.someHiddenDir"));
    t.mkdir(&path("/aDir"));
    t.file_put_contents(&path("/file1"), "");
    let fal = t.fal();
    check_eq!(
        subject(&fal)?.folders_in_folder(&fal, "/", 0, 0, false, &[], "", false)?,
        vec!["/.someHiddenDir/", "/aDir/"]
    );
    Ok(())
}

fn folders_in_folder_navigational(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    check!(
        subject(&fal)?
            .folders_in_folder(&fal, "/", 0, 0, false, &[], "", false)?
            .is_empty()
    );
    Ok(())
}

fn folders_in_folder_filtered(t: &Instance, _: &[Json]) -> Outcome {
    t.mkdir(&path("/folderA"));
    t.mkdir(&path("/folderB"));
    let fal = t.fal();
    let folders = subject(&fal)?.folders_in_folder(
        &fal,
        "/",
        0,
        0,
        false,
        &[filename_filter()],
        "",
        false,
    )?;
    check!(!folders.contains(&"/folderA/".to_string()));
    Ok(())
}

fn folders_in_missing_folder(t: &Instance, _: &[Json]) -> Outcome {
    t.file_put_contents(&format!("{BASE}somefile"), "");
    let fal = t.fal();
    subject(&fal)?.folders_in_folder(&fal, "somedir/", 0, 0, false, &[], "", false)?;
    Ok(())
}

fn hashes(t: &Instance, _: &[Json]) -> Outcome {
    t.file_put_contents(&path("/hashFile"), "68b329da9893e34099c7d8ad5cb9c940");
    let fal = t.fal();
    let driver = subject(&fal)?;
    check_eq!(
        driver.hash(&fal, "/hashFile", "md5")?,
        "8c67dbaf0ba22f2e7fbc26413b86051b"
    );
    check_eq!(
        driver.hash(&fal, "/hashFile", "sha1")?,
        "a60cd808ba7a0bcfa37fa7f3fb5998e1b8dbcd9d"
    );
    check_eq!(
        driver.hash(&fal, "/hashFile", "sha256")?,
        "29af08cbe576f38fc22803a03d083b1228321a5b617935a024c678ff985225d2"
    );
    Ok(())
}

fn some_file(t: &Instance, name: &str) {
    t.mkdir(&path("/someDir"));
    t.file_put_contents(&path(&format!("/someDir/{name}")), "asdfgh");
}

fn local_processing_read_only(t: &Instance, _: &[Json]) -> Outcome {
    some_file(t, "someFile");
    let fal = t.fal();
    check_eq!(
        subject(&fal)?.file_for_local_processing(&fal, "/someDir/someFile", false)?,
        path("/someDir/someFile")
    );
    Ok(())
}

fn copy_to_temporary_path(t: &Instance, _: &[Json]) -> Outcome {
    some_file(t, "someFile.ext");
    let fal = t.fal();
    let temporary = subject(&fal)?.copy_file_to_temporary_path(&fal, "/someDir/someFile.ext")?;
    check!(temporary.contains(&format!("{}/transient/", fal.var_path())));
    check_eq!(t.read(&temporary), "asdfgh");
    Ok(())
}

fn permissions_of_file(t: &Instance, _: &[Json]) -> Outcome {
    t.file_put_contents(&path("/someFile"), "");
    std::fs::set_permissions(
        t.real(&path("/someFile")),
        std::os::unix::fs::PermissionsExt::from_mode(0o700),
    )
    .expect("chmod");
    let fal = t.fal();
    check_eq!(subject(&fal)?.permissions(&fal, "/someFile")?, (true, true));
    Ok(())
}

fn permissions_of_folder(t: &Instance, _: &[Json]) -> Outcome {
    t.mkdir(&path("/someFolder"));
    std::fs::set_permissions(
        t.real(&path("/someFolder")),
        std::os::unix::fs::PermissionsExt::from_mode(0o700),
    )
    .expect("chmod");
    let fal = t.fal();
    check_eq!(
        subject(&fal)?.permissions(&fal, "/someFolder")?,
        (true, true)
    );
    Ok(())
}

fn is_within(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    let driver = subject(&fal)?;
    check!(driver.is_within("/someFolder/", "/someFolder/test.jpg")?);
    check!(driver.is_within("/someFolder/", "/someFolder/subFolder/test.jpg")?);
    check!(!driver.is_within("/someFolder/", "/someFolderWithALongName/test.jpg")?);
    Ok(())
}

fn is_within_folders(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    let driver = subject(&fal)?;
    check!(driver.is_within("/someFolder/", "/someFolder/test.jpg")?);
    check!(driver.is_within("/someFolder/", "/someFolder/subfolder/")?);
    Ok(())
}

fn copy_file_within_storage(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    t.file_put_contents(&path("/someFile"), &fal.unique_id("content_"));
    t.mkdir(&path("/targetFolder"));
    subject(&fal)?.copy_file_within_storage(&fal, "/someFile", "/targetFolder/", "someFile")?;
    check_eq!(
        t.read(&path("/someFile")),
        t.read(&path("/targetFolder/someFile"))
    );
    Ok(())
}

fn move_file_within_storage(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    let contents = fal.unique_id("content_");
    t.file_put_contents(&path("/someFile"), &contents);
    t.mkdir(&path("/targetFolder"));
    let identifier =
        subject(&fal)?.move_file_within_storage(&fal, "/someFile", "/targetFolder/", "file")?;
    check_eq!(t.read(&path("/targetFolder/file")), contents);
    check!(!t.file_exists(&path("/someFile")));
    check_eq!(identifier, "/targetFolder/file");
    Ok(())
}

fn metadata_after_move(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    t.file_put_contents(&path("/someFile"), &fal.unique_id("content_"));
    t.mkdir(&path("/targetFolder"));
    let driver = subject(&fal)?;
    let identifier =
        driver.move_file_within_storage(&fal, "/someFile", "/targetFolder/", "file")?;
    let info = driver.file_info_by_identifier(&fal, &identifier, &[])?;
    check_eq!(
        typo3_resource::values::string_at(&info, "identifier"),
        identifier
    );
    Ok(())
}

fn rename_file_in_root(t: &Instance, _: &[Json]) -> Outcome {
    t.file_put_contents(&path("/file"), "");
    let fal = t.fal();
    let driver = subject(&fal)?;
    let identifier = driver.rename_file(&fal, "/file", "newFile")?;
    check!(!t.file_exists(&path("/file")));
    check!(!driver.file_exists(&fal, "/file")?);
    check!(t.file_exists(&path("/newFile")));
    check!(driver.file_exists(&fal, "/newFile")?);
    check_eq!(identifier, "/newFile");
    Ok(())
}

fn rename_file_in_subfolder(t: &Instance, _: &[Json]) -> Outcome {
    t.mkdir(&path("/targetFolder"));
    t.file_put_contents(&path("/targetFolder/file"), "");
    let fal = t.fal();
    let driver = subject(&fal)?;
    let identifier = driver.rename_file(&fal, "/targetFolder/file", "newFile")?;
    check!(!t.file_exists(&path("/targetFolder/file")));
    check!(!driver.file_exists(&fal, "/targetFolder/file")?);
    check!(t.file_exists(&path("/targetFolder/newFile")));
    check!(driver.file_exists(&fal, "/targetFolder/newFile")?);
    check_eq!(identifier, "/targetFolder/newFile");
    Ok(())
}

fn rename_file_existing_target(t: &Instance, _: &[Json]) -> Outcome {
    t.mkdir(&path("/targetFolder"));
    t.file_put_contents(&path("/targetFolder/file"), "");
    t.file_put_contents(&path("/targetFolder/newFile"), "");
    let fal = t.fal();
    subject(&fal)?.rename_file(&fal, "/targetFolder/file", "newFile")?;
    Ok(())
}

fn mapping(map: &[(String, String)], key: &str) -> Result<String, Failure> {
    map.iter()
        .find(|(old, _)| old == key)
        .map(|(_, new)| new.clone())
        .ok_or_else(|| Failure::Assertion(format!("no mapping for {key}")))
}

fn rename_folder_in_root(t: &Instance, _: &[Json]) -> Outcome {
    t.mkdir(&path("/someFolder"));
    let fal = t.fal();
    let driver = subject(&fal)?;
    let map = driver.rename_folder(&fal, "/someFolder/", "newFolder")?;
    check!(!t.file_exists(&path("/someFolder")));
    check!(!driver.folder_exists(&fal, "/someFolder/")?);
    check!(t.file_exists(&path("/newFolder")));
    check!(driver.folder_exists(&fal, "/newFolder/")?);
    check_eq!(mapping(&map, "/someFolder/")?, "/newFolder/");
    Ok(())
}

fn rename_folder_in_subfolder(t: &Instance, _: &[Json]) -> Outcome {
    t.mkdir(&path("/subFolder"));
    t.mkdir(&path("/subFolder/someFolder"));
    let fal = t.fal();
    let driver = subject(&fal)?;
    let map = driver.rename_folder(&fal, "/subFolder/someFolder/", "newFolder")?;
    check!(!t.file_exists(&path("/subFolder/someFolder")));
    check!(!driver.folder_exists(&fal, "/subFolder/someFolder")?);
    check!(t.file_exists(&path("/subFolder/newFolder")));
    check!(driver.folder_exists(&fal, "/subFolder/newFolder")?);
    check_eq!(
        mapping(&map, "/subFolder/someFolder/")?,
        "/subFolder/newFolder/"
    );
    Ok(())
}

fn rename_folder_mapping(t: &Instance, _: &[Json]) -> Outcome {
    t.mkdir(&path("/sourceFolder"));
    t.file_put_contents(&path("/sourceFolder/file2"), "asdfg");
    t.mkdir(&path("/sourceFolder/subFolder"));
    t.file_put_contents(&path("/sourceFolder/subFolder/file"), "asdfg");
    let fal = t.fal();
    let map = subject(&fal)?.rename_folder(&fal, "/sourceFolder/", "newFolder")?;
    check_eq!(mapping(&map, "/sourceFolder/")?, "/newFolder/");
    check_eq!(mapping(&map, "/sourceFolder/file2")?, "/newFolder/file2");
    check_eq!(
        mapping(&map, "/sourceFolder/subFolder/file")?,
        "/newFolder/subFolder/file"
    );
    check_eq!(
        mapping(&map, "/sourceFolder/subFolder/")?,
        "/newFolder/subFolder/"
    );
    Ok(())
}

fn folder_empty(t: &Instance, _: &[Json]) -> Outcome {
    t.mkdir(&path("/emptyFolder"));
    let fal = t.fal();
    check!(subject(&fal)?.is_folder_empty(&fal, "/emptyFolder/")?);
    Ok(())
}

fn folder_with_file(t: &Instance, _: &[Json]) -> Outcome {
    t.mkdir(&path("/folderWithFile"));
    t.file_put_contents(&path("/folderWithFile/someFile"), "");
    let fal = t.fal();
    check!(!subject(&fal)?.is_folder_empty(&fal, "/folderWithFile/")?);
    Ok(())
}

fn folder_with_subfolder(t: &Instance, _: &[Json]) -> Outcome {
    t.mkdir(&path("/folderWithSubFolder"));
    t.mkdir(&path("/folderWithSubFolder/someFolder"));
    let fal = t.fal();
    check!(!subject(&fal)?.is_folder_empty(&fal, "/folderWithSubFolder/")?);
    Ok(())
}

fn move_folder(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    let contents = fal.unique_id("content_");
    t.mkdir(&path("/sourceFolder"));
    t.file_put_contents(&path("/sourceFolder/file"), &contents);
    t.mkdir(&path("/targetFolder"));
    subject(&fal)?.move_folder_within_storage(
        &fal,
        "/sourceFolder/",
        "/targetFolder/",
        "someFolder",
    )?;
    check!(t.file_exists(&path("/targetFolder/someFolder/")));
    check_eq!(t.read(&path("/targetFolder/someFolder/file")), contents);
    check!(!t.file_exists(&path("/sourceFolder")));
    Ok(())
}

fn move_folder_mapping(t: &Instance, _: &[Json]) -> Outcome {
    t.mkdir(&path("/targetFolder"));
    t.mkdir(&path("/sourceFolder"));
    t.file_put_contents(&path("/sourceFolder/file"), "asdfg");
    t.mkdir(&path("/sourceFolder/subFolder"));
    t.file_put_contents(&path("/sourceFolder/subFolder/file"), "asdfg");
    let fal = t.fal();
    let map = subject(&fal)?.move_folder_within_storage(
        &fal,
        "/sourceFolder/",
        "/targetFolder/",
        "sourceFolder",
    )?;
    check_eq!(
        mapping(&map, "/sourceFolder/file")?,
        "/targetFolder/sourceFolder/file"
    );
    check_eq!(
        mapping(&map, "/sourceFolder/subFolder/file")?,
        "/targetFolder/sourceFolder/subFolder/file"
    );
    check_eq!(
        mapping(&map, "/sourceFolder/subFolder/")?,
        "/targetFolder/sourceFolder/subFolder/"
    );
    Ok(())
}

fn move_folder_with_new_name(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    t.mkdir(&path("/sourceFolder"));
    t.file_put_contents(&path("/sourceFolder/file"), &fal.unique_id("content_"));
    t.mkdir(&path("/targetFolder"));
    subject(&fal)?.move_folder_within_storage(
        &fal,
        "/sourceFolder/",
        "/targetFolder/",
        "newFolder",
    )?;
    check!(t.file_exists(&path("/targetFolder/newFolder/")));
    Ok(())
}

fn copy_folder_with_file(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    t.mkdir(&path("/sourceFolder"));
    t.file_put_contents(&path("/sourceFolder/file"), &fal.unique_id("name_"));
    t.mkdir(&path("/targetFolder"));
    subject(&fal)?.copy_folder_within_storage(
        &fal,
        "/sourceFolder/",
        "/targetFolder/",
        "newFolderName",
    )?;
    check!(t.real(&path("/targetFolder/newFolderName/file")).is_file());
    Ok(())
}

fn copy_folder_with_subfolder(t: &Instance, _: &[Json]) -> Outcome {
    t.mkdir(&path("/sourceFolder"));
    t.mkdir(&path("/sourceFolder/subFolder"));
    t.mkdir(&path("/targetFolder"));
    let fal = t.fal();
    subject(&fal)?.copy_folder_within_storage(
        &fal,
        "/sourceFolder/",
        "/targetFolder/",
        "newFolderName",
    )?;
    check!(t.is_dir(&path("/targetFolder/newFolderName/subFolder")));
    Ok(())
}

fn copy_folder_with_file_in_subfolder(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    t.mkdir(&path("/sourceFolder"));
    t.mkdir(&path("/sourceFolder/subFolder"));
    t.file_put_contents(
        &path("/sourceFolder/subFolder/file"),
        &fal.unique_id("content_"),
    );
    t.mkdir(&path("/targetFolder"));
    subject(&fal)?.copy_folder_within_storage(
        &fal,
        "/sourceFolder/",
        "/targetFolder/",
        "newFolderName",
    )?;
    check!(
        t.real(&path("/targetFolder/newFolderName/subFolder/file"))
            .is_file()
    );
    Ok(())
}

fn sanitize_utf8(t: &Instance, arguments: &[Json]) -> Outcome {
    let mut fal = t.fal();
    fal.configuration.utf8_filesystem = true;
    check_eq!(
        subject(&fal)?.sanitize_file_name(&fal, arguments[0].as_str().unwrap_or_default())?,
        arguments[1].as_str().unwrap_or_default()
    );
    Ok(())
}

fn sanitize_non_utf8(t: &Instance, arguments: &[Json]) -> Outcome {
    let mut fal = t.fal();
    fal.configuration.utf8_filesystem = false;
    check_eq!(
        subject(&fal)?.sanitize_file_name(&fal, arguments[0].as_str().unwrap_or_default())?,
        arguments[1].as_str().unwrap_or_default()
    );
    Ok(())
}

fn sanitize_invalid(t: &Instance, _: &[Json]) -> Outcome {
    let mut fal = t.fal();
    fal.configuration.utf8_filesystem = true;
    subject(&fal)?.sanitize_file_name(&fal, "")?;
    Ok(())
}

fn filter_closure(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    let closure = NameFilter::callback("Closure", |_, _, _, _, _| {
        Err(Error::exception(
            class::EXCEPTION,
            1463073434,
            "I was called!",
        ))
    });
    subject(&fal)?.apply_filter_methods_to_directory_item(&fal, &[closure], "", "", "")?;
    Ok(())
}
