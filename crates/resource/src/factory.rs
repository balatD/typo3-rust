//! `ResourceFactory`: files, folders and file references by uid and combined identifier, cached
//! in the runtime cache.

use std::rc::Rc;

use typo3_php::{Array, Value};

use crate::file::{AnyFile, File};
use crate::file_reference::FileReference;
use crate::folder::Folder;
use crate::values::{self, get, int_at};
use crate::{Error, Fal, class, index, storage_repository};

/// `getFileObject()`.
pub fn get_file_object(fal: &Fal, uid: i64, data: Option<Array>) -> Result<Rc<File>, Error> {
    if let Some(file) = fal.state.borrow().files.get(&uid) {
        return Ok(file.clone());
    }
    let data = match data.filter(|data| !data.is_empty()) {
        Some(data) => data,
        None => index::file_index_repository::find_one_by_uid(fal, uid)?.ok_or_else(|| {
            Error::exception(
                class::FILE_DOES_NOT_EXIST,
                1317178604,
                format!("No file found for given UID: {uid}"),
            )
        })?,
    };
    let file = create_file_object(fal, data, None)?;
    fal.state
        .borrow_mut()
        .files
        .insert(file.uid(), file.clone());
    Ok(file)
}

/// `getFileObjectFromCombinedIdentifier()`.
pub fn get_file_object_from_combined_identifier(
    fal: &Fal,
    identifier: &str,
) -> Result<Option<AnyFile>, Error> {
    if identifier.is_empty() {
        return Err(Error::exception(
            class::INVALID_ARGUMENT,
            1401732564,
            "Invalid file identifier given. It must be not empty.",
        ));
    }
    let parts = typo3_core::php::trim_explode(":", identifier, false);
    let (storage_uid, mut file_identifier) = if parts.len() == 2 {
        (values::int(&Value::from(parts[0])), parts[1].to_string())
    } else {
        (0, parts[0].to_string())
    };
    let storage = storage_repository::get_storage_object(
        fal,
        storage_uid,
        Array::new(),
        Some(&mut file_identifier),
    )?;
    storage.file_by_identifier(fal, &file_identifier)
}

/// What `retrieveFileOrFolderObject()` and `getObjectFromCombinedIdentifier()` find.
#[derive(Debug, Clone)]
pub enum FileOrFolder {
    File(AnyFile),
    Folder(Folder),
}

/// `retrieveFileOrFolderObject()`.
pub fn retrieve_file_or_folder_object(
    fal: &Fal,
    input: &str,
) -> Result<Option<FileOrFolder>, Error> {
    let input = input.replace(&format!("{}/", fal.public_path()), "");
    if let Some(rest) = input.strip_prefix("file:") {
        return retrieve_file_or_folder_object(fal, rest);
    }
    if values::can_be_interpreted_as_integer(&Value::from(input.as_str())) {
        return Ok(Some(FileOrFolder::File(AnyFile::File(get_file_object(
            fal,
            values::int(&Value::from(input.as_str())),
            None,
        )?))));
    }
    if input.find(':').is_some_and(|position| position > 0) {
        let prefix = input.split(':').next().unwrap_or_default();
        if values::can_be_interpreted_as_integer(&Value::from(prefix)) {
            return get_object_from_combined_identifier(fal, &input).map(Some);
        }
        if prefix == "EXT" {
            return get_file_of_extension(fal, &input).map(|file| file.map(FileOrFolder::File));
        }
        return Ok(None);
    }
    let input = typo3_core::path::canonical_path(input.trim_start_matches('/'));
    if fal.fs().is_file(&format!("{}/{input}", fal.public_path())) {
        return Ok(get_file_object_from_combined_identifier(fal, &input)?.map(FileOrFolder::File));
    }
    if fal.fs().is_dir(&format!(
        "{}/{}",
        fal.public_path(),
        input.trim_start_matches('/')
    )) {
        return Ok(Some(FileOrFolder::Folder(
            get_folder_object_from_combined_identifier(fal, input.trim_start_matches('/'))?,
        )));
    }
    Ok(None)
}

/// The file of an "EXT:" path in the fallback storage, whose identifiers are public URLs.
fn get_file_of_extension(fal: &Fal, input: &str) -> Result<Option<AnyFile>, Error> {
    let extension_url = fal.extension_url.as_ref().ok_or_else(|| {
        Error::unsupported(format!(
            "files of extensions without packages of the host (\"{input}\")"
        ))
    })?;
    let path = extension_url(input).map_err(|_| {
        Error::exception(
            class::RESOURCE_DOES_NOT_EXIST,
            1633777536,
            format!(
                "Tried to access a private resource file \"{input}\" from fallback compatibility storage. This storage only handles public files."
            ),
        )
    })?;
    if !fal
        .environment
        .file_exists(&format!("{}{path}", fal.public_path()))
    {
        return Err(Error::exception(
            class::RESOURCE_DOES_NOT_EXIST,
            1760532790,
            format!("File \"{input}\" does not exist in fallback compatibility storage."),
        ));
    }
    get_file_object_from_combined_identifier(fal, &path)
}

/// `getFolderObjectFromCombinedIdentifier()`.
pub fn get_folder_object_from_combined_identifier(
    fal: &Fal,
    identifier: &str,
) -> Result<Folder, Error> {
    let parts = typo3_core::php::trim_explode(":", identifier, false);
    let (storage_uid, mut folder_identifier) = if parts.len() == 2 {
        (values::int(&Value::from(parts[0])), parts[1].to_string())
    } else {
        let mut folder_identifier = parts[0].to_string();
        let prefix = format!("{}/", fal.public_path());
        if folder_identifier.starts_with(&prefix) {
            folder_identifier =
                typo3_core::path::strip_path_site_prefix(fal.environment, &folder_identifier);
        }
        (0, folder_identifier)
    };
    let storage = storage_repository::get_storage_object(
        fal,
        storage_uid,
        Array::new(),
        Some(&mut folder_identifier),
    )?;
    storage.get_folder(fal, &folder_identifier, false)
}

/// `getObjectFromCombinedIdentifier()`.
pub fn get_object_from_combined_identifier(
    fal: &Fal,
    identifier: &str,
) -> Result<FileOrFolder, Error> {
    let parts = typo3_core::php::trim_explode(":", identifier, false);
    let mut storage_id = Value::from(parts[0]);
    let mut object_identifier = parts.get(1).map(|part| part.to_string());
    if !values::can_be_interpreted_as_integer(&storage_id) && object_identifier.is_none() {
        object_identifier = Some(parts[0].to_string());
        storage_id = Value::Int(0);
    }
    if values::can_be_interpreted_as_integer(&storage_id) {
        let uid = values::int(&storage_id);
        let storage = storage_repository::find_by_uid(fal, uid)?.ok_or_else(|| {
            Error::exception(
                class::RESOURCE_DOES_NOT_EXIST,
                1762852423,
                format!("Storage {uid} does not exist"),
            )
        })?;
        let object_identifier = object_identifier.unwrap_or_default();
        if storage.has_file(fal, &object_identifier)? {
            if let Some(file) = storage.get_file(fal, &object_identifier)? {
                return Ok(FileOrFolder::File(file));
            }
            return Err(Error::exception(
                "TypeError",
                0,
                "getObjectFromCombinedIdentifier(): Return value must be of type FileInterface|Folder, null returned",
            ));
        }
        if storage.has_folder(fal, &object_identifier)? {
            return Ok(FileOrFolder::Folder(storage.get_folder(
                fal,
                &object_identifier,
                false,
            )?));
        }
    }
    Err(Error::exception(
        class::RESOURCE_DOES_NOT_EXIST,
        1329647780,
        format!("Object with identifier \"{identifier}\" does not exist in storage"),
    ))
}

/// `createFileObject()`.
pub fn create_file_object(
    fal: &Fal,
    mut data: Array,
    storage: Option<Rc<crate::storage::ResourceStorage>>,
) -> Result<Rc<File>, Error> {
    let storage = match get(&data, "storage") {
        Some(uid) if values::can_be_interpreted_as_integer(uid) => {
            storage_repository::find_by_uid(fal, values::int(uid))?
        }
        _ => storage,
    };
    let storage = storage.ok_or_else(|| {
        Error::exception(
            class::RUNTIME,
            1381570997,
            "A file needs to reside in a Storage",
        )
    })?;
    data.insert("storage", storage.uid());
    Ok(File::new(data, storage, Array::new()))
}

/// `getFileReferenceObject()`.
pub fn get_file_reference_object(
    fal: &Fal,
    uid: i64,
    data: Option<Array>,
    raw: bool,
) -> Result<Rc<FileReference>, Error> {
    if let Some(reference) = fal.state.borrow().file_references.get(&uid) {
        return Ok(reference.clone());
    }
    let data = match data.filter(|data| !data.is_empty()) {
        Some(data) => data,
        None => file_reference_data(fal, uid, raw)?.ok_or_else(|| {
            Error::exception(
                class::RESOURCE_DOES_NOT_EXIST,
                1317178794,
                format!(
                    "No file reference (sys_file_reference) was found for given UID: \"{uid}\""
                ),
            )
        })?,
    };
    let reference = Rc::new(FileReference::new(fal, data)?);
    fal.state
        .borrow_mut()
        .file_references
        .insert(reference.uid(), reference.clone());
    Ok(reference)
}

/// `getFileReferenceData()`.
fn file_reference_data(fal: &Fal, uid: i64, raw: bool) -> Result<Option<Array>, Error> {
    // `BackendUtility::getRecordWSOL()` is `getRecord()` in the live workspace
    if !raw && fal.is_backend_request() && fal.aspects.borrow().workspace != 0 {
        return Err(Error::unsupported(
            "file references in workspaces (BackendUtility::getRecordWSOL())",
        ));
    }
    if !raw && fal.is_frontend_request() {
        // `PageRepository::checkRecord()`: the record with the frontend restrictions, `versionOL()`
        // has nothing to overlay in the live workspace
        let workspace = fal.aspects.borrow().workspace;
        if workspace != 0 {
            return Err(Error::unsupported(
                "file references in frontend workspace previews (PageRepository::versionOL())",
            ));
        }
        if uid <= 0 {
            return Ok(None);
        }
        let restrictions = typo3_database::Restrictions::frontend_container(
            fal.access_time(),
            workspace,
            fal.frontend_user_groups.clone(),
            fal.aspects.borrow().visibility,
        );
        let mut query = typo3_database::QueryBuilder::new(fal.connection, fal.tca, restrictions);
        let parameter = query.create_named_parameter(uid);
        let condition = query.expr().eq("uid", &parameter);
        query
            .select(&["*"])
            .from("sys_file_reference", None)
            .and_where(condition);
        return Ok(query.fetch_one()?.map(|row| fal.row(&row)));
    }
    let mut query = fal.query_with(&[typo3_database::Restriction::Deleted]);
    let parameter = query.create_named_parameter(uid);
    let condition = query.expr().eq("uid", &parameter);
    query
        .select(&["*"])
        .from("sys_file_reference", None)
        .and_where(condition);
    Ok(query.fetch_one()?.map(|row| fal.row(&row)))
}

/// The uid of a fetched row.
pub fn row_uid(row: &Array) -> i64 {
    int_at(row, "uid")
}
