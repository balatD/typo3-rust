//! `ProcessedFile`, `ProcessedFileRepository` and the processing of files: `FileProcessingService`,
//! the tasks of `TaskTypeRegistry` (`Image.Preview`, `Image.CropScaleMask`) and the processors of
//! `ProcessorRegistry` in their configured order (`SvgImageProcessor`,
//! `DeferredBackendImageProcessor`, `OnlineMedia\Processing\PreviewProcessing`,
//! `LocalImageProcessor`).
//!
//! # Processing a file
//!
//! ```ignore
//! let configuration = values::array([("width", Value::from("300c")), ("height", Value::from("200"))]);
//! let processed = file.process(&fal, CONTEXT_IMAGE_CROP_SCALE_MASK, &configuration)?;
//! let url = processed.public_url(&fal)?;
//! ```
//!
//! [`File::process()`](crate::File::process) (or [`process_file`]) returns the processed file:
//! existing ones from `sys_file_processedfile`, new ones processed with GraphicsMagick/ImageMagick
//! (`Graphics::host_binary_path` says where the binaries live) or, in backend requests, deferred
//! with a processing URL (`/typo3/image/process?token=…&id=…`, built by
//! [`Fal::backend_uri_builder`](crate::Fal)). Configurations carry `crop` as [`Area`] object
//! ([`Area::to_value()`]) and mask images as file objects ([`file_value()`]).
//!
//! [`Area`]: crate::imaging::Area
//! [`Area::to_value()`]: crate::imaging::Area::to_value

pub mod processors;
pub mod repository;
pub mod task;

use std::cell::RefCell;
use std::rc::Rc;

use typo3_php::standard::pathinfo;
use typo3_php::{Array, Value};

use crate::file::{AnyFile, File};
use crate::folder::Folder;
use crate::imaging::Area;
use crate::storage::{ResourceStorage, UrlResource};
use crate::values::{self, get, string};
use crate::{Error, Fal, class, storage_repository};

pub const CONTEXT_IMAGE_PREVIEW: &str = "Image.Preview";
pub const CONTEXT_IMAGE_CROP_SCALE_MASK: &str = "Image.CropScaleMask";

const PROCESSED_FILE_CLASS: &str = "TYPO3\\CMS\\Core\\Resource\\ProcessedFile";
const FILE_CLASS: &str = "TYPO3\\CMS\\Core\\Resource\\File";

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

/// `ProcessedFile`: the result of processing a file, the original itself or a file in the
/// processing folder.
#[derive(Debug)]
pub struct ProcessedFile {
    original: Rc<File>,
    state: RefCell<State>,
}

/// A file object in a processing configuration (`maskImages`), as `FileInterface`.
#[derive(Debug)]
pub struct FileObject(pub AnyFile);

impl typo3_php::Object for FileObject {
    fn class_name(&self) -> &str {
        match self.0 {
            AnyFile::File(_) => FILE_CLASS,
            AnyFile::Processed(_) => PROCESSED_FILE_CLASS,
        }
    }

    fn instance_of(&self, class: &str) -> bool {
        class.eq_ignore_ascii_case(self.class_name())
            || class.eq_ignore_ascii_case("TYPO3\\CMS\\Core\\Resource\\FileInterface")
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }
}

/// A file as value of a processing configuration.
pub fn file_value(file: Rc<File>) -> Value {
    Value::Object(Rc::new(FileObject(AnyFile::File(file))))
}

/// The file of a configuration value that is a file object (`instanceof FileInterface`).
pub fn file_of_value(value: &Value) -> Option<AnyFile> {
    match value {
        Value::Object(object) => object
            .as_any()?
            .downcast_ref::<FileObject>()
            .map(|file| file.0.clone()),
        _ => None,
    }
}

/// `ConfigurationService::serialize()`: `serialize()` with file objects as their `toArray()`.
pub fn serialize_configuration(fal: &Fal, configuration: &Array) -> Result<Vec<u8>, Error> {
    Ok(typo3_php::serialize::serialize(&Value::Array(
        make_serializable(fal, configuration)?,
    )))
}

fn make_serializable(fal: &Fal, configuration: &Array) -> Result<Array, Error> {
    let mut result = Array::new();
    for (key, value) in configuration.iter() {
        let value = match value {
            Value::Array(array) => Value::Array(make_serializable(fal, array)?),
            other => match file_of_value(other) {
                Some(AnyFile::File(file)) => Value::Array(file.to_array(fal)?),
                Some(AnyFile::Processed(file)) => Value::Array(file.to_array(fal)?),
                None => other.clone(),
            },
        };
        result.insert(key.clone(), value);
    }
    Ok(result)
}

/// `unserialize($configuration, ['allowed_classes' => [Area::class]])`; other classes are not
/// supported (PHP creates `__PHP_Incomplete_Class` objects).
pub fn unserialize_configuration(serialized: &[u8]) -> Result<Option<Value>, Error> {
    let unsupported = std::cell::Cell::new(false);
    let value = typo3_php::serialize::unserialize_with_objects(serialized, &|class, properties| {
        if class.eq_ignore_ascii_case(crate::imaging::manipulation::AREA_CLASS.as_bytes()) {
            return Some(Area::from_serialized_properties(&properties).to_value());
        }
        unsupported.set(true);
        None
    });
    if unsupported.get() {
        return Err(Error::unsupported(
            "processing configurations with objects other than Area (__PHP_Incomplete_Class)",
        ));
    }
    Ok(value)
}

impl ProcessedFile {
    /// `new ProcessedFile($originalFile, $taskType, $processingConfiguration, $databaseRow)`.
    pub fn new(
        fal: &Fal,
        original: &Rc<File>,
        task_type: &str,
        configuration: Array,
        row: Option<Array>,
    ) -> Result<Rc<Self>, Error> {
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
                let serialized = get(&row, "configuration")
                    .filter(|value| !value.is_null())
                    .map(string)
                    .unwrap_or_default();
                let value = if serialized.is_empty() {
                    Value::Bool(false)
                } else {
                    unserialize_configuration(serialized.as_bytes())?.unwrap_or(Value::Bool(false))
                };
                state.configuration = typo3_php::operators::to_array(&value);
            }
            state.original_sha1 = get(&row, "originalfilesha1")
                .filter(|value| !value.is_null())
                .map(string);
            state.identifier = values::string_at(&row, "identifier");
            state.name = values::string_at(&row, "name");
            state.processing_url = get(&row, "processing_url")
                .filter(|value| !value.is_null())
                .map(string)
                .unwrap_or_default();
            state.properties = row.clone();
        }
        if values::truthy_at(&row, "storage") && self.storage().uid() != storage_uid {
            let storage = storage_repository::find_by_uid(fal, storage_uid)?.ok_or_else(|| {
                Error::exception(
                    "TypeError",
                    0,
                    "ProcessedFile::$storage must be ResourceStorage, null given",
                )
            })?;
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

    /// `getTaskIdentifier()`: the task type (`Image.Preview`, `Image.CropScaleMask`).
    pub fn task_identifier(&self) -> String {
        self.state.borrow().task_type.clone()
    }

    /// `getProcessingConfiguration()`.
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

    /// `getNameWithoutExtension()`.
    pub fn name_without_extension(&self) -> String {
        pathinfo(&self.name()).filename
    }

    /// `getExtension()`: lower case.
    pub fn extension(&self) -> String {
        pathinfo(&self.name())
            .extension
            .unwrap_or_default()
            .to_lowercase()
    }

    /// `setName()`: points the object to a new file in the processing folder (deleting the
    /// existing file of another name).
    pub fn set_name(self: &Rc<Self>, fal: &Fal, name: &str) -> Result<(), Error> {
        let current = self.state.borrow().name.clone();
        if !current.is_empty() && current != "0" && current != name && self.exists(fal)? {
            self.delete(fal, false)?;
        }
        let folder = self
            .storage()
            .processing_folder(fal, Some(&self.original))?;
        let mut state = self.state.borrow_mut();
        state.name = name.to_string();
        state.identifier = format!("{}{name}", folder.identifier());
        state.deleted = false;
        state.updated = true;
        Ok(())
    }

    /// `getUid()`.
    pub fn uid(&self) -> i64 {
        values::int_at(&self.state.borrow().properties, "uid")
    }

    /// `getProperties()`.
    pub fn properties(&self) -> Array {
        self.state.borrow().properties.clone()
    }

    /// `isPersisted()`.
    pub fn is_persisted(&self) -> bool {
        let state = self.state.borrow();
        get(&state.properties, "uid").is_some_and(|uid| {
            typo3_php::compare::compare(
                uid,
                &Value::Int(0),
                &mut typo3_php::Warnings(&mut Vec::new()),
            ) > 0
        })
    }

    /// `isNew()`.
    pub fn is_new(&self) -> bool {
        !self.is_persisted()
    }

    /// `isUpdated()`.
    pub fn is_updated(&self) -> bool {
        self.state.borrow().updated
    }

    /// `isDeleted()`.
    pub fn is_deleted(&self) -> bool {
        self.state.borrow().deleted
    }

    /// `isProcessed()`.
    pub fn is_processed(self: &Rc<Self>, fal: &Fal) -> Result<bool, Error> {
        if self.state.borrow().updated {
            return Ok(true);
        }
        Ok(self.is_persisted() && !self.needs_reprocessing(fal)?)
    }

    pub fn combined_identifier(&self) -> String {
        let state = self.state.borrow();
        match get(&state.properties, "storage") {
            Some(storage)
                if storage.to_bool() && values::can_be_interpreted_as_integer(storage) =>
            {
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
            let deleted = self
                .storage()
                .delete_file(fal, &AnyFile::Processed(self.clone()))?;
            self.state.borrow_mut().properties = Array::new();
            return Ok(deleted);
        }
        Ok(true)
    }

    /// `needsReprocessing()`: the processed file is missing or the original changed; removes an
    /// outdated file.
    pub fn needs_reprocessing(self: &Rc<Self>, fal: &Fal) -> Result<bool, Error> {
        if self.original.is_missing(fal)? {
            return Ok(false);
        }
        let mut must_be_recreated = !self.uses_original_file() && !self.exists(fal)?;
        if Some(self.original.sha1(fal)?) != self.state.borrow().original_sha1 {
            must_be_recreated = true;
        }
        if !self
            .state
            .borrow()
            .properties
            .contains_key(&values::key("uid"))
        {
            must_be_recreated = true;
        }
        if must_be_recreated && self.exists(fal)? {
            self.delete(fal, false)?;
        }
        Ok(must_be_recreated)
    }

    /// `isOutdated()`.
    pub fn is_outdated(self: &Rc<Self>, fal: &Fal) -> Result<bool, Error> {
        self.needs_reprocessing(fal)
    }

    /// `getProperty()`.
    pub fn property(&self, fal: &Fal, name: &str) -> Result<Value, Error> {
        if self.is_unchanged() && name != "uid" {
            return self.original.property(fal, name);
        }
        Ok(get(&self.state.borrow().properties, name)
            .cloned()
            .unwrap_or(Value::Null))
    }

    /// `getMimeType()`.
    pub fn mime_type(&self, fal: &Fal) -> Result<String, Error> {
        if self.uses_original_file() {
            return self.original.mime_type(fal);
        }
        if let Some(mime) =
            get(&self.state.borrow().properties, "mime_type").filter(|value| value.to_bool())
        {
            return Ok(string(mime));
        }
        let info =
            self.storage()
                .file_info_by_identifier(fal, &self.identifier(), &["mimetype"])?;
        Ok(info
            .last()
            .map(|(_, value)| string(value))
            .unwrap_or_default())
    }

    /// `getSize()`.
    pub fn size(&self, fal: &Fal) -> Result<i64, Error> {
        if self.uses_original_file() {
            return self.original.size(fal);
        }
        if self.state.borrow().deleted {
            return Err(Error::exception(
                class::RUNTIME,
                1329821480,
                "File has been deleted.",
            ));
        }
        let size = get(&self.state.borrow().properties, "size")
            .filter(|size| size.to_bool())
            .cloned();
        let size = match size {
            Some(size) => size,
            None => {
                let info =
                    self.storage()
                        .file_info_by_identifier(fal, &self.identifier(), &["size"])?;
                info.last()
                    .map(|(_, value)| value.clone())
                    .unwrap_or(Value::Null)
            }
        };
        Ok(if values::can_be_interpreted_as_integer(&size) {
            values::int(&size)
        } else {
            0
        })
    }

    pub fn parent_folder(&self, fal: &Fal) -> Result<Folder, Error> {
        let storage = self.storage();
        let identifier = storage.folder_identifier_from_file_identifier(&self.identifier())?;
        storage.get_folder(fal, &identifier, false)
    }

    /// `getForLocalProcessing($writable)`.
    pub fn for_local_processing(
        self: &Rc<Self>,
        fal: &Fal,
        writable: bool,
    ) -> Result<String, Error> {
        if self.state.borrow().deleted {
            return Err(Error::exception(
                class::RUNTIME,
                1329821486,
                "File has been deleted.",
            ));
        }
        self.storage()
            .file_for_local_processing(fal, &AnyFile::Processed(self.clone()), writable)
    }

    /// `updateWithLocalFile($filePath)`: moves the local file into the processing folder.
    pub fn update_with_local_file(
        self: &Rc<Self>,
        fal: &Fal,
        file_path: &str,
    ) -> Result<(), Error> {
        if self.state.borrow().identifier.is_empty() {
            return Err(Error::exception(
                class::RUNTIME,
                1350582054,
                "Cannot update original file!",
            ));
        }
        let processing_folder = self
            .original
            .storage()
            .processing_folder(fal, Some(&self.original))?;
        self.storage()
            .update_processed_file(fal, file_path, self, Some(processing_folder))?;
        let original_sha1 = self.original.sha1(fal)?;
        self.state.borrow_mut().original_sha1 = Some(original_sha1);
        let properties = self.properties();
        self.update_properties(fal, &properties)?;
        let mut state = self.state.borrow_mut();
        state.deleted = false;
        state.updated = true;
        Ok(())
    }

    /// `setUsesOriginalFile()`.
    pub fn set_uses_original_file(&self, fal: &Fal) -> Result<(), Error> {
        let original_sha1 = self.original.sha1(fal)?;
        let mut state = self.state.borrow_mut();
        state.identifier = self.original.identifier();
        state.updated = true;
        state.deleted = false;
        state.processing_url = String::new();
        state.original_sha1 = Some(original_sha1);
        Ok(())
    }

    /// `updateProcessingUrl($url)`.
    pub fn update_processing_url(&self, url: &str) {
        let mut state = self.state.borrow_mut();
        state.updated = true;
        state.processing_url = url.to_string();
    }

    /// The processing URL of deferred processing (`''` without).
    pub fn processing_url(&self) -> String {
        self.state.borrow().processing_url.clone()
    }

    /// `updateProperties()`.
    pub fn update_properties(&self, fal: &Fal, properties: &Array) -> Result<(), Error> {
        {
            let mut state = self.state.borrow_mut();
            if let Some(uid) =
                get(properties, "uid").filter(|uid| values::can_be_interpreted_as_integer(uid))
            {
                state.properties.insert("uid", uid.clone());
            }
            if let Some(url) = get(properties, "processing_url").filter(|url| !url.is_null()) {
                state.processing_url = string(url);
            }
            let merged = typo3_php::array::array_merge(&[&state.properties, properties]);
            state.properties = merged;
        }
        if !self.is_unchanged() && self.exists(fal)? {
            let storage = if self.uses_original_file() {
                self.original.storage()
            } else {
                self.storage()
            };
            let info = storage.file_info_by_identifier(fal, &self.identifier(), &[])?;
            let mut state = self.state.borrow_mut();
            let merged = typo3_php::array::array_merge(&[&state.properties, &info]);
            state.properties = merged;
        }
        Ok(())
    }

    /// `toArray()`: the fields of `sys_file_processedfile`.
    pub fn to_array(&self, fal: &Fal) -> Result<Array, Error> {
        let mut properties = if self.uses_original_file() {
            let mut properties = self.original.properties(fal)?;
            properties.remove(&values::key("uid"));
            properties.insert("identifier", "");
            properties.insert("name", Value::Null);
            properties.insert("processing_url", "");
            let own = self.state.borrow().properties.clone();
            properties.insert(
                "width",
                get(&own, "width").cloned().unwrap_or(Value::Int(0)),
            );
            properties.insert(
                "height",
                get(&own, "height").cloned().unwrap_or(Value::Int(0)),
            );
            properties
        } else {
            let mut properties = self.state.borrow().properties.clone();
            properties.insert("identifier", self.identifier().as_str());
            properties.insert("name", self.name().as_str());
            properties
        };
        let configuration = serialize_configuration(fal, &self.processing_configuration())?;
        properties.insert("configuration", Value::String(configuration.clone()));
        let state = self.state.borrow();
        let tail = values::array([
            ("storage", Value::Int(state.storage.uid())),
            ("task_type", Value::from(state.task_type.as_str())),
            (
                "configurationsha1",
                Value::from(crate::driver::local::sha1_hex(&configuration)),
            ),
            ("original", Value::Int(self.original.uid())),
            (
                "originalfilesha1",
                state.original_sha1.clone().map_or(Value::Null, Value::from),
            ),
        ]);
        Ok(typo3_php::array::array_merge(&[&properties, &tail]))
    }

    /// `getPublicUrl()`: the processing URL of deferred files, else the URL of the processed (or
    /// original) file.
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

/// `ResourceStorage::processFile()` → `FileProcessingService::processFile()`: the processed file
/// for the task type (`Image.Preview`, `Image.CropScaleMask`) and configuration.
pub fn process_file(
    fal: &Fal,
    file: &Rc<File>,
    task_type: &str,
    configuration: &Array,
) -> Result<Rc<ProcessedFile>, Error> {
    let processed = repository::find_one_by_original_file_and_task_type_and_configuration(
        fal,
        file,
        task_type,
        configuration,
    )?;
    let configuration = processed.processing_configuration();
    let task = task::Task::for_type(fal, task_type, &processed, configuration)?;
    if task.file_needs_processing(fal)? {
        let processor = processors::processor_by_task(fal, &task)?;
        processor.process_task(fal, &task)?;
        if task.is_executed() && task.is_successful()? && processed.is_processed(fal)? {
            repository::add(fal, &processed, &task)?;
        }
    }
    Ok(processed)
}

/// `ImageProcessingService::process($processedFileId)`, behind the backend route
/// `image_processing` (`/typo3/image/process?id=…`): processes a deferred file now (with the
/// `fileProcessing` aspect not deferring); files processed already come back as they are. The
/// lock upstream takes against parallel requests is not part of the port.
pub fn process_deferred(fal: &Fal, processed_file_id: i64) -> Result<Rc<ProcessedFile>, Error> {
    let processed = repository::find_by_uid(fal, processed_file_id)?;
    if processed.is_processed(fal)? {
        return Ok(processed);
    }
    fal.aspects.borrow_mut().defer_file_processing = Some(false);
    let original = processed.original_file();
    let processed = original.process(
        fal,
        &processed.task_identifier(),
        &processed.processing_configuration(),
    )?;
    Ok(processed)
}
