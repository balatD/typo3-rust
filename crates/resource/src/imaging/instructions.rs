//! `ImageProcessingInstructions` (the target size and crop of an image), `ImageDimension`,
//! `ImageProcessingResult` and `Dimension` (icon sizes).

use typo3_php::format::{JSON_PRETTY_PRINT, RoundingMode, json_encode, round};
use typo3_php::{Array, Value};

use super::manipulation::Area;
use super::{json_decode, object_property, php_float, php_int, type_error};
use crate::processing::task::Task;
use crate::values::{self, get};
use crate::{Error, Fal, class};

const INSTRUCTIONS_CLASS: &str = "TYPO3\\CMS\\Core\\Imaging\\ImageProcessingInstructions";

/// `ImageProcessingInstructions`: the size of the processed image and the area of the original
/// to crop (`None`: the whole image).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ImageProcessingInstructions {
    pub width: i64,
    pub height: i64,
    pub crop_area: Option<Area>,
}

fn php_round(value: f64) -> i64 {
    typo3_php::php::float_to_int(round(value, 0, RoundingMode::HalfUp))
}

fn compare(a: &Value, b: &Value) -> i32 {
    typo3_php::compare::compare(a, b, &mut typo3_php::Warnings(&mut Vec::new()))
}

impl ImageProcessingInstructions {
    pub fn new(width: i64, height: i64, crop_area: Option<Area>) -> Self {
        ImageProcessingInstructions {
            width,
            height,
            crop_area,
        }
    }

    /// `fromProcessingTask($task)`: the instructions for the source file of a task, from its
    /// `width` and `height` properties.
    pub fn from_processing_task(fal: &Fal, task: &Task) -> Result<Self, Error> {
        let preview =
            task.target_file().task_identifier() == crate::processing::CONTEXT_IMAGE_PREVIEW;
        if preview {
            task.sanitize_configuration()?;
        }
        let configuration = task.configuration();
        let source = task.source_file();
        let width = source.property(fal, "width")?;
        let height = source.property(fal, "height")?;
        Self::from_task_configuration(
            &configuration,
            preview,
            &width,
            &height,
            fal.configuration.graphics.processor_allow_upscaling,
        )
    }

    /// The core of `fromProcessingTask()`: the (sanitized) configuration of an `Image.Preview`
    /// (`preview`) or `Image.CropScaleMask` task and the `width`/`height` properties of the file.
    pub fn from_task_configuration(
        configuration: &Array,
        preview: bool,
        source_width: &Value,
        source_height: &Value,
        allow_upscaling: bool,
    ) -> Result<Self, Error> {
        let options = crop_scale_mask_options(configuration, preview)?;
        let image_width = php_int(source_width);
        let image_height = php_int(source_height);
        if image_width <= 0 || image_height <= 0 {
            return Err(Error::exception(
                class::ZERO_IMAGE_DIMENSION,
                1597310560,
                "Width and height of the image must be greater than zero.",
            ));
        }
        let function = format!("{INSTRUCTIONS_CLASS}::fromCropScaleValues()");
        let dimension = |name: &str, position: usize| -> Result<Value, Error> {
            match get(&options, name).filter(|value| !value.is_null()) {
                None => Ok(Value::from("")),
                Some(value @ (Value::Int(_) | Value::String(_))) => Ok(value.clone()),
                Some(other) => Err(type_error(&function, position, name, "string|int", other)),
            }
        };
        let width = dimension("width", 3)?;
        let height = dimension("height", 4)?;
        Self::from_crop_scale_values(
            image_width,
            image_height,
            &width,
            &height,
            &options,
            allow_upscaling,
        )
    }

    /// `fromCropScaleValues($incomingWidth, $incomingHeight, $width, $height, $options)` with
    /// `processor_allowUpscaling`; `width` and `height` are ints or strings with the `m` (maximum)
    /// and `c` (crop scaling) modifiers.
    pub fn from_crop_scale_values(
        incoming_width: i64,
        incoming_height: i64,
        width: &Value,
        height: &Value,
        options: &Array,
        allow_upscaling: bool,
    ) -> Result<Self, Error> {
        let mut options = streamline_options(options);
        if incoming_width == 0 || incoming_height == 0 {
            return Ok(Self::new(0, 0, None));
        }
        let mut crop_area = get(&options, "crop")
            .and_then(Area::from_value)
            .unwrap_or_else(|| Area::new(0.0, 0.0, incoming_width as f64, incoming_height as f64));
        let width_string = values::string(width);
        let height_string = values::string(height);
        let combined = format!("{width_string}{height_string}");
        let maximum = combined.contains('m');
        let crop_scaling = combined.contains('c');
        if maximum && crop_scaling {
            return Err(Error::exception(
                class::INVALID_ARGUMENT,
                1709840402,
                "Cannot mix m and c modifiers for width/height",
            ));
        }
        let mut width = width.clone();
        let mut height = height.clone();
        if maximum {
            if width_string.contains('m') {
                let limit = get(&options, "maxWidth")
                    .filter(|value| !value.is_null())
                    .map_or(i64::MAX, php_int);
                options.insert("maxWidth", php_int(&width).min(limit));
                width = Value::Int(0);
            }
            if height_string.contains('m') {
                let limit = get(&options, "maxHeight")
                    .filter(|value| !value.is_null())
                    .map_or(i64::MAX, php_int);
                options.insert("maxHeight", php_int(&height).min(limit));
                height = Value::Int(0);
            }
        }
        if php_int(&width) != 0 && php_int(&height) != 0 && crop_scaling {
            let offset = |value: &str| {
                value
                    .find('c')
                    .map_or(0, |position| php_int(&Value::from(&value[position + 1..])))
            };
            let horizontal = offset(&width_string);
            let vertical = offset(&height_string);
            crop_area = apply_crop_scale_to_crop_area(
                crop_area,
                php_int(&width),
                php_int(&height),
                vertical,
                horizontal,
            )?;
        }
        let mut width = php_int(&width);
        let mut height = php_int(&height);
        if width > 0 && height == 0 {
            height = 1.max(php_round(
                crop_area.height() * (width as f64 / crop_area.width()),
            ));
        }
        if height > 0 && width == 0 {
            width = 1.max(php_round(
                crop_area.width() * (height as f64 / crop_area.height()),
            ));
        }
        let option = |name: &str| get(&options, name).filter(|value| value.to_bool()).cloned();
        if let Some(max_width) = option("maxWidth")
            && (compare(&Value::Int(width), &max_width) > 0
                || (width == 0 && compare(&Value::Float(crop_area.width()), &max_width) > 0))
        {
            width = php_int(&max_width);
            height = 1.max(php_round(
                crop_area.height() * (width as f64 / crop_area.width()),
            ));
        }
        if let Some(max_height) = option("maxHeight")
            && (compare(&Value::Int(height), &max_height) > 0
                || (height == 0 && compare(&Value::Float(crop_area.height()), &max_height) > 0))
        {
            height = php_int(&max_height);
            width = 1.max(php_round(
                crop_area.width() * (height as f64 / crop_area.height()),
            ));
        }
        if let Some(min_width) = option("minWidth")
            && ((width > 0 && compare(&Value::Int(width), &min_width) < 0)
                || (width == 0 && compare(&Value::Float(crop_area.width()), &min_width) < 0))
        {
            width = php_int(&min_width);
            height = 1.max(php_round(
                crop_area.height() * (width as f64 / crop_area.width()),
            ));
        }
        if let Some(min_height) = option("minHeight")
            && ((height > 0 && compare(&Value::Int(height), &min_height) < 0)
                || (height == 0 && compare(&Value::Float(crop_area.height()), &min_height) < 0))
        {
            height = php_int(&min_height);
            width = 1.max(php_round(
                crop_area.width() * (height as f64 / crop_area.height()),
            ));
        }
        if width == 0 && height == 0 {
            width = php_round(crop_area.width());
            height = php_round(crop_area.height());
        }
        if width == 0 || height == 0 {
            let pretty = |value: Value| {
                String::from_utf8_lossy(
                    &json_encode(&value, JSON_PRETTY_PRINT).unwrap_or_else(|| b"false".to_vec()),
                )
                .into_owned()
            };
            let details = [
                format!("incomingWidth: {incoming_width}"),
                format!("incomingHeight: {incoming_height}"),
                format!("width: {width}"),
                format!("height: {height}"),
                format!("options: {}", pretty(Value::Array(options.clone()))),
                format!("cropArea: {}", pretty(Value::Array(crop_area.as_array()))),
            ];
            return Err(Error::exception(
                class::LOGIC,
                1709806820,
                format!(
                    "Image processing instructions did not resolve into coherent positive width and height values. This is a bug. Please report. Extra details: {}",
                    details.join(", ")
                ),
            ));
        }
        if !allow_upscaling {
            if width as f64 > crop_area.width() {
                width = php_round(crop_area.width());
                height = php_round(crop_area.height() * (width as f64 / crop_area.width()));
            }
            if height as f64 > crop_area.height() {
                height = php_round(crop_area.height());
                width = php_round(crop_area.width() * (height as f64 / crop_area.height()));
            }
        }
        let crop_area = if typo3_php::php::float_to_int(crop_area.offset_left()) == 0
            && typo3_php::php::float_to_int(crop_area.offset_top()) == 0
            && typo3_php::php::float_to_int(crop_area.width()) == incoming_width
            && typo3_php::php::float_to_int(crop_area.height()) == incoming_height
        {
            None
        } else {
            Some(crop_area)
        };
        Ok(Self::new(width, height, crop_area))
    }
}

fn apply_crop_scale_to_crop_area(
    crop_area: Area,
    width: i64,
    height: i64,
    vertical: i64,
    horizontal: i64,
) -> Result<Area, Error> {
    if !(width > 0 && height > 0 && crop_area.width() > 0.0 && crop_area.height() > 0.0) {
        return Err(Error::exception(
            class::INVALID_ARGUMENT,
            1709810881,
            "Apply crop scale must use concrete width and height",
        ));
    }
    let destination_ratio = width as f64 / height as f64;
    let crop_ratio = crop_area.width() / crop_area.height();
    Ok(if destination_ratio > crop_ratio {
        let w = crop_area.width();
        let h = crop_area.width() / destination_ratio;
        let y = crop_area.offset_top() + (crop_area.height() - h) * (vertical + 100) as f64 / 200.0;
        Area::new(crop_area.offset_left(), y, w, h)
    } else {
        let w = crop_area.height() * destination_ratio;
        let h = crop_area.height();
        let x =
            crop_area.offset_left() + (crop_area.width() - w) * (horizontal + 100) as f64 / 200.0;
        Area::new(x, crop_area.offset_top(), w, h)
    })
}

/// `streamlineOptions()`: `maxW`/`maxH`/`minW`/`minH` renamed, non-positive limits dropped, the
/// `crop` option as `Area` (from JSON or `"x,y,width,height"`).
fn streamline_options(options: &Array) -> Array {
    let mut options = options.clone();
    for (short, long) in [
        ("maxW", "maxWidth"),
        ("maxH", "maxHeight"),
        ("minW", "minWidth"),
        ("minH", "minHeight"),
    ] {
        if let Some(value) = get(&options, short)
            .filter(|value| !value.is_null())
            .cloned()
        {
            options.insert(long, value);
            options.remove(&values::key(short));
        }
    }
    for name in ["maxWidth", "maxHeight", "minWidth", "minHeight"] {
        let value = get(&options, name).cloned().unwrap_or(Value::Null);
        if compare(&value, &Value::Int(0)) <= 0 {
            options.remove(&values::key(name));
        }
    }
    let Some(crop) = get(&options, "crop")
        .filter(|value| !value.is_null())
        .cloned()
    else {
        return options;
    };
    match &crop {
        Value::String(text) if text.is_empty() => {
            options.remove(&values::key("crop"));
        }
        Value::String(text) => {
            let text = String::from_utf8_lossy(text).into_owned();
            let data = json_decode(&text, false);
            let area = if data.as_ref().is_some_and(Value::to_bool) {
                let data = data.unwrap_or(Value::Null);
                let isset =
                    |name: &str| object_property(&data, name).is_some_and(|value| !value.is_null());
                if !isset("x") || !isset("y") || !isset("width") || !isset("height") {
                    None
                } else {
                    let at = |name: &str| {
                        object_property(&data, name).map_or(0.0, |value| php_float(&value))
                    };
                    Some(Area::new(at("x"), at("y"), at("width"), at("height")))
                }
            } else if text.matches(',').count() == 3 {
                let parts: Vec<f64> = text
                    .splitn(4, ',')
                    .map(|part| php_float(&Value::from(part)))
                    .collect();
                Some(Area::new(parts[0], parts[1], parts[2], parts[3]))
            } else {
                None
            };
            match area.filter(|area| !area.is_empty()) {
                Some(area) => options.insert("crop", area.to_value()),
                None => {
                    options.remove(&values::key("crop"));
                }
            }
        }
        other if Area::from_value(other).is_none() => {
            options.remove(&values::key("crop"));
        }
        _ => {}
    }
    options
}

/// `getConfigurationForImageCropScaleMask()`: the options for `fromCropScaleValues()` of a task
/// configuration (sanitized already for previews, whose `width`/`height` become maxima).
pub fn crop_scale_mask_options(configuration: &Array, preview: bool) -> Result<Array, Error> {
    let mut configuration = configuration.clone();
    if preview {
        let width = get(&configuration, "width").cloned().unwrap_or(Value::Null);
        configuration.insert("maxWidth", width);
        configuration.remove(&values::key("width"));
        let height = get(&configuration, "height")
            .cloned()
            .unwrap_or(Value::Null);
        configuration.insert("maxHeight", height);
        configuration.remove(&values::key("height"));
    }
    let mut options = configuration.clone();
    let truthy = |name: &str| {
        get(&configuration, name)
            .filter(|value| value.to_bool())
            .cloned()
    };
    for (long, short) in [
        ("maxWidth", "maxW"),
        ("maxHeight", "maxH"),
        ("minWidth", "minW"),
        ("minHeight", "minH"),
    ] {
        if let Some(value) = truthy(long) {
            options.insert(short, value);
        }
    }
    if let Some(crop) = truthy("crop") {
        options.insert("crop", crop.clone());
        if let Value::String(text) = &crop {
            let text = String::from_utf8_lossy(text).into_owned();
            let data = json_decode(&text, false);
            let area = if data.as_ref().is_some_and(Value::to_bool) {
                let data = data.unwrap_or(Value::Null);
                let at = |name: &str| {
                    object_property(&data, name).map_or(0.0, |value| php_float(&value))
                };
                Area::new(at("x"), at("y"), at("width"), at("height"))
            } else {
                let parts: Vec<&str> = text.splitn(4, ',').collect();
                let at = |index: usize| {
                    parts
                        .get(index)
                        .map_or(0.0, |part| php_float(&Value::from(*part)))
                };
                Area::new(at(0), at(1), at(2), at(3))
            };
            if area.is_empty() {
                options.remove(&values::key("crop"));
            } else {
                options.insert("crop", area.to_value());
            }
        }
    }
    if let Some(no_scale) = truthy("noScale") {
        options.insert("noScale", no_scale);
    }
    Ok(options)
}

/// `ImageDimension`: the size of a processed image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageDimension {
    pub width: i64,
    pub height: i64,
}

impl ImageDimension {
    pub fn new(width: i64, height: i64) -> Self {
        ImageDimension { width, height }
    }

    /// `fromProcessingTask($task)`.
    pub fn from_processing_task(fal: &Fal, task: &Task) -> Result<Self, Error> {
        let instructions = ImageProcessingInstructions::from_processing_task(fal, task)?;
        Ok(ImageDimension::new(instructions.width, instructions.height))
    }
}

/// `ImageProcessingResult`: a (processed) image file with its size.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageProcessingResult {
    file_path: String,
    width: i64,
    height: i64,
}

impl ImageProcessingResult {
    pub fn new(file_path: &str, width: i64, height: i64) -> Self {
        ImageProcessingResult {
            file_path: file_path.to_string(),
            width,
            height,
        }
    }

    pub fn file_path(&self) -> &str {
        &self.file_path
    }

    pub fn width(&self) -> i64 {
        self.width
    }

    pub fn height(&self) -> i64 {
        self.height
    }

    /// `isFile()`.
    pub fn is_file(&self, fal: &Fal) -> bool {
        fal.fs().is_file(&self.file_path)
    }

    /// `getRealPath()`: `realpath()` of the file, a `TypeError` for missing files.
    pub fn real_path(&self, fal: &Fal) -> Result<String, Error> {
        super::realpath(fal, &self.file_path).ok_or_else(|| {
            Error::exception(
                "TypeError",
                0,
                "TYPO3\\CMS\\Core\\Imaging\\ImageProcessingResult::getRealPath(): Return value must be of type string, bool returned",
            )
        })
    }

    /// `getExtension()`: `SplFileInfo::getExtension()`, not lower cased.
    pub fn extension(&self) -> String {
        let name = typo3_php::standard::basename(&self.file_path);
        name.rfind('.')
            .map_or_else(String::new, |position| name[position + 1..].to_string())
    }

    /// `toLegacyArray()`: `[width, height, extension, file path]`.
    pub fn to_legacy_array(&self) -> Array {
        [
            Value::Int(self.width),
            Value::Int(self.height),
            Value::from(self.extension()),
            Value::from(self.file_path.as_str()),
        ]
        .into_iter()
        .collect()
    }
}

/// `IconSize`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconSize {
    Default,
    Small,
    Medium,
    Large,
    Mega,
    Overlay,
}

impl IconSize {
    /// `getDimensions()`.
    pub fn dimensions(self) -> (i64, i64) {
        match self {
            IconSize::Default | IconSize::Small | IconSize::Overlay => (16, 16),
            IconSize::Medium => (32, 32),
            IconSize::Large => (48, 48),
            IconSize::Mega => (64, 64),
        }
    }
}

/// `Dimension`: the size of an icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dimension {
    width: i64,
    height: i64,
}

impl Dimension {
    pub fn new(size: IconSize) -> Self {
        let (width, height) = size.dimensions();
        Dimension { width, height }
    }

    pub fn width(&self) -> i64 {
        self.width
    }

    pub fn height(&self) -> i64 {
        self.height
    }
}

impl Default for Dimension {
    fn default() -> Self {
        Dimension::new(IconSize::Medium)
    }
}
