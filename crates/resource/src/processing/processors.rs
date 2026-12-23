//! `ProcessorRegistry` with the processors of `$GLOBALS['TYPO3_CONF_VARS']['SYS']['fal']
//! ['processors']` in their dependency order: `SvgImageProcessor`, `DeferredBackendImageProcessor`
//! (backend), `OnlineMedia\Processing\PreviewProcessing` and `LocalImageProcessor` (with the
//! crop/scale/mask and preview helpers).

use typo3_php::{Array, Value};

use super::task::{Task, TaskName};
use crate::file::{AnyFile, FileType};
use crate::imaging::instructions::{ImageDimension, ImageProcessingInstructions};
use crate::imaging::svg::{self, SvgDocument};
use crate::imaging::{Area, GraphicalFunctions, realpath};
use crate::values::{self, get};
use crate::{Error, Fal, class};

/// A processor of `ProcessorRegistry`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Processor {
    /// `SvgImageProcessor`.
    Svg,
    /// `DeferredBackendImageProcessor`.
    DeferredBackend,
    /// `OnlineMedia\Processing\PreviewProcessing`.
    OnlineMediaPreview,
    /// `LocalImageProcessor`.
    LocalImage,
}

/// The processors in the order `DependencyOrderingService` gives the default configuration.
pub const PROCESSORS: [Processor; 4] = [
    Processor::Svg,
    Processor::DeferredBackend,
    Processor::OnlineMediaPreview,
    Processor::LocalImage,
];

/// `ProcessorRegistry::getProcessorByTask()`: the first processor that can process the task.
pub fn processor_by_task(fal: &Fal, task: &Task) -> Result<Processor, Error> {
    for processor in PROCESSORS {
        if processor.can_process_task(fal, task)? {
            return Ok(processor);
        }
    }
    Err(Error::exception(
        class::RUNTIME,
        1560876294,
        format!(
            "No matching file processor found for task type \"{}\" and name \"{}\".",
            task.task_type(),
            task.name().as_str()
        ),
    ))
}

fn greater_than_zero(value: &Value) -> bool {
    typo3_php::compare::compare(
        value,
        &Value::Int(0),
        &mut typo3_php::Warnings(&mut Vec::new()),
    ) > 0
}

/// Whether a `catch (\Exception $e)` catches the error: not PHP's `Error`s, not unsupported
/// behaviour of the port.
fn is_php_exception(error: &Error) -> bool {
    match error {
        Error::Exception { class, .. } => !matches!(
            class.as_str(),
            "TypeError"
                | "ValueError"
                | "Error"
                | "ArgumentCountError"
                | "ArithmeticError"
                | "DivisionByZeroError"
        ),
        Error::Result { .. } | Error::Database(_) => true,
        Error::Unsupported(_) => false,
    }
}

impl Processor {
    /// `canProcessTask($task)`.
    pub fn can_process_task(self, fal: &Fal, task: &Task) -> Result<bool, Error> {
        match self {
            Processor::Svg => {
                Ok(task.task_type() == "Image" && task.target_file_extension(fal) == "svg")
            }
            Processor::DeferredBackend => {
                if !fal.is_backend_request() || task.task_type() != "Image" {
                    return Ok(false);
                }
                if fal.aspects.borrow().defer_file_processing == Some(false) {
                    return Ok(false);
                }
                let source = task.source_file();
                if !greater_than_zero(&source.property(fal, "width")?)
                    || !greater_than_zero(&source.property(fal, "height")?)
                {
                    return Ok(false);
                }
                let folder = source.storage().processing_folder(fal, Some(source))?;
                Ok(!folder.has_file(fal, &task.target_file_name(fal)?)?)
            }
            Processor::OnlineMediaPreview => {
                if task.task_type() != "Image" {
                    return Ok(false);
                }
                let preview = crate::online_media::preview_image(fal, task.source_file())?;
                Ok(preview.is_some_and(|path| fal.fs().file_exists(&path)))
            }
            Processor::LocalImage => Ok(task.task_type() == "Image"),
        }
    }

    /// `processTask($task)`.
    pub fn process_task(self, fal: &Fal, task: &Task) -> Result<(), Error> {
        match self {
            Processor::Svg => process_svg(fal, task),
            Processor::DeferredBackend => process_deferred(fal, task),
            Processor::OnlineMediaPreview => {
                let preview = crate::online_media::preview_image(fal, task.source_file())?;
                process_task_with_local_file(fal, task, preview.as_deref())
            }
            Processor::LocalImage => {
                if check_for_existing_target_file(fal, task)? {
                    return Ok(());
                }
                process_task_with_local_file(fal, task, None)
            }
        }
    }
}

/// `checkForExistingTargetFile()` of `LocalImageProcessor` and `SvgImageProcessor`: takes over a
/// target file processed earlier.
fn check_for_existing_target_file(fal: &Fal, task: &Task) -> Result<bool, Error> {
    let target = task.target_file();
    let storage = target.storage();
    let folder = storage.processing_folder(fal, Some(task.source_file()))?;
    let name = task.target_file_name(fal)?;
    if !folder.has_file(fal, &name)? {
        return Ok(false);
    }
    target.set_name(fal, &name)?;
    let local =
        storage.file_for_local_processing(fal, &AnyFile::Processed(target.clone()), false)?;
    task.set_executed(true);
    let (width, height) = crate::image_info::dimensions(fal, &local)?;
    let properties = values::array([
        ("width", Value::Int(width)),
        ("height", Value::Int(height)),
        ("size", Value::Int(crate::image_info::size(fal, &local))),
        ("checksum", Value::from(task.configuration_checksum(fal)?)),
    ]);
    target.update_properties(fal, &properties)?;
    Ok(true)
}

/// `SvgImageProcessor::processTask()`.
fn process_svg(fal: &Fal, task: &Task) -> Result<(), Error> {
    let (instructions, dimension) =
        match ImageProcessingInstructions::from_processing_task(fal, task) {
            Ok(instructions) => (
                instructions,
                ImageDimension::new(instructions.width, instructions.height),
            ),
            Err(error) if error.class() == Some(class::ZERO_IMAGE_DIMENSION) => (
                ImageProcessingInstructions::new(64, 64, None),
                ImageDimension::new(64, 64),
            ),
            Err(error) => return Err(error),
        };
    let source = task.source_file();
    let properties = values::array([
        ("width", Value::Int(dimension.width)),
        ("height", Value::Int(dimension.height)),
        ("size", Value::Int(source.size(fal)?)),
        ("checksum", Value::from(task.configuration_checksum(fal)?)),
    ]);
    task.target_file().update_properties(fal, &properties)?;
    if check_for_existing_target_file(fal, task)? {
        return Ok(());
    }
    let crop = match instructions.crop_area {
        Some(area) => !area.make_relative_based_on_file(fal, source)?.is_empty(),
        None => false,
    };
    if !crop {
        task.set_executed(true);
        task.target_file().set_uses_original_file(fal)?;
        return Ok(());
    }
    let content = source.contents(fal)?;
    let parsed = match String::from_utf8(content) {
        Ok(content) => SvgDocument::from_string(&content),
        Err(_) => Err(Error::exception(
            svg::INVALID_SVG_CLASS,
            1744620002,
            "SVG content could not be parsed as XML.",
        )),
    };
    let document = match parsed {
        Err(error) if svg::is_invalid_svg(&error) => {
            task.set_executed(true);
            task.target_file().set_uses_original_file(fal)?;
            return Ok(());
        }
        parsed => parsed?,
    };
    let area = instructions.crop_area.unwrap_or_else(Area::create_empty);
    let cropped = document.crop_scale(&area, dimension)?;
    let checksum = task.configuration_checksum(fal)?;
    let temporary = fal.fs().tempnam(
        &fal.configuration,
        &fal.var_path(),
        &format!(
            "{}_{}_{checksum}",
            source.name_without_extension(),
            source.uid()
        ),
        &format!(".{}", task.target_file_extension(fal)),
    )?;
    fal.fs()
        .write(&temporary, cropped.as_bytes())
        .map_err(|error| Error::exception(class::RUNTIME, 0, error.to_string()))?;
    task.set_executed(true);
    let target = task.target_file();
    target.set_name(fal, &task.target_file_name(fal)?)?;
    let properties = values::array([
        ("width", Value::from(dimension.width.to_string())),
        ("height", Value::from(dimension.height.to_string())),
        ("size", Value::Int(crate::image_info::size(fal, &temporary))),
        ("checksum", Value::from(checksum)),
    ]);
    target.update_properties(fal, &properties)?;
    target.update_with_local_file(fal, &temporary)?;
    let _ = fal.fs().unlink(&temporary);
    Ok(())
}

/// `DeferredBackendImageProcessor::processTask()`: a processing URL instead of the image.
fn process_deferred(fal: &Fal, task: &Task) -> Result<(), Error> {
    let dimension = match ImageDimension::from_processing_task(fal, task) {
        Ok(dimension) => dimension,
        Err(error) if error.class() == Some(class::ZERO_IMAGE_DIMENSION) => {
            ImageDimension::new(64, 64)
        }
        Err(error) => return Err(error),
    };
    let processed = task.target_file();
    if !processed.is_persisted() {
        super::repository::add(fal, processed, task)?;
    }
    processed.set_name(fal, &task.target_file_name(fal)?)?;
    let build = fal
        .backend_uri_builder
        .as_ref()
        .ok_or_else(|| Error::unsupported("processing URLs of deferred images without the backend UriBuilder of the host (Fal::backend_uri_builder)"))?;
    let url = build("image_processing", &[("id", processed.uid().to_string())])?;
    processed.update_processing_url(&url);
    let properties = values::array([
        ("width", Value::Int(dimension.width)),
        ("height", Value::Int(dimension.height)),
        ("size", Value::Int(0)),
        ("checksum", Value::from(task.configuration_checksum(fal)?)),
    ]);
    processed.update_properties(fal, &properties)?;
    task.set_executed(true);
    Ok(())
}

/// What the helpers of `LocalImageProcessor` return: the processed file (`filePath`) and the
/// extension it got instead of the expected one.
struct HelperResult {
    file_path: String,
    remap_extension: Option<String>,
}

/// `LocalImageProcessor::processTaskWithLocalFile()`: exceptions mark the task as failed.
fn process_task_with_local_file(
    fal: &Fal,
    task: &Task,
    local_file: Option<&str>,
) -> Result<(), Error> {
    let outcome = (|| -> Result<(), Error> {
        let result = match task.name() {
            TaskName::CropScaleMask => {
                let local = match local_file {
                    Some(local) => local.to_string(),
                    None => task.source_file().for_local_processing(fal, false)?,
                };
                process_crop_scale_mask_with_local_file(fal, task, &local)?
            }
            TaskName::Preview => match local_file {
                None => process_preview(fal, task)?,
                Some(local) => Some(generate_preview_from_local_file(
                    fal,
                    local,
                    &task.configuration(),
                    &temporary_file_path_for_preview(fal, task)?,
                )?),
            },
        };
        let target = task.target_file();
        match result {
            None => {
                task.set_executed(true);
                target.set_uses_original_file(fal)?;
            }
            Some(result)
                if !result.file_path.is_empty() && fal.fs().file_exists(&result.file_path) =>
            {
                task.set_executed(true);
                let (width, height) = crate::image_info::dimensions(fal, &result.file_path)?;
                let size = crate::image_info::size(fal, &result.file_path);
                let name = task.target_file_name(fal)?;
                match &result.remap_extension {
                    Some(extension) => target.set_name(fal, &format!("{name}.{extension}"))?,
                    None => target.set_name(fal, &name)?,
                }
                let properties = values::array([
                    ("width", Value::Int(width)),
                    ("height", Value::Int(height)),
                    ("size", Value::Int(size)),
                    ("checksum", Value::from(task.configuration_checksum(fal)?)),
                ]);
                target.update_properties(fal, &properties)?;
                target.update_with_local_file(fal, &result.file_path)?;
            }
            Some(_) => task.set_executed(false),
        }
        Ok(())
    })();
    match outcome {
        Err(error) if is_php_exception(&error) => {
            task.set_executed(false);
            Ok(())
        }
        other => other,
    }
}

/// A non-strict call's coercion of a configuration value to `int|string`.
fn coerce_int_or_string(
    value: Option<&Value>,
    function: &str,
    position: usize,
    name: &str,
) -> Result<Value, Error> {
    match value.filter(|value| !value.is_null()) {
        None => Ok(Value::from("")),
        Some(value @ (Value::Int(_) | Value::String(_))) => Ok(value.clone()),
        Some(Value::Bool(b)) => Ok(Value::Int(i64::from(*b))),
        Some(Value::Float(f)) if f.fract() == 0.0 && f.is_finite() && f.abs() < 9.2e18 => {
            Ok(Value::Int(*f as i64))
        }
        Some(Value::Float(f)) => Ok(Value::from(typo3_php::php::float_to_string(*f))),
        Some(other) => Err(crate::imaging::type_error(
            function,
            position,
            name,
            "string|int",
            other,
        )),
    }
}

/// `LocalImageProcessor::processCropScaleMaskWithLocalFile()`.
fn process_crop_scale_mask_with_local_file(
    fal: &Fal,
    task: &Task,
    original_file_name: &str,
) -> Result<Option<HelperResult>, Error> {
    let target = task.target_file();
    let target_extension = task.target_file_extension(fal);
    let mut functions = GraphicalFunctions::new(fal);
    let mut configuration = target.processing_configuration();
    if get(&configuration, "additionalParameters").is_none_or(Value::is_null) {
        configuration.insert("additionalParameters", "");
    }
    let resize_arguments = |configuration: &Array| -> Result<(Value, Value, String), Error> {
        let resize = "TYPO3\\CMS\\Core\\Imaging\\GraphicalFunctions::resize()";
        let width = coerce_int_or_string(get(configuration, "width"), resize, 3, "width")?;
        let height = coerce_int_or_string(get(configuration, "height"), resize, 4, "height")?;
        let additional = match get(configuration, "additionalParameters") {
            Some(value @ (Value::Array(_) | Value::Object(_))) => {
                return Err(crate::imaging::type_error(
                    resize,
                    5,
                    "additionalParameters",
                    "string",
                    value,
                ));
            }
            Some(value) => values::string(value),
            None => String::new(),
        };
        Ok((width, height, additional))
    };
    let mut result = match get(&configuration, "maskImages") {
        Some(Value::Array(masks)) => {
            let masks = masks.clone();
            let temporary = filename_for_image_crop_scale_mask(fal, task)?;
            let mask_image = get(&masks, "maskImage").and_then(super::file_of_value);
            let background_image = get(&masks, "backgroundImage").and_then(super::file_of_value);
            match (mask_image, background_image) {
                (Some(mask_image), Some(background_image)) => {
                    let (width, height, additional) = resize_arguments(&configuration)?;
                    let temporary_info = functions.resize(
                        original_file_name,
                        "png",
                        &width,
                        &height,
                        &additional,
                        &configuration,
                        false,
                    )?;
                    if let Some(info) = &temporary_info {
                        let command = format!("-geometry {}x{}!", info.width(), info.height());
                        let input = info.real_path(fal)?;
                        let mask_path = mask_image.for_local_processing(fal, false)?;
                        let background_path = background_image.for_local_processing(fal, false)?;
                        functions.mask(
                            &input,
                            &temporary,
                            &mask_path,
                            &background_path,
                            &command,
                            &configuration,
                        )?;
                        let bottom = get(&masks, "maskBottomImage").and_then(super::file_of_value);
                        let bottom_mask =
                            get(&masks, "maskBottomImageMask").and_then(super::file_of_value);
                        if let (Some(bottom), Some(bottom_mask)) = (bottom, bottom_mask) {
                            let bottom_path = bottom.for_local_processing(fal, false)?;
                            let bottom_mask_path = bottom_mask.for_local_processing(fal, false)?;
                            functions.mask(
                                &temporary,
                                &temporary,
                                &bottom_path,
                                &bottom_mask_path,
                                &command,
                                &configuration,
                            )?;
                        }
                    }
                    temporary_info
                }
                _ => None,
            }
        }
        _ => {
            let (width, height, additional) = resize_arguments(&configuration)?;
            functions.resize(
                original_file_name,
                &target_extension,
                &width,
                &height,
                &additional,
                &configuration,
                false,
            )?
        }
    }
    .map(|info| -> Result<Option<HelperResult>, Error> {
        let remap = (target_extension != info.extension()).then(|| info.extension());
        let real = info.real_path(fal)?;
        if Some(real.clone()) != realpath(fal, original_file_name) {
            Ok(Some(HelperResult {
                file_path: real,
                remap_extension: remap,
            }))
        } else {
            Ok(None)
        }
    })
    .transpose()?
    .flatten();
    if result.is_none() && get(&configuration, "noScale").is_some_and(Value::to_bool) {
        let configuration = task.configuration();
        let local = task.source_file().for_local_processing(fal, false)?;
        let dimensions = functions.image_dimensions(&local)?.ok_or_else(|| {
            Error::exception("Error", 0, "Call to a member function getWidth() on null")
        })?;
        let from = "TYPO3\\CMS\\Core\\Imaging\\ImageProcessingInstructions::fromCropScaleValues()";
        let width = coerce_int_or_string(get(&configuration, "width"), from, 3, "width")?;
        let height = coerce_int_or_string(get(&configuration, "height"), from, 4, "height")?;
        let scale = ImageProcessingInstructions::from_crop_scale_values(
            dimensions.width(),
            dimensions.height(),
            &width,
            &height,
            &configuration,
            fal.configuration.graphics.processor_allow_upscaling,
        )?;
        target.update_properties(
            fal,
            &values::array([
                ("width", Value::Int(scale.width)),
                ("height", Value::Int(scale.height)),
            ]),
        )?;
        result = None;
    }
    Ok(result)
}

/// `getFilenameForImageCropScaleMask()`: `typo3temp/<name>_<uid>_<checksum>.<ext>`.
fn filename_for_image_crop_scale_mask(fal: &Fal, task: &Task) -> Result<String, Error> {
    let extension = task.target_file_extension(fal);
    let extension = extension
        .trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B'])
        .trim_start_matches('.');
    Ok(format!(
        "{}/typo3temp/{}.{extension}",
        fal.public_path(),
        processed_file_name_without_extension(fal, task)?
    ))
}

/// `generateProcessedFileNameWithoutExtension()`.
fn processed_file_name_without_extension(fal: &Fal, task: &Task) -> Result<String, Error> {
    let source = task.source_file();
    Ok(format!(
        "{}_{}_{}",
        source.name_without_extension(),
        source.uid(),
        task.configuration_checksum(fal)?
    ))
}

/// `LocalImageProcessor::processPreview()`: `None` (use the original) for previews larger than
/// the original.
fn process_preview(fal: &Fal, task: &Task) -> Result<Option<HelperResult>, Error> {
    let source = task.source_file();
    task.sanitize_configuration()?;
    let configuration = task.configuration();
    let source_width = source.property(fal, "width")?;
    let source_height = source.property(fal, "height")?;
    let compare = |a: &Value, b: &Value| {
        typo3_php::compare::compare(a, b, &mut typo3_php::Warnings(&mut Vec::new()))
    };
    let width = get(&configuration, "width").cloned().unwrap_or(Value::Null);
    let height = get(&configuration, "height")
        .cloned()
        .unwrap_or(Value::Null);
    if greater_than_zero(&source_width)
        && greater_than_zero(&source_height)
        && (compare(&width, &source_width) > 0 || compare(&height, &source_height) > 0)
    {
        return Ok(None);
    }
    let target_path = temporary_file_path_for_preview(fal, task)?;
    if source.file_type(fal)? != FileType::Image && !source.is_image(fal)? {
        return Err(Error::unsupported(
            "previews of files that are no images (GifBuilder::getTemporaryImageWithText())",
        ));
    }
    let local = source.for_local_processing(fal, false)?;
    Ok(Some(generate_preview_from_local_file(
        fal,
        &local,
        &configuration,
        &target_path,
    )?))
}

/// `getTemporaryFilePathForPreview()`: `GeneralUtility::tempnam('preview_', '.<ext>')`.
fn temporary_file_path_for_preview(fal: &Fal, task: &Task) -> Result<String, Error> {
    fal.fs().tempnam(
        &fal.configuration,
        &fal.var_path(),
        "preview_",
        &format!(".{}", task.target_file_extension(fal)),
    )
}

/// `generatePreviewFromLocalFile()`: a sampled image of at most `width` × `height`.
fn generate_preview_from_local_file(
    fal: &Fal,
    original_file_name: &str,
    configuration: &Array,
    target_file_path: &str,
) -> Result<HelperResult, Error> {
    let mut functions = GraphicalFunctions::new(fal);
    let dimension = |name: &str| {
        format!(
            "{}m",
            get(configuration, name)
                .map(values::string)
                .unwrap_or_default()
        )
    };
    let options = values::array([("sample", Value::Bool(true))]);
    let result = functions.resize(
        original_file_name,
        "WEB",
        &Value::from(dimension("width")),
        &Value::from(dimension("height")),
        "",
        &options,
        false,
    )?;
    let mut target = target_file_path.to_string();
    if let Some(result) = result {
        target = result.real_path(fal)?;
    }
    if !fal.fs().file_exists(&target) {
        return Err(Error::unsupported(
            "the \"No thumb generated!\" image (GifBuilder::getTemporaryImageWithText())",
        ));
    }
    Ok(HelperResult {
        file_path: target,
        remap_extension: None,
    })
}
