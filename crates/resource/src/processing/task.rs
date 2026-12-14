//! `TaskTypeRegistry` and the tasks of the core: `AbstractTask` with `ImagePreviewTask`
//! (`Image.Preview`) and `ImageCropScaleMaskTask` (`Image.CropScaleMask`).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use typo3_php::{Array, Value};

use super::{
    CONTEXT_IMAGE_CROP_SCALE_MASK, CONTEXT_IMAGE_PREVIEW, ProcessedFile, serialize_configuration,
};
use crate::file::File;
use crate::imaging::GraphicalFunctions;
use crate::imaging::graphical_functions::force_integer_in_range;
use crate::values::{self, get};
use crate::{Error, Fal, class};

/// The name of a task of the type `Image`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskName {
    /// `ImagePreviewTask`.
    Preview,
    /// `ImageCropScaleMaskTask`.
    CropScaleMask,
}

impl TaskName {
    pub fn as_str(self) -> &'static str {
        match self {
            TaskName::Preview => "Preview",
            TaskName::CropScaleMask => "CropScaleMask",
        }
    }
}

/// A processing task: the processed file to create from its original with a configuration.
#[derive(Debug)]
pub struct Task {
    name: TaskName,
    target_file: Rc<ProcessedFile>,
    source_file: Rc<File>,
    configuration: RefCell<Array>,
    target_file_extension: RefCell<Option<String>>,
    executed: Cell<bool>,
    successful: Cell<Option<bool>>,
}

impl Task {
    /// `TaskTypeRegistry::getTaskForType()`.
    pub fn for_type(
        fal: &Fal,
        task_type: &str,
        processed_file: &Rc<ProcessedFile>,
        configuration: Array,
    ) -> Result<Task, Error> {
        let _ = fal;
        let name = match task_type {
            CONTEXT_IMAGE_PREVIEW => TaskName::Preview,
            CONTEXT_IMAGE_CROP_SCALE_MASK => TaskName::CropScaleMask,
            other => {
                return Err(Error::exception(
                    class::RUNTIME,
                    1476049767,
                    format!("Unknown processing task \"{other}\""),
                ));
            }
        };
        Ok(Task::new(name, processed_file, configuration))
    }

    pub fn new(name: TaskName, target_file: &Rc<ProcessedFile>, configuration: Array) -> Task {
        Task {
            name,
            source_file: target_file.original_file(),
            target_file: target_file.clone(),
            configuration: RefCell::new(configuration),
            target_file_extension: RefCell::new(None),
            executed: Cell::new(false),
            successful: Cell::new(None),
        }
    }

    /// `getType()`.
    pub fn task_type(&self) -> &'static str {
        "Image"
    }

    /// `getName()`.
    pub fn name(&self) -> TaskName {
        self.name
    }

    pub fn target_file(&self) -> &Rc<ProcessedFile> {
        &self.target_file
    }

    pub fn source_file(&self) -> &Rc<File> {
        &self.source_file
    }

    /// `getConfiguration()`.
    pub fn configuration(&self) -> Array {
        self.configuration.borrow().clone()
    }

    /// `getChecksumData()`.
    fn checksum_data(&self, fal: &Fal) -> Result<[Vec<u8>; 3], Error> {
        Ok([
            self.source_file.uid().to_string().into_bytes(),
            format!(
                "{}.{}{}",
                self.task_type(),
                self.name.as_str(),
                self.source_file.modification_time(fal)?
            )
            .into_bytes(),
            serialize_configuration(fal, &self.configuration())?,
        ])
    }

    /// `getConfigurationChecksum()`: the first ten hex digits of the MD5 of the checksum data.
    pub fn configuration_checksum(&self, fal: &Fal) -> Result<String, Error> {
        let input = self.checksum_data(fal)?.join(&b'|');
        Ok(crate::imaging::md5_hex(&input)[..10].to_string())
    }

    /// `getTargetFileName()`: `preview_<name>_<checksum>.<ext>` or `csm_<name>_<checksum>.<ext>`.
    pub fn target_file_name(&self, fal: &Fal) -> Result<String, Error> {
        let prefix = match self.name {
            TaskName::Preview => "preview_",
            TaskName::CropScaleMask => "csm_",
        };
        Ok(format!(
            "{prefix}{}_{}.{}",
            self.source_file.name_without_extension(),
            self.configuration_checksum(fal)?,
            self.target_file_extension(fal)
        ))
    }

    /// `getTargetFileExtension()`: `fileExtension` of the configuration or the extension
    /// `imageFileConversionFormats` maps the original's to.
    pub fn target_file_extension(&self, fal: &Fal) -> String {
        if let Some(extension) = self.target_file_extension.borrow().as_ref() {
            return extension.clone();
        }
        let extension = match get(&self.configuration.borrow(), "fileExtension")
            .filter(|value| value.to_bool())
        {
            Some(extension) => values::string(extension),
            None => GraphicalFunctions::new(fal)
                .determine_default_processing_file_extension(&self.source_file.extension()),
        };
        *self.target_file_extension.borrow_mut() = Some(extension.clone());
        extension
    }

    /// `isExecuted()`.
    pub fn is_executed(&self) -> bool {
        self.executed.get()
    }

    /// `setExecuted($successful)`.
    pub fn set_executed(&self, successful: bool) {
        self.executed.set(true);
        self.successful.set(Some(successful));
    }

    /// `isSuccessful()`.
    pub fn is_successful(&self) -> Result<bool, Error> {
        if !self.executed.get() {
            return Err(Error::exception(
                class::LOGIC,
                1352549235,
                "Task has not been executed; cannot determine success.",
            ));
        }
        Ok(self.successful.get().unwrap_or(false))
    }

    /// `fileNeedsProcessing()`: new, missing, changed original or another checksum; deletes the
    /// outdated file.
    pub fn file_needs_processing(&self, fal: &Fal) -> Result<bool, Error> {
        let processed = &self.target_file;
        if !processed.is_processed(fal)? {
            return Ok(true);
        }
        let checksum = processed.property(fal, "checksum")?;
        let checksum_ok = !checksum.to_bool()
            || matches!(&checksum, Value::String(text) if *text == self.configuration_checksum(fal)?.as_bytes());
        let needs_reprocessing = processed.is_new()
            || (!processed.uses_original_file() && !processed.exists(fal)?)
            || processed.needs_reprocessing(fal)?
            || !checksum_ok;
        if needs_reprocessing && processed.exists(fal)? {
            processed.delete(fal, false)?;
        }
        Ok(needs_reprocessing)
    }

    /// `sanitizeConfiguration()`: previews get `width`/`height` in 1..1000 (default 64) and nothing
    /// else; integer-like values become integers.
    pub fn sanitize_configuration(&self) -> Result<(), Error> {
        let configuration = self.configuration();
        let sanitized = match self.name {
            TaskName::Preview => sanitize_preview_configuration(&configuration)?,
            TaskName::CropScaleMask => sanitize_integers(&configuration),
        };
        *self.configuration.borrow_mut() = sanitized;
        Ok(())
    }
}

/// `AbstractTask::sanitizeConfiguration()`.
pub fn sanitize_integers(configuration: &Array) -> Array {
    configuration
        .iter()
        .map(|(key, value)| {
            let value = if values::can_be_interpreted_as_integer(value) {
                Value::Int(values::int(value))
            } else {
                value.clone()
            };
            (key.clone(), value)
        })
        .collect()
}

/// `ImagePreviewTask::sanitizeConfiguration()`.
pub fn sanitize_preview_configuration(configuration: &Array) -> Result<Array, Error> {
    let mut merged = values::array([("width", Value::Int(64)), ("height", Value::Int(64))]);
    for (key, value) in configuration.iter() {
        merged.insert(key.clone(), value.clone());
    }
    for name in ["width", "height"] {
        let value = get(&merged, name).cloned().unwrap_or(Value::Null);
        merged.insert(
            name,
            force_integer_in_range(values::int(&value), 1, 1000, 0),
        );
    }
    let closure = "TYPO3\\CMS\\Core\\Resource\\Processing\\ImagePreviewTask::{closure}()";
    let mut filtered = Array::new();
    for (key, value) in merged.iter() {
        if matches!(value, Value::Float(_) | Value::Object(_)) {
            return Err(crate::imaging::type_error(
                closure,
                1,
                "value",
                "array|string|int|bool|null",
                value,
            ));
        }
        let typo3_php::Key::String(name) = key else {
            return Err(crate::imaging::type_error(
                closure,
                2,
                "name",
                "string",
                &key.to_value(),
            ));
        };
        if value.to_bool() && matches!(name.as_slice(), b"width" | b"height") {
            filtered.insert(key.clone(), value.clone());
        }
    }
    Ok(sanitize_integers(&filtered))
}
