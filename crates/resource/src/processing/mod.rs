//! `ProcessedFile`, `ProcessedFileRepository` and the processing of files (`FileProcessingService`,
//! processors and tasks).

pub mod repository;

use std::cell::RefCell;
use std::rc::Rc;

use typo3_php::{Array, Value};

use crate::file::{AnyFile, File};
use crate::folder::Folder;
use crate::storage::{ResourceStorage, UrlResource};
use crate::values::{self, get, string};
use crate::{Error, Fal, class, storage_repository};

pub const CONTEXT_IMAGE_PREVIEW: &str = "Image.Preview";
pub const CONTEXT_IMAGE_CROP_SCALE_MASK: &str = "Image.CropScaleMask";

#[derive(Debug)]
struct State {
    task_type: String,
    configuration: Array,
    original_sha1: Option<String>,
    updated: bool,
    processing_url: String,
    identifier: String,
    name: String,
    properties: Array,
    storage: Rc<ResourceStorage>,
    deleted: bool,
}

/// `ProcessedFile`.
#[derive(Debug)]
pub struct ProcessedFile {
    original: Rc<File>,
    state: RefCell<State>,
}

/// `ConfigurationService::serialize()` of a processing configuration.
pub fn serialize_configuration(configuration: &Array) -> Vec<u8> {
    typo3_php::serialize::serialize(&Value::Array(configuration.clone()))
}

impl ProcessedFile {
    /// `new ProcessedFile($originalFile, $taskType, $processingConfiguration, $databaseRow)`.
    pub fn new(fal: &Fal, original: &Rc<File>, task_type: &str, configuration: Array, row: Option<Array>) -> Result<Rc<Self>, Error> {
        let original_sha1 = original.sha1(fal)?;
        let storage = original.storage().processing_folder(fal, None)?.storage();
        let file = Rc::new(ProcessedFile {
            original: original.clone(),
            state: RefCell::new(State {
                task_type: task_type.to_string(),
                configuration,
                original_sha1: Some(original_sha1),
                updated: false,
                processing_url: String::new(),
                identifier: String::new(),
                name: String::new(),
                properties: Array::new(),
                storage,
                deleted: false,
            }),
        });
        if let Some(row) = row {
            file.reconstitute(fal, row)?;
        }
        Ok(file)
    }

    fn reconstitute(&self, fal: &Fal, row: Array) -> Result<(), Error> {
        let storage_uid = values::int_at(&row, "storage");
        {
            let mut state = self.state.borrow_mut();
            if state.task_type.is_empty() {
                state.task_type = values::string_at(&row, "task_type");
            }
            if state.configuration.is_empty() {
                let serialized = values::string_at(&row, "configuration");
                state.configuration = if serialized.is_empty() {
                    Array::new()
                } else {
                    match typo3_php::serialize::unserialize(serialized.as_bytes()) {
                        Some(Value::Array(array)) => array,
                        Some(Value::Bool(false)) | None => Array::new(),
                        Some(other) => [other].into_iter().collect(),
                    }
                };
            }
            state.original_sha1 = get(&row, "originalfilesha1").map(string);
            state.identifier = values::string_at(&row, "identifier");
            state.name = values::string_at(&row, "name");
            state.processing_url = values::string_at(&row, "processing_url");
            state.properties = row.clone();
        }
        if values::truthy_at(&row, "storage") && self.storage().uid() != storage_uid {
            let storage = storage_repository::find_by_uid(fal, storage_uid)?
                .ok_or_else(|| Error::exception("TypeError", 0, "ProcessedFile::$storage must be ResourceStorage, null given"))?;
            self.state.borrow_mut().storage = storage;
        }
        Ok(())
    }

    pub fn original_file(&self) -> Rc<File> {
        self.original.clone()
    }

    pub fn storage(&self) -> Rc<ResourceStorage> {
        self.state.borrow().storage.clone()
    }

    pub fn task_identifier(&self) -> String {
        self.state.borrow().task_type.clone()
    }

    pub fn processing_configuration(&self) -> Array {
        self.state.borrow().configuration.clone()
    }

    /// `usesOriginalFile()`.
    pub fn uses_original_file(&self) -> bool {
        let identifier = self.state.borrow().identifier.clone();
        identifier.is_empty() || identifier == self.original.identifier()
    }

    /// `getIdentifier()`.
    pub fn identifier(&self) -> String {
        if self.uses_original_file() {
            return self.original.identifier();
        }
        self.state.borrow().identifier.clone()
    }

    pub fn set_identifier(&self, identifier: &str) {
        self.state.borrow_mut().identifier = identifier.to_string();
    }

    /// `getName()`.
    pub fn name(&self) -> String {
        if self.uses_original_file() {
            return self.original.name();
        }
        self.state.borrow().name.clone()
    }

    pub fn uid(&self) -> i64 {
        values::int_at(&self.state.borrow().properties, "uid")
    }

    pub fn properties(&self) -> Array {
        self.state.borrow().properties.clone()
    }

    /// `isPersisted()`.
    pub fn is_persisted(&self) -> bool {
        let state = self.state.borrow();
        get(&state.properties, "uid").is_some_and(|uid| values::int(uid) > 0)
    }

    pub fn is_updated(&self) -> bool {
        self.state.borrow().updated
    }

    pub fn combined_identifier(&self) -> String {
        let state = self.state.borrow();
        match get(&state.properties, "storage") {
            Some(storage) if storage.to_bool() && values::can_be_interpreted_as_integer(storage) => {
                format!("{}:{}", string(storage), self.identifier())
            }
            _ => format!("{}:{}", state.storage.uid(), self.identifier()),
        }
    }

    /// `isUnchanged()`.
    fn is_unchanged(&self) -> bool {
        !values::truthy_at(&self.state.borrow().properties, "width") && self.uses_original_file()
    }

    /// `exists()`.
    pub fn exists(&self, fal: &Fal) -> Result<bool, Error> {
        if self.uses_original_file() {
            return self.original.exists(fal);
        }
        if self.state.borrow().deleted {
            return Ok(false);
        }
        self.storage().has_file(fal, &self.identifier())
    }

    pub fn set_deleted(&self) {
        self.state.borrow_mut().deleted = true;
    }

    /// `delete($force)`.
    pub fn delete(self: &Rc<Self>, fal: &Fal, force: bool) -> Result<bool, Error> {
        if !force && self.is_unchanged() {
            return Ok(false);
        }
        if !self.uses_original_file() {
            let deleted = self.storage().delete_file(fal, &AnyFile::Processed(self.clone()))?;
            self.state.borrow_mut().properties = Array::new();
            return Ok(deleted);
        }
        Ok(true)
    }

    /// `getProperty()`.
    pub fn property(&self, fal: &Fal, name: &str) -> Result<Value, Error> {
        if self.is_unchanged() && name != "uid" {
            return self.original.property(fal, name);
        }
        Ok(get(&self.state.borrow().properties, name).cloned().unwrap_or(Value::Null))
    }

    /// `getMimeType()`.
    pub fn mime_type(&self, fal: &Fal) -> Result<String, Error> {
        if self.uses_original_file() {
            return self.original.mime_type(fal);
        }
        if let Some(mime) = get(&self.state.borrow().properties, "mime_type").filter(|value| value.to_bool()) {
            return Ok(string(mime));
        }
        let info = self.storage().file_info_by_identifier(fal, &self.identifier(), &["mimetype"])?;
        Ok(info.last().map(|(_, value)| string(value)).unwrap_or_default())
    }

    /// `getSize()`.
    pub fn size(&self, fal: &Fal) -> Result<i64, Error> {
        if self.uses_original_file() {
            return self.original.size(fal);
        }
        if self.state.borrow().deleted {
            return Err(Error::exception(class::RUNTIME, 1329821480, "File has been deleted."));
        }
        let size = get(&self.state.borrow().properties, "size").filter(|size| size.to_bool()).cloned();
        let size = match size {
            Some(size) => size,
            None => {
                let info = self.storage().file_info_by_identifier(fal, &self.identifier(), &["size"])?;
                info.last().map(|(_, value)| value.clone()).unwrap_or(Value::Null)
            }
        };
        Ok(if values::can_be_interpreted_as_integer(&size) { values::int(&size) } else { 0 })
    }

    pub fn parent_folder(&self, fal: &Fal) -> Result<Folder, Error> {
        let storage = self.storage();
        let identifier = storage.folder_identifier_from_file_identifier(&self.identifier())?;
        storage.get_folder(fal, &identifier, false)
    }

    pub fn for_local_processing(self: &Rc<Self>, fal: &Fal, writable: bool) -> Result<String, Error> {
        if self.state.borrow().deleted {
            return Err(Error::exception(class::RUNTIME, 1329821486, "File has been deleted."));
        }
        self.storage().file_for_local_processing(fal, &AnyFile::Processed(self.clone()), writable)
    }

    /// `updateProperties()`.
    pub fn update_properties(&self, fal: &Fal, properties: &Array) -> Result<(), Error> {
        {
            let mut state = self.state.borrow_mut();
            if let Some(uid) = get(properties, "uid").filter(|uid| values::can_be_interpreted_as_integer(uid)) {
                state.properties.insert("uid", uid.clone());
            }
            if let Some(url) = get(properties, "processing_url").filter(|url| !url.is_null()) {
                state.processing_url = string(url);
            }
            let merged = typo3_php::array::array_merge(&[&state.properties, properties]);
            state.properties = merged;
        }
        if !self.is_unchanged() && self.exists(fal)? {
            let storage = if self.uses_original_file() { self.original.storage() } else { self.storage() };
            let info = storage.file_info_by_identifier(fal, &self.identifier(), &[])?;
            let mut state = self.state.borrow_mut();
            let merged = typo3_php::array::array_merge(&[&state.properties, &info]);
            state.properties = merged;
        }
        Ok(())
    }

    /// `toArray()`.
    pub fn to_array(&self, fal: &Fal) -> Result<Array, Error> {
        let mut properties = if self.uses_original_file() {
            let mut properties = self.original.properties(fal)?;
            properties.remove(&values::key("uid"));
            properties.insert("identifier", "");
            properties.insert("name", Value::Null);
            properties.insert("processing_url", "");
            let own = self.state.borrow().properties.clone();
            properties.insert("width", get(&own, "width").cloned().unwrap_or(Value::Int(0)));
            properties.insert("height", get(&own, "height").cloned().unwrap_or(Value::Int(0)));
            properties
        } else {
            let mut properties = self.state.borrow().properties.clone();
            properties.insert("identifier", self.identifier().as_str());
            properties.insert("name", self.name().as_str());
            properties
        };
        let configuration = serialize_configuration(&self.processing_configuration());
        properties.insert("configuration", Value::String(configuration.clone()));
        let state = self.state.borrow();
        let tail = values::array([
            ("storage", Value::Int(state.storage.uid())),
            ("task_type", Value::from(state.task_type.as_str())),
            ("configurationsha1", Value::from(crate::driver::local::sha1_hex(&configuration))),
            ("original", Value::Int(self.original.uid())),
            ("originalfilesha1", state.original_sha1.clone().map_or(Value::Null, Value::from)),
        ]);
        Ok(typo3_php::array::array_merge(&[&properties, &tail]))
    }

    /// `getPublicUrl()`.
    pub fn public_url(self: &Rc<Self>, fal: &Fal) -> Result<Option<String>, Error> {
        let url = self.state.borrow().processing_url.clone();
        if !url.is_empty() {
            return Ok(Some(url));
        }
        if self.state.borrow().deleted {
            return Ok(None);
        }
        if self.uses_original_file() {
            return self.original.public_url(fal);
        }
        self.storage().public_url(fal, UrlResource::Processed(self))
    }
}

/// `ResourceStorage::processFile()`: `FileProcessingService` with the processors of the core.
pub fn process_file(_fal: &Fal, _file: &Rc<File>, task_type: &str, _configuration: &Array) -> Result<Rc<ProcessedFile>, Error> {
    Err(Error::unsupported(format!("processing files ({task_type})")))
}
