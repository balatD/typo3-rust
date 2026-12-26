//! `StorageRepository`, `LocalPath` and the `StoragePermissionsAspect` that sets up storages for
//! backend users.

use std::rc::Rc;

use typo3_core::path::{canonical_path, common_prefix};
use typo3_php::{Array, Value};

use crate::driver::{Driver, LocalDriver};
use crate::event::AfterResourceStorageInitializationEvent;
use crate::storage::ResourceStorage;
use crate::values::{self, get, int_at, string_at};
use crate::{Error, Fal, class};

/// `LocalPath`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalPath {
    pub raw: String,
    pub relative: Option<String>,
    pub absolute: String,
    pub is_absolute: bool,
}

impl LocalPath {
    pub fn new(fal: &Fal, value: &str, is_absolute: bool) -> Self {
        let mut value = format!("/{}", canonical_path(value).trim_matches('/'));
        if value != "/" {
            value.push('/');
        }
        let public_path = fal.public_path();
        if is_absolute {
            let relative = value.strip_prefix(public_path).map(str::to_string);
            Self {
                raw: value.clone(),
                relative,
                absolute: value,
                is_absolute,
            }
        } else {
            Self {
                raw: value.clone(),
                relative: Some(value.clone()),
                absolute: format!("{}/", canonical_path(&format!("{public_path}{value}"))),
                is_absolute,
            }
        }
    }
}

/// `initializeLocalCache()`: the rows by uid, ordered by name; without any storage the
/// `fileadmin/` storage is created.
fn storage_rows(fal: &Fal) -> Result<Vec<(i64, Array)>, Error> {
    if let Some(rows) = fal.state.borrow().storage_rows.clone() {
        return Ok(rows);
    }
    let mut query = fal.query();
    query
        .select(&["*"])
        .from("sys_file_storage", None)
        .order_by("name", typo3_database::Order::Asc);
    let mut rows: Vec<(i64, Array)> = Vec::new();
    for row in query.fetch_all()? {
        let row = fal.row(&row);
        if values::truthy_at(&row, "uid") {
            let uid = int_at(&row, "uid");
            match rows.iter_mut().find(|(existing, _)| *existing == uid) {
                Some(existing) => existing.1 = row,
                None => rows.push((uid, row)),
            }
        }
    }
    fal.state.borrow_mut().storage_rows = Some(rows.clone());
    if rows.is_empty() {
        let mut count = fal.query_with(&[]);
        count.count("uid").from("sys_file_storage", None);
        let count = count.fetch_one_value()?.map_or(0, |value| value.as_int());
        if count == 0 {
            let fileadmin = fal.configuration.fileadmin_dir.clone();
            let uid = create_local_storage(
                fal,
                fileadmin.trim_end_matches('/'),
                &fileadmin,
                "relative",
                "This is the local fileadmin/ directory. This storage mount has been created automatically by TYPO3.",
                true,
            )?;
            if uid > 0 {
                flush(fal);
                return storage_rows(fal);
            }
        }
    }
    Ok(rows)
}

/// `getDefaultStorage()`.
pub fn default_storage(fal: &Fal) -> Result<Option<Rc<ResourceStorage>>, Error> {
    Ok(find_all(fal)?
        .into_iter()
        .find(|storage| storage.is_default()))
}

/// `getDefaultStorageUid()`.
pub fn default_storage_uid(fal: &Fal) -> Result<Option<i64>, Error> {
    Ok(storage_rows(fal)?
        .into_iter()
        .find(|(_, row)| values::truthy_at(row, "is_default"))
        .map(|(uid, _)| uid))
}

/// `findByUid()`.
pub fn find_by_uid(fal: &Fal, uid: i64) -> Result<Option<Rc<ResourceStorage>>, Error> {
    let rows = storage_rows(fal)?;
    let row = rows
        .iter()
        .find(|(existing, _)| *existing == uid)
        .map(|(_, row)| row.clone());
    if row.is_some() || uid == 0 {
        return Ok(Some(get_storage_object(
            fal,
            uid,
            row.unwrap_or_default(),
            None,
        )?));
    }
    Ok(None)
}

/// `findByCombinedIdentifier()`.
pub fn find_by_combined_identifier(
    fal: &Fal,
    identifier: &str,
) -> Result<Option<Rc<ResourceStorage>>, Error> {
    let parts = typo3_core::php::trim_explode(":", identifier, false);
    if parts.len() == 2 {
        return find_by_uid(fal, values::int(&Value::from(parts[0])));
    }
    Ok(None)
}

fn fetch_record_data_by_uid(fal: &Fal, uid: i64) -> Result<Array, Error> {
    storage_rows(fal)?
        .into_iter()
        .find(|(existing, _)| *existing == uid)
        .map(|(_, row)| row)
        .ok_or_else(|| {
            Error::exception(
                class::INVALID_ARGUMENT,
                1599235454,
                format!("No storage found with uid \"{uid}\"."),
            )
        })
}

/// `flush()`.
pub fn flush(fal: &Fal) {
    let instances: Vec<Rc<ResourceStorage>> = {
        let mut state = fal.state.borrow_mut();
        state.storage_rows = None;
        state.local_storage_paths = None;
        state
            .storage_instances
            .drain()
            .map(|(_, storage)| storage)
            .collect()
    };
    drop(instances);
}

/// `findByStorageType()`.
pub fn find_by_storage_type(
    fal: &Fal,
    storage_type: &str,
) -> Result<Vec<Rc<ResourceStorage>>, Error> {
    let mut storages = Vec::new();
    for (uid, row) in storage_rows(fal)? {
        if string_at(&row, "driver") != storage_type {
            continue;
        }
        if driver_exists(&string_at(&row, "driver")) {
            storages.push(get_storage_object(fal, uid, row, None)?);
        }
    }
    Ok(storages)
}

/// `findAll()`.
pub fn find_all(fal: &Fal) -> Result<Vec<Rc<ResourceStorage>>, Error> {
    let mut storages = Vec::new();
    for (uid, row) in storage_rows(fal)? {
        if driver_exists(&string_at(&row, "driver")) {
            storages.push(get_storage_object(fal, uid, row, None)?);
        }
    }
    Ok(storages)
}

/// `DriverRegistry::driverExists()`: only the `Local` driver is registered.
pub fn driver_exists(driver: &str) -> bool {
    driver == "Local"
}

/// `createLocalStorage()`.
pub fn create_local_storage(
    fal: &Fal,
    name: &str,
    base_path: &str,
    path_type: &str,
    description: &str,
    default: bool,
) -> Result<i64, Error> {
    let case_sensitive = test_case_sensitivity(
        fal,
        &if path_type == "relative" {
            format!("{}/{base_path}", fal.public_path())
        } else {
            base_path.to_string()
        },
    );
    let xml = crate::flexform::local_driver_configuration_xml(
        &format!("{}/", base_path.trim_end_matches('/')),
        path_type,
        case_sensitive,
    );
    let mut row = typo3_database::Row::new();
    let mut set = |column: &str, value: typo3_database::Value| {
        row.insert(column.to_string(), value);
    };
    set("pid", 0.into());
    set("tstamp", fal.exec_time().into());
    set("crdate", fal.exec_time().into());
    set("name", name.into());
    set("description", description.into());
    set("driver", "Local".into());
    set("configuration", xml.as_str().into());
    set("is_online", 1.into());
    set("auto_extract_metadata", 1.into());
    set("is_browsable", 1.into());
    set("is_public", 1.into());
    set("is_writable", 1.into());
    set("is_default", i64::from(default).into());
    fal.connection.insert_typed("sys_file_storage", &row)?;
    let uid = fal.connection.last_insert_id()?;
    flush(fal);
    Ok(uid)
}

/// `testCaseSensitivity()`.
fn test_case_sensitivity(fal: &Fal, absolute_path: &str) -> bool {
    let fs = fal.fs();
    let path = format!("{}/aAbB", absolute_path.trim_end_matches('/'));
    let existed = fs.file_exists(&path);
    if !existed {
        fs.touch(&path, None);
    }
    let case_sensitive =
        !(fs.file_exists(&path.to_uppercase()) && fs.file_exists(&path.to_lowercase()));
    if !existed {
        fs.unlink(&path);
    }
    case_sensitive
}

/// `getStorageObject()`: the cached storage of the uid; uid 0 with a file identifier is resolved
/// to the storage with the longest matching base path (the identifier becomes relative to it).
pub fn get_storage_object(
    fal: &Fal,
    uid: i64,
    record: Array,
    file_identifier: Option<&mut String>,
) -> Result<Rc<ResourceStorage>, Error> {
    let mut uid = uid;
    if uid == 0
        && let Some(identifier) = file_identifier
    {
        uid = find_best_matching_storage_by_local_path(fal, identifier)?;
    }
    if let Some(storage) = fal.state.borrow().storage_instances.get(&uid) {
        return Ok(storage.clone());
    }
    let mut record = record;
    let mut configuration = None;
    if uid == 0 {
        record = [
            ("uid", Value::Int(0)),
            ("pid", Value::Int(0)),
            ("name", Value::from("Fallback Storage")),
            (
                "description",
                Value::from("Internal storage, mounting the main TYPO3_site directory."),
            ),
            ("driver", Value::from("Local")),
            (
                "processingfolder",
                Value::from("typo3temp/assets/_processed_/"),
            ),
            ("configuration", Value::from("")),
            ("is_online", Value::Bool(true)),
            ("is_browsable", Value::Bool(true)),
            ("is_public", Value::Bool(true)),
            ("is_writable", Value::Bool(true)),
            ("is_default", Value::Bool(false)),
        ]
        .into_iter()
        .collect();
        configuration = Some(
            [
                ("basePath", Value::from(fal.public_path())),
                ("pathType", Value::from("absolute")),
            ]
            .into_iter()
            .collect(),
        );
    } else if record.is_empty() || int_at(&record, "uid") != uid {
        record = fetch_record_data_by_uid(fal, uid)?;
    }
    let storage = create_storage_object(fal, record, configuration)?;
    apply_user_permissions(fal, &storage)?;
    let event = || AfterResourceStorageInitializationEvent {
        storage: storage.clone(),
    };
    let event = fal.events.dispatch(event)?;
    let storage = event.map_or(storage, |event| event.storage);
    fal.state
        .borrow_mut()
        .storage_instances
        .insert(uid, storage.clone());
    Ok(storage)
}

/// `findBestMatchingStorageByLocalPath()`.
pub fn find_best_matching_storage_by_local_path(
    fal: &Fal,
    local_path: &mut String,
) -> Result<i64, Error> {
    let paths = local_storage_paths(fal)?;
    let mut path = canonical_path(local_path);
    if !path.starts_with('/') {
        path = format!("/{path}");
    }
    let mut best_uid = 0;
    let mut best_length = 0;
    for (uid, base_path) in &paths {
        if let Some(relative) = &base_path.relative
            && let Some(prefix) = common_prefix(&[relative, &path])
        {
            let length = prefix.len();
            if length >= relative.len() && length > best_length {
                best_uid = *uid;
                best_length = length;
            }
        }
        if let Some(prefix) = common_prefix(&[&base_path.absolute, &path]) {
            let length = prefix.len();
            if length >= base_path.absolute.len() && length > best_length {
                best_uid = *uid;
                best_length = length;
            }
        }
    }
    if best_length > 0 {
        path = path.get(best_length - 1..).unwrap_or_default().to_string();
    }
    *local_path = path;
    Ok(best_uid)
}

fn local_storage_paths(fal: &Fal) -> Result<Vec<(i64, LocalPath)>, Error> {
    if let Some(paths) = fal.state.borrow().local_storage_paths.clone() {
        return Ok(paths);
    }
    let mut paths = vec![(0, LocalPath::new(fal, fal.public_path(), true))];
    for storage in find_by_storage_type(fal, "Local")? {
        let configuration = storage.configuration();
        let (Some(base_path), Some(path_type)) = (
            get(&configuration, "basePath"),
            get(&configuration, "pathType"),
        ) else {
            continue;
        };
        if base_path.is_null() || path_type.is_null() {
            continue;
        }
        let is_absolute = match values::string(path_type).as_str() {
            "relative" => false,
            "absolute" => true,
            _ => continue,
        };
        let path = LocalPath::new(fal, &values::string(base_path), is_absolute);
        match paths.iter_mut().find(|(uid, _)| *uid == storage.uid()) {
            Some(existing) => existing.1 = path,
            None => paths.push((storage.uid(), path)),
        }
    }
    fal.state.borrow_mut().local_storage_paths = Some(paths.clone());
    Ok(paths)
}

/// `createStorageObject()`.
fn create_storage_object(
    fal: &Fal,
    mut record: Array,
    configuration: Option<Array>,
) -> Result<Rc<ResourceStorage>, Error> {
    let configuration = match configuration {
        Some(configuration) if !configuration.is_empty() => configuration,
        _ => match get(&record, "configuration") {
            Some(value) if value.to_bool() => match value {
                Value::Array(array) => array.clone(),
                other => {
                    crate::flexform::convert_flex_form_content_to_array(&values::string(other))?
                }
            },
            _ => Array::new(),
        },
    };
    let driver_type = string_at(&record, "driver");
    let driver: Rc<dyn Driver> = match driver_type.as_str() {
        "Local" => Rc::new(LocalDriver::new(configuration.clone())),
        other => {
            return Err(Error::exception(
                class::INVALID_ARGUMENT,
                1314979197,
                format!("Driver \"{other}\" is not registered."),
            ));
        }
    };
    record.insert("configuration", configuration);
    ResourceStorage::new(fal, driver, record)
}

/// The uids of the storages instantiated so far (`$storageInstances`).
pub fn instantiated_storages(fal: &Fal) -> Vec<i64> {
    fal.state
        .borrow()
        .storage_instances
        .keys()
        .copied()
        .collect()
}

/// `createFromRecord()`.
pub fn create_from_record(fal: &Fal, record: Array) -> Result<Rc<ResourceStorage>, Error> {
    create_storage_object(fal, record, None)
}

/// `StoragePermissionsAspect::addUserPermissionsToStorage()` on
/// `AfterResourceStorageInitializationEvent`.
fn apply_user_permissions(fal: &Fal, storage: &Rc<ResourceStorage>) -> Result<(), Error> {
    let Some(user) = &fal.user else {
        return Ok(());
    };
    if !fal.is_backend_request() || user.admin || storage.is_fallback_storage() {
        return Ok(());
    }
    storage.set_evaluate_permissions(true);
    let mut permissions = Array::new();
    for (permission, allowed) in &user.file_permissions {
        permissions.insert(permission.as_str(), *allowed);
    }
    if let Some((_, storage_permissions)) = user
        .storage_permissions
        .iter()
        .find(|(uid, _)| *uid == storage.uid())
    {
        for (permission, value) in storage_permissions {
            permissions.insert(permission.as_str(), Value::from(value.as_str()).to_bool());
        }
    }
    storage.set_user_permissions(permissions);
    for row in &user.file_mounts {
        let identifier = string_at(row, "identifier");
        if !identifier.contains(':') {
            continue;
        }
        let (base, path) = identifier.split_once(':').unwrap_or_default();
        if values::int(&Value::from(base.trim())) == storage.uid() {
            match storage.add_file_mount(fal, path.trim(), Some(row.clone())) {
                Ok(()) => {}
                Err(error) if error.is(class::FOLDER_DOES_NOT_EXIST) => {}
                Err(error) => return Err(error),
            }
        }
    }
    Ok(())
}
