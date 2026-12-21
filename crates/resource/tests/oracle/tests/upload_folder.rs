//! `Functional\Resource\DefaultUploadFolderResolverTest`. The TSconfig values and the storages of
//! the users come from the database of the test (the parsing of TSconfig and the groups of
//! backend users are not part of FAL).

use serde_json::Value as Json;
use typo3_resource::default_upload_folder;
use typo3_resource::{ApplicationType, Fal, Folder, Request, User, storage_repository};

use crate::oracle::{Failure, Instance, Outcome, TestFn};
use crate::{check, check_eq};

pub fn tests() -> Vec<(&'static str, TestFn)> {
    vec![
        (
            "resolveFallsBackToUserConfigIfPageConfigIsNotAccessible",
            falls_back_to_user_config,
        ),
        ("resolveWithUserAndPageConfigTest", user_and_page_config),
        ("resolveWithUserConfigTest", user_config),
        ("resolveWithoutConfigTest", without_config),
        ("getDefaultUploadFolderForUserTest", for_user),
        (
            "getDefaultUploadFolderForUserWithoutConfigTest",
            for_user_without_config,
        ),
        (
            "getDefaultUploadFolderForUserWithoutExistingFolderTest",
            for_user_without_folder,
        ),
        ("getDefaultUploadFolderForPageTest", for_page),
        (
            "getDefaultUploadFolderForPageWithoutExistingFolderTest",
            for_page_without_folder,
        ),
        (
            "afterDefaultUploadFolderWasResolvedEventIsDispatched",
            event_is_dispatched,
        ),
        (
            "afterDefaultUploadFolderWasResolvedEventChangedResult",
            event_changes_result,
        ),
    ]
}

/// `options.defaultUploadFolder` of a TSconfig field.
fn upload_folder_option(ts_config: &str) -> String {
    ts_config
        .lines()
        .find_map(|line| {
            line.trim()
                .strip_prefix("options.defaultUploadFolder")
                .map(|rest| rest.trim().trim_start_matches('=').trim().to_string())
        })
        .unwrap_or_default()
}

fn field(t: &Instance, table: &str, uid: i64, column: &str) -> String {
    t.connection
        .fetch_all(
            &format!("SELECT {column} FROM {table} WHERE uid = :uid"),
            &[(":uid".into(), uid.into())],
        )
        .expect("query")
        .first()
        .map(|row| row[column].as_string())
        .unwrap_or_default()
}

/// `setUpBackendUser()` with the file mounts and permissions of the user record.
fn user(t: &Instance, fal: &mut Fal, uid: i64) {
    t.set_up_backend_user_any(fal, uid);
    let admin = field(t, "be_users", uid, "admin") == "1";
    let mut file_mounts = Vec::new();
    for mount in field(t, "be_users", uid, "file_mountpoints")
        .split(',')
        .filter(|uid| !uid.is_empty())
    {
        let rows = t
            .connection
            .fetch_all(
                "SELECT * FROM sys_filemounts WHERE uid = :uid",
                &[(":uid".into(), mount.parse::<i64>().unwrap_or(0).into())],
            )
            .expect("query");
        file_mounts.extend(rows.iter().map(typo3_resource::values::row_to_array));
    }
    let mut file_permissions: Vec<(String, bool)> = [
        "addFile",
        "readFile",
        "writeFile",
        "copyFile",
        "moveFile",
        "renameFile",
        "deleteFile",
        "addFolder",
        "readFolder",
        "writeFolder",
        "copyFolder",
        "moveFolder",
        "renameFolder",
        "deleteFolder",
        "recursivedeleteFolder",
    ]
    .iter()
    .map(|permission| (permission.to_string(), admin))
    .collect();
    for permission in field(t, "be_users", uid, "file_permissions")
        .split(',')
        .map(str::trim)
    {
        if let Some(entry) = file_permissions
            .iter_mut()
            .find(|(name, _)| name == permission)
        {
            entry.1 = true;
        }
    }
    fal.user = Some(User {
        uid,
        admin,
        export_enabled: admin,
        file_permissions,
        file_mounts,
        ..User::default()
    });
}

fn user_folder(t: &Instance, uid: i64) -> String {
    upload_folder_option(&field(t, "be_users", uid, "TSconfig"))
}

fn page_folder(t: &Instance, uid: i64) -> String {
    upload_folder_option(&field(t, "pages", uid, "TSconfig"))
}

fn combined(folder: &Option<Folder>) -> Result<String, Failure> {
    folder
        .as_ref()
        .map(Folder::combined_identifier)
        .ok_or_else(|| Failure::Assertion("no folder".into()))
}

fn resolve(
    t: &Instance,
    fal: &Fal,
    uid: i64,
    page: Option<i64>,
) -> Result<Option<Folder>, Failure> {
    let storages = storage_repository::find_all(fal)?;
    let page = page.map(|page| page_folder(t, page));
    Ok(default_upload_folder::resolve(
        fal,
        &user_folder(t, uid),
        page.as_deref(),
        &storages,
        None,
    )?)
}

fn mkdir(t: &Instance, fal: &Fal, path: &str) {
    fal.fs()
        .general_mkdir(&fal.configuration, &format!("/instance/fileadmin/{path}/"));
    let _ = t;
}

fn falls_back_to_user_config(t: &Instance, _: &[Json]) -> Outcome {
    let mut fal = t.fal();
    mkdir(t, &fal, "editor_upload");
    mkdir(t, &fal, "page_upload");
    fal.request = Some(Request {
        application: ApplicationType::Backend,
        entry_script_url: String::new(),
        eid: false,
    });
    user(t, &mut fal, 3);
    check_eq!(
        combined(&resolve(t, &fal, 3, Some(1))?)?,
        "1:/editor_upload/"
    );
    Ok(())
}

fn user_and_page_config(t: &Instance, _: &[Json]) -> Outcome {
    let mut fal = t.fal();
    mkdir(t, &fal, "page_upload");
    user(t, &mut fal, 1);
    check_eq!(combined(&resolve(t, &fal, 1, Some(1))?)?, "1:/page_upload/");
    Ok(())
}

fn user_config(t: &Instance, _: &[Json]) -> Outcome {
    let mut fal = t.fal();
    mkdir(t, &fal, "admin_upload");
    user(t, &mut fal, 1);
    check_eq!(combined(&resolve(t, &fal, 1, None)?)?, "1:/admin_upload/");
    Ok(())
}

fn without_config(t: &Instance, _: &[Json]) -> Outcome {
    let mut fal = t.fal();
    user(t, &mut fal, 2);
    check_eq!(combined(&resolve(t, &fal, 2, None)?)?, "1:/user_upload/");
    Ok(())
}

fn for_user(t: &Instance, _: &[Json]) -> Outcome {
    let mut fal = t.fal();
    mkdir(t, &fal, "admin_upload");
    user(t, &mut fal, 1);
    check_eq!(
        combined(&default_upload_folder::for_user(&fal, &user_folder(t, 1))?)?,
        "1:/admin_upload/"
    );
    Ok(())
}

fn for_user_without_config(t: &Instance, _: &[Json]) -> Outcome {
    let mut fal = t.fal();
    user(t, &mut fal, 2);
    check!(default_upload_folder::for_user(&fal, &user_folder(t, 2))?.is_none());
    Ok(())
}

fn for_user_without_folder(t: &Instance, _: &[Json]) -> Outcome {
    let mut fal = t.fal();
    user(t, &mut fal, 1);
    check!(default_upload_folder::for_user(&fal, &user_folder(t, 1))?.is_none());
    Ok(())
}

fn for_page(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    mkdir(t, &fal, "page_upload");
    check_eq!(
        combined(&default_upload_folder::for_page(&fal, &page_folder(t, 1))?)?,
        "1:/page_upload/"
    );
    Ok(())
}

fn for_page_without_folder(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    check!(default_upload_folder::for_page(&fal, &page_folder(t, 1))?.is_none());
    Ok(())
}

fn event_is_dispatched(t: &Instance, _: &[Json]) -> Outcome {
    let mut fal = t.fal();
    mkdir(t, &fal, "admin_upload");
    user(t, &mut fal, 1);
    let seen = std::cell::RefCell::new(None);
    let listener = |folder: Option<&Folder>| {
        *seen.borrow_mut() = folder.cloned();
        None
    };
    let storages = storage_repository::find_all(&fal)?;
    let result =
        default_upload_folder::resolve(&fal, &user_folder(t, 1), None, &storages, Some(&listener))?;
    check!(result == *seen.borrow());
    Ok(())
}

fn event_changes_result(t: &Instance, _: &[Json]) -> Outcome {
    let mut fal = t.fal();
    mkdir(t, &fal, "admin_upload");
    user(t, &mut fal, 1);
    let fal_ref = &fal;
    let listener = |folder: Option<&Folder>| {
        folder.and_then(|folder| folder.storage().get_folder(fal_ref, "/", false).ok())
    };
    let storages = storage_repository::find_all(&fal)?;
    let result =
        default_upload_folder::resolve(&fal, &user_folder(t, 1), None, &storages, Some(&listener))?;
    check_eq!(combined(&result)?, "1:/");
    Ok(())
}
