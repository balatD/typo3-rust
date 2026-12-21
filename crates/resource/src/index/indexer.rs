//! `Index\Indexer` of a storage. `ExtractorService` has no extractors for local files in the core
//! (the online media extractor only handles YouTube and Vimeo files).

use std::rc::Rc;

use typo3_php::{Array, Value};

use crate::file::{File, FileType};
use crate::index::{file_index_repository, metadata_repository};
use crate::storage::ResourceStorage;
use crate::values::{self, get, int_at, string_at};
use crate::{Error, Fal, class, factory};

/// `createIndexEntry()`.
pub fn create_index_entry(
    fal: &Fal,
    storage: &Rc<ResourceStorage>,
    identifier: &str,
) -> Result<Rc<File>, Error> {
    if identifier.is_empty() {
        return Err(Error::exception(
            class::INVALID_ARGUMENT,
            1401732565,
            "Invalid file identifier given. It must not empty.",
        ));
    }
    let properties = gather_file_information_array(fal, storage, identifier)?;
    let record = file_index_repository::add_raw(fal, &properties)?;
    let file = factory::get_file_object(fal, int_at(&record, "uid"), Some(record))?;
    file_index_repository::update_indexing_time(fal, file.uid())?;
    let mut metadata = extract_required_metadata(fal, storage, &file)?;
    if storage.auto_extract_metadata_enabled() {
        metadata = typo3_php::array::array_merge(&[
            &metadata,
            &extract_metadata_by_extractors(fal, &file)?,
        ]);
    }
    file.metadata_add(metadata);
    file.metadata_save(fal)?;
    Ok(file)
}

/// `updateIndexEntry()`.
pub fn update_index_entry(
    fal: &Fal,
    storage: &Rc<ResourceStorage>,
    file: &Rc<File>,
    preserve_creation_date: bool,
) -> Result<(), Error> {
    let mut information = gather_file_information_array(fal, storage, &file.identifier())?;
    if preserve_creation_date && file.creation_time(fal)? > 0 {
        information.remove(&values::key("creation_date"));
    }
    file.update_properties(fal, &information)?;
    file_index_repository::update(fal, file)?;
    file_index_repository::update_indexing_time(fal, file.uid())?;
    let mut metadata = extract_required_metadata(fal, storage, file)?;
    if storage.auto_extract_metadata_enabled() {
        metadata = typo3_php::array::array_merge(&[
            &metadata,
            &extract_metadata_by_extractors(fal, file)?,
        ]);
    }
    file.metadata_add(metadata);
    file.metadata_save(fal)
}

/// `processChangesInStorages()`.
pub fn process_changes_in_storages(fal: &Fal, storage: &Rc<ResourceStorage>) -> Result<(), Error> {
    let root = storage.root_level_folder(false);
    let available = storage.file_identifiers_in_folder(fal, root.identifier(), true, true)?;
    let mut identified: Vec<i64> = Vec::new();
    let mut to_update: Vec<(String, Option<Array>)> = Vec::new();
    for identifier in available {
        if storage.is_within_processing_folder(fal, &identifier)? {
            continue;
        }
        let info = storage.file_info_by_identifier(fal, &identifier, &["mtime"])?;
        let record =
            file_index_repository::find_one_by_storage_and_identifier(fal, storage, &identifier)?;
        match record {
            Some(record) => {
                let uid = int_at(&record, "uid");
                if !identified.contains(&uid) {
                    identified.push(uid);
                }
                let changed = int_at(&record, "modification_date") != int_at(&info, "mtime")
                    || values::truthy_at(&record, "missing");
                if changed {
                    set_entry(&mut to_update, identifier, Some(record));
                }
            }
            None => set_entry(&mut to_update, identifier, None),
        }
    }
    for (identifier, data) in to_update {
        let outcome = (|| -> Result<(), Error> {
            match data {
                None => {
                    let hash = storage.hash_file_by_identifier(fal, &identifier, "sha1")?;
                    let mut file: Option<Rc<File>> = None;
                    for entry in file_index_repository::find_by_content_hash(fal, &hash)? {
                        if !storage.has_file(fal, &string_at(&entry, "identifier"))? {
                            let found = factory::get_file_object(
                                fal,
                                int_at(&entry, "uid"),
                                Some(entry.clone()),
                            )?;
                            found.update_properties(
                                fal,
                                &values::array([("identifier", Value::from(identifier.as_str()))]),
                            )?;
                            update_index_entry(fal, storage, &found, false)?;
                            identified.push(found.uid());
                            file = Some(found);
                            break;
                        }
                    }
                    if file.is_none() {
                        let created = create_index_entry(fal, storage, &identifier)?;
                        identified.push(created.uid());
                    }
                }
                Some(data) => {
                    let file = factory::get_file_object(fal, int_at(&data, "uid"), Some(data))?;
                    update_index_entry(fal, storage, &file, false)?;
                }
            }
            Ok(())
        })();
        match outcome {
            Err(error) if error.is(class::EXCEPTION) => {}
            other => other?,
        }
    }
    for (uid, identifier) in file_index_repository::uids_and_identifiers_in_storage(fal, storage)? {
        if identified.contains(&uid) {
            continue;
        }
        if !storage.has_file(fal, &identifier)? {
            file_index_repository::mark_file_as_missing(fal, uid)?;
        }
    }
    Ok(())
}

fn set_entry(entries: &mut Vec<(String, Option<Array>)>, identifier: String, data: Option<Array>) {
    match entries
        .iter_mut()
        .find(|(existing, _)| *existing == identifier)
    {
        Some(entry) => entry.1 = data,
        None => entries.push((identifier, data)),
    }
}

/// `runMetaDataExtraction()`.
pub fn run_metadata_extraction(
    fal: &Fal,
    storage: &Rc<ResourceStorage>,
    maximum: i64,
) -> Result<(), Error> {
    for record in
        file_index_repository::find_in_storage_with_index_outstanding(fal, storage, maximum)?
    {
        let file = factory::get_file_object(fal, int_at(&record, "uid"), Some(record.clone()))?;
        if file.exists(fal)? {
            match extract_metadata(fal, &file) {
                Err(error)
                    if error.is(class::INSUFFICIENT_FILE_ACCESS_PERMISSIONS)
                        || error.is(class::ILLEGAL_FILE_EXTENSION) => {}
                other => other?,
            }
        } else {
            file_index_repository::mark_file_as_missing(fal, int_at(&record, "uid"))?;
        }
    }
    Ok(())
}

/// `extractMetaData()`.
pub fn extract_metadata(fal: &Fal, file: &Rc<File>) -> Result<(), Error> {
    let mut metadata = Array::new();
    metadata.push(file.metadata(fal)?);
    let metadata =
        typo3_php::array::array_merge(&[&metadata, &extract_metadata_by_extractors(fal, file)?]);
    file.metadata_add(metadata);
    file.metadata_save(fal)?;
    file_index_repository::update_indexing_time(fal, file.uid())
}

/// `ExtractorService::extractMetaData()`: no extractor of the core handles local files.
fn extract_metadata_by_extractors(fal: &Fal, file: &Rc<File>) -> Result<Array, Error> {
    if crate::online_media::is_online_media(fal, file) {
        return Err(Error::unsupported(
            "extracting metadata of online media (YouTube, Vimeo)",
        ));
    }
    Ok(Array::new())
}

/// `extractRequiredMetaData()`: the dimensions of images.
fn extract_required_metadata(
    fal: &Fal,
    storage: &Rc<ResourceStorage>,
    file: &Rc<File>,
) -> Result<Array, Error> {
    if file.is_image(fal)? && storage.driver_type() == "Local" {
        let path = file.for_local_processing(fal, false)?;
        let (width, height) = crate::image_info::dimensions(fal, &path)?;
        return Ok(values::array([
            ("width", Value::Int(width)),
            ("height", Value::Int(height)),
        ]));
    }
    Ok(Array::new())
}

/// `gatherFileInformationArray()`.
fn gather_file_information_array(
    fal: &Fal,
    storage: &Rc<ResourceStorage>,
    identifier: &str,
) -> Result<Array, Error> {
    let info = storage.file_info_by_identifier(fal, identifier, &[])?;
    let mut mapped = Array::new();
    for (name, value) in info.iter() {
        match values::key_string(name).as_str() {
            "size" => mapped.insert("size", value.clone()),
            "atime" => {}
            "mtime" => mapped.insert("modification_date", value.clone()),
            "ctime" => mapped.insert("creation_date", value.clone()),
            "mimetype" => mapped.insert("mime_type", value.clone()),
            _ => mapped.insert(name.clone(), value.clone()),
        }
    }
    let mime_type = get(&mapped, "mime_type")
        .map(values::string)
        .unwrap_or_default();
    mapped.insert("type", FileType::from_mime_type(&mime_type) as i64);
    mapped.insert(
        "sha1",
        storage
            .hash_file_by_identifier(fal, identifier, "sha1")?
            .as_str(),
    );
    mapped.insert("missing", 0);
    Ok(mapped)
}

/// `MetaDataRepository::findByFile()` for callers that need the dimensions of new records.
pub fn metadata_of_file(fal: &Fal, file: &Rc<File>) -> Result<Array, Error> {
    metadata_repository::find_by_file(fal, file)
}
