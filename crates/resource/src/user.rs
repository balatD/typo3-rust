//! The FAL parts of `BackendUserAuthentication`: file mounts (`getFileMountRecords()`), file
//! permissions (`getFilePermissions()`), the storages of a user (`getFileStorages()`) and the
//! user TSconfig FAL reads, from the data of the logged-in user the host provides.

use std::rc::Rc;

use indexmap::IndexMap;
use typo3_database::{Order, Restriction};
use typo3_php::{Array, Value};

use crate::storage::ResourceStorage;
use crate::values::{get, int, int_at, string, string_at};
use crate::{Error, Fal, User, class, storage_repository};

/// What FAL reads of a logged-in backend user (`$GLOBALS['BE_USER']`).
#[derive(Debug, Clone, Default)]
pub struct BackendUserData {
    pub uid: i64,
    pub username: String,
    pub admin: bool,
    pub workspace: i64,
    /// `$user['options']` (the mount options of the groups).
    pub options: i64,
    /// `$groupData['filemounts']`.
    pub file_mounts: String,
    /// `$groupData['file_permissions']`.
    pub file_permissions: String,
    /// `$userGroups`: uid and title of each group.
    pub groups: Vec<(i64, String)>,
    /// `getTSConfig()`.
    pub ts_config: Array,
    /// `$uc`.
    pub uc: Array,
    /// `$GLOBALS['TYPO3_CONF_VARS']['BE']['userHomePath']`.
    pub user_home_path: String,
    /// `$GLOBALS['TYPO3_CONF_VARS']['BE']['groupHomePath']`.
    pub group_home_path: String,
    /// `$GLOBALS['TYPO3_CONF_VARS']['BE']['userUploadDir']`.
    pub user_upload_dir: String,
}

/// The names of `getFilePermissions()` in their order.
pub const FILE_PERMISSIONS: [&str; 15] = [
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
];

fn ts_path<'a>(array: &'a Array, keys: &[&str]) -> Option<&'a Value> {
    let (first, rest) = keys.split_first()?;
    let value = get(array, first)?;
    if rest.is_empty() {
        return Some(value);
    }
    match value {
        Value::Array(nested) => ts_path(nested, rest),
        _ => None,
    }
}

/// `GeneralUtility::trimExplode($delimiter, $list, true)`.
fn trim_explode(delimiter: char, list: &str) -> Vec<String> {
    list.split(delimiter)
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect()
}

/// `getFilePermissions()`.
pub fn file_permissions(data: &BackendUserData) -> Vec<(String, bool)> {
    let mut permissions: IndexMap<String, bool> = FILE_PERMISSIONS
        .iter()
        .map(|name| (name.to_string(), false))
        .collect();
    if data.admin {
        // array_map(is_bool(...)): every value of the defaults is a bool
        for value in permissions.values_mut() {
            *value = true;
        }
        return permissions.into_iter().collect();
    }
    for permission in trim_explode(',', &data.file_permissions) {
        permissions.insert(permission, true);
    }
    if let Some(Value::Array(defaults)) =
        ts_path(&data.ts_config, &["permissions.", "file.", "default."])
    {
        for (permission, value) in defaults.iter() {
            permissions.insert(crate::values::key_string(permission), value.to_bool());
        }
    }
    permissions.into_iter().collect()
}

/// `permissions.file.storage.<uid>.` of the user TSconfig by storage uid.
pub fn storage_permissions(data: &BackendUserData) -> Vec<(i64, Vec<(String, String)>)> {
    let Some(Value::Array(storages)) =
        ts_path(&data.ts_config, &["permissions.", "file.", "storage."])
    else {
        return Vec::new();
    };
    storages
        .iter()
        .filter_map(|(key, value)| {
            let key = crate::values::key_string(key);
            let uid = key.strip_suffix('.')?;
            let Value::Array(permissions) = value else {
                return None;
            };
            Some((
                int(&Value::from(uid)),
                permissions
                    .iter()
                    .map(|(name, value)| (crate::values::key_string(name), string(value)))
                    .collect(),
            ))
        })
        .collect()
}

/// `getFileMountRecords()`: the file mounts of the user and the groups, the read-only mounts of
/// `options.folderTree.altElementBrowserMountPoints` and the home folders, by key.
pub fn file_mount_records(
    fal: &Fal,
    data: &BackendUserData,
) -> Result<IndexMap<String, Array>, Error> {
    let mut records: IndexMap<String, Array> = IndexMap::new();
    let mut mounts: Vec<i64> = Vec::new();
    for uid in data
        .file_mounts
        .split(',')
        .map(|uid| int(&Value::from(uid.trim())))
    {
        if uid != 0 && !mounts.contains(&uid) {
            mounts.push(uid);
        }
    }
    if data.workspace > 0 {
        return Err(Error::unsupported("the file mounts of workspace records"));
    }
    if !mounts.is_empty() {
        let mut query = fal.query_with(&[
            Restriction::Deleted,
            Restriction::Hidden,
            Restriction::RootLevel {
                table_names: Vec::new(),
            },
        ]);
        let parameters = query.create_named_parameter_array(mounts.clone());
        let condition = query.expr().in_list("uid", &parameters);
        query
            .select(&["*"])
            .from("sys_filemounts", None)
            .and_where(condition);
        let default_sorting = fal
            .tca
            .ctrl("sys_filemounts")
            .and_then(|ctrl| ctrl.get("default_sortby"))
            .and_then(|value| value.as_str())
            .map(str::to_string)
            .unwrap_or_default();
        if default_sorting.trim().is_empty() {
            query.order_by("sorting", Order::Asc);
        } else {
            for ordering in default_sorting.split(',') {
                let mut parts = ordering.split_whitespace();
                let Some(field) = parts.next() else {
                    continue;
                };
                let order = match parts.next() {
                    Some(direction) if direction.eq_ignore_ascii_case("DESC") => Order::Desc,
                    _ => Order::Asc,
                };
                query.order_by(field, order);
            }
        }
        for row in query.fetch_all()? {
            let row = fal.row(&row);
            let suffix = if crate::values::truthy_at(&row, "read_only") {
                "-readonly"
            } else {
                ""
            };
            records.insert(format!("{}{suffix}", string_at(&row, "identifier")), row);
        }
    }
    let read_only = ts_path(
        &data.ts_config,
        &["options.", "folderTree.", "altElementBrowserMountPoints"],
    )
    .map(string)
    .unwrap_or_default();
    let read_only = read_only.trim();
    if !read_only.is_empty() {
        let default_storage = storage_repository::default_storage_uid(fal)?;
        for mount_point in typo3_core::php::trim_explode(",", read_only, false) {
            let configuration = typo3_core::php::trim_explode(":", mount_point, false);
            let (storage, path) = if configuration.len() == 2 {
                (
                    int(&Value::from(configuration[0])),
                    configuration[1].to_string(),
                )
            } else {
                let Some(storage) = default_storage else {
                    return Err(Error::exception(
                        class::RUNTIME,
                        1404472382,
                        "Read only mount points have been defined in user TSconfig without specific storage, but a default storage could not be resolved.",
                    ));
                };
                (
                    storage,
                    configuration
                        .first()
                        .map(|path| path.to_string())
                        .unwrap_or_default(),
                )
            };
            records.insert(
                format!("{storage}{path}-readonly"),
                [
                    ("base", Value::Int(storage)),
                    ("identifier", Value::from(format!("{storage}:{path}"))),
                    ("title", Value::from(path.as_str())),
                    ("path", Value::from(path.as_str())),
                    ("read_only", Value::Bool(true)),
                ]
                .into_iter()
                .collect(),
            );
        }
    }
    let home_mount =
        |storage: i64, path: String, title: &str, records: &mut IndexMap<String, Array>| {
            records.insert(
                format!("{storage}{path}"),
                [
                    ("base", Value::Int(storage)),
                    ("identifier", Value::from(format!("{storage}:{path}"))),
                    ("title", Value::from(title)),
                    ("path", Value::from(path.as_str())),
                    ("read_only", Value::Bool(false)),
                    ("user_mount", Value::Bool(true)),
                ]
                .into_iter()
                .collect(),
            );
        };
    if !data.user_home_path.is_empty() && data.user_home_path != "0" {
        let (storage, filter) = data
            .user_home_path
            .split_once(':')
            .unwrap_or((data.user_home_path.as_str(), ""));
        let storage = int(&Value::from(storage));
        let filter = format!("/{}", filter.trim_start_matches('/'));
        if storage > 0 {
            let path = format!(
                "{filter}{}_{}{}",
                data.uid, data.username, data.user_upload_dir
            );
            home_mount(storage, path, &data.username, &mut records);
            let path = format!("{filter}{}{}", data.uid, data.user_upload_dir);
            home_mount(storage, path, &data.username, &mut records);
        }
    }
    // BackendGroupMountOption::shouldUserIncludeFileMountsFromAssociatedGroups()
    if !data.group_home_path.is_empty() && data.options & 2 != 0 {
        let (storage, filter) = data
            .group_home_path
            .split_once(':')
            .unwrap_or((data.group_home_path.as_str(), ""));
        let storage = int(&Value::from(storage));
        let filter = format!("/{}", filter.trim_start_matches('/'));
        if storage > 0 {
            for (uid, title) in &data.groups {
                home_mount(storage, format!("{filter}{uid}"), title, &mut records);
            }
        }
    }
    Ok(records)
}

/// `isExportEnabled()`.
pub fn is_export_enabled(data: &BackendUserData) -> bool {
    data.admin
        || ts_path(
            &data.ts_config,
            &["options.", "impexp.", "enableExportForNonAdminUser"],
        )
        .is_some_and(|value| int(value) != 0)
}

/// The `User` FAL works with: `getFilePermissions()`, `getFileMountRecords()`, the storage
/// permissions of the TSconfig and `isExportEnabled()`.
pub fn user(fal: &Fal, data: &BackendUserData) -> Result<User, Error> {
    Ok(User {
        uid: data.uid,
        admin: data.admin,
        workspace: data.workspace,
        file_permissions: file_permissions(data),
        file_mounts: file_mount_records(fal, data)?.into_values().collect(),
        storage_permissions: storage_permissions(data),
        export_enabled: is_export_enabled(data),
    })
}

/// `getFileStorages()`: all storages for administrators, the storages of the file mounts
/// otherwise; `evaluateUserSpecificFileFilterSettings()` applies the hidden files setting.
pub fn file_storages(fal: &Fal, data: &BackendUserData) -> Result<Vec<Rc<ResourceStorage>>, Error> {
    let mut storages: IndexMap<i64, Rc<ResourceStorage>> = IndexMap::new();
    if data.admin {
        for storage in storage_repository::find_all(fal)? {
            storages.insert(storage.uid(), storage);
        }
    } else {
        let mounts = match &fal.user {
            Some(user) => user.file_mounts.clone(),
            None => file_mount_records(fal, data)?.into_values().collect(),
        };
        for row in mounts {
            let identifier = string_at(&row, "identifier");
            if !identifier.contains(':') {
                continue;
            }
            let base = typo3_core::php::trim_explode(":", &identifier, true);
            let base = base.first().map_or(0, |base| int(&Value::from(*base)));
            if !storages.contains_key(&base)
                && let Some(storage) = storage_repository::find_by_uid(fal, base)?
            {
                storages.insert(storage.uid(), storage);
            }
        }
    }
    evaluate_user_specific_file_filter_settings(fal, data);
    Ok(storages.into_values().collect())
}

/// `evaluateUserSpecificFileFilterSettings()`.
pub fn evaluate_user_specific_file_filter_settings(fal: &Fal, data: &BackendUserData) {
    if crate::values::truthy_at(&data.uc, "showHiddenFilesAndFolders") {
        fal.set_show_hidden_files_and_folders(true);
    }
}

/// The uid of a file mount row (`int_at` for rows without uid gives 0).
pub fn mount_uid(row: &Array) -> i64 {
    int_at(row, "uid")
}
