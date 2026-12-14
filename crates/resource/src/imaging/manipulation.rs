//! `Imaging\ImageManipulation`: `Area`, `Ratio`, `CropVariant` and `CropVariantCollection`, the
//! crop configuration of file references (`sys_file_reference.crop`) and their TCA.

use std::rc::Rc;

use typo3_php::operators::{Arithmetic, arithmetic, to_float};
use typo3_php::{Array, Key, Value, Warnings};

use super::{json_decode_assoc, type_error};
use crate::values::{self, get};
use crate::{Error, Fal, class};

pub const AREA_CLASS: &str = "TYPO3\\CMS\\Core\\Imaging\\ImageManipulation\\Area";
const RATIO_CLASS: &str = "TYPO3\\CMS\\Core\\Imaging\\ImageManipulation\\Ratio";
const CROP_VARIANT_CLASS: &str = "TYPO3\\CMS\\Core\\Imaging\\ImageManipulation\\CropVariant";

fn invalid_configuration(code: i64, message: String) -> Error {
    Error::exception(class::CROP_INVALID_CONFIGURATION, code, message)
}

fn float(value: &Value) -> f64 {
    to_float(value, &mut Warnings(&mut Vec::new()))
}

/// `Area`: a rectangle, relative (0..1) or in pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

impl Area {
    pub fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Area {
            x,
            y,
            width,
            height,
        }
    }

    /// `createFromConfiguration()`: missing values are `0.0`.
    pub fn create_from_configuration(config: &Array) -> Area {
        let at = |name: &str| get(config, name).map_or(0.0, float);
        Area::new(at("x"), at("y"), at("width"), at("height"))
    }

    /// `createFromConfiguration()` with a value that need not be an array (a `TypeError`).
    fn from_configuration_value(value: Option<&Value>) -> Result<Area, Error> {
        match value {
            Some(Value::Array(config)) => Ok(Area::create_from_configuration(config)),
            other => Err(type_error(
                &format!("{AREA_CLASS}::createFromConfiguration()"),
                1,
                "config",
                "array",
                other.unwrap_or(&Value::Null),
            )),
        }
    }

    /// `createMultipleFromConfiguration()`.
    fn multiple_from_configuration_value(value: &Value) -> Result<Vec<Area>, Error> {
        let Value::Array(config) = value else {
            return Err(type_error(
                &format!("{AREA_CLASS}::createMultipleFromConfiguration()"),
                1,
                "config",
                "array",
                value,
            ));
        };
        config
            .values()
            .map(|area| Area::from_configuration_value(Some(area)))
            .collect()
    }

    /// `createEmpty()`.
    pub fn create_empty() -> Area {
        Area::new(0.0, 0.0, 1.0, 1.0)
    }

    pub fn width(&self) -> f64 {
        self.width
    }

    pub fn height(&self) -> f64 {
        self.height
    }

    pub fn offset_left(&self) -> f64 {
        self.x
    }

    pub fn offset_top(&self) -> f64 {
        self.y
    }

    /// `asArray()`.
    pub fn as_array(&self) -> Array {
        values::array([
            ("x", Value::Float(self.x)),
            ("y", Value::Float(self.y)),
            ("width", Value::Float(self.width)),
            ("height", Value::Float(self.height)),
        ])
    }

    /// `makeAbsoluteBasedOnFile()` with the `width` and `height` properties of the file.
    pub fn make_absolute(&self, file_width: &Value, file_height: &Value) -> Result<Area, Error> {
        Ok(Area::new(
            multiply(self.x, file_width)?,
            multiply(self.y, file_height)?,
            multiply(self.width, file_width)?,
            multiply(self.height, file_height)?,
        ))
    }

    /// `makeAbsoluteBasedOnFile($file)`.
    pub fn make_absolute_based_on_file(
        &self,
        fal: &Fal,
        file: &crate::File,
    ) -> Result<Area, Error> {
        self.make_absolute(
            &file.property(fal, "width")?,
            &file.property(fal, "height")?,
        )
    }

    /// `makeRelativeBasedOnFile()` with the `width` and `height` properties of the file.
    pub fn make_relative(&self, file_width: &Value, file_height: &Value) -> Result<Area, Error> {
        if !file_width.to_bool() || !file_height.to_bool() {
            return Ok(Area::create_empty());
        }
        Ok(Area::new(
            divide(self.x, file_width)?,
            divide(self.y, file_height)?,
            divide(self.width, file_width)?,
            divide(self.height, file_height)?,
        ))
    }

    /// `makeRelativeBasedOnFile($file)`.
    pub fn make_relative_based_on_file(
        &self,
        fal: &Fal,
        file: &crate::File,
    ) -> Result<Area, Error> {
        self.make_relative(
            &file.property(fal, "width")?,
            &file.property(fal, "height")?,
        )
    }

    /// `applyRatioRestriction()`.
    pub fn apply_ratio_restriction(&self, ratio: &Ratio) -> Area {
        if ratio.is_free() {
            return *self;
        }
        let expected = ratio.ratio_value();
        let mut area = *self;
        if area.height * expected > area.width {
            area.height = area.width / expected;
            area.y += (self.height - area.height) / 2.0;
        } else {
            area.width = area.height * expected;
            area.x += (self.width - area.width) / 2.0;
        }
        area
    }

    /// `isEmpty()`: the whole image.
    pub fn is_empty(&self) -> bool {
        self.x == 0.0 && self.y == 0.0 && self.width == 1.0 && self.height == 1.0
    }

    /// `__toString()`: `''` for the empty area, else the JSON of `asArray()`.
    pub fn to_php_string(&self) -> String {
        if self.is_empty() {
            return String::new();
        }
        let json =
            typo3_php::format::json_encode(&Value::Array(self.as_array()), 0).unwrap_or_default();
        String::from_utf8_lossy(&json).into_owned()
    }

    /// The area as PHP object, as configurations (`crop`) carry it.
    pub fn to_value(self) -> Value {
        Value::Object(Rc::new(self))
    }

    /// The area of a configuration value that is an `Area` object.
    pub fn from_value(value: &Value) -> Option<Area> {
        match value {
            Value::Object(object) => object.as_any()?.downcast_ref::<Area>().copied(),
            _ => None,
        }
    }

    /// The object `unserialize()` creates from the serialized properties.
    pub fn from_serialized_properties(properties: &Array) -> Area {
        let at = |name: &str| {
            properties
                .get(&Key::String(format!("\0*\0{name}").into_bytes()))
                .map_or(0.0, float)
        };
        Area::new(at("x"), at("y"), at("width"), at("height"))
    }
}

fn multiply(factor: f64, value: &Value) -> Result<f64, Error> {
    let result = arithmetic(
        Arithmetic::Mul,
        &Value::Float(factor),
        value,
        &mut Warnings(&mut Vec::new()),
    )
    .map_err(|error| Error::exception(&error.class, 0, error.message))?;
    Ok(float(&result))
}

fn divide(dividend: f64, value: &Value) -> Result<f64, Error> {
    let result = arithmetic(
        Arithmetic::Div,
        &Value::Float(dividend),
        value,
        &mut Warnings(&mut Vec::new()),
    )
    .map_err(|error| Error::exception(&error.class, 0, error.message))?;
    Ok(float(&result))
}

impl typo3_php::Object for Area {
    fn class_name(&self) -> &str {
        AREA_CLASS
    }

    fn properties(&self) -> Array {
        self.as_array()
    }

    fn public_properties(&self) -> Array {
        Array::new()
    }

    fn to_php_string(&self) -> Option<Vec<u8>> {
        Some(Area::to_php_string(self).into_bytes())
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn serialized_properties(&self) -> Option<Array> {
        Some(
            [
                ("x", self.x),
                ("y", self.y),
                ("width", self.width),
                ("height", self.height),
            ]
            .into_iter()
            .map(|(name, value)| {
                (
                    Key::String(format!("\0*\0{name}").into_bytes()),
                    Value::Float(value),
                )
            })
            .collect(),
        )
    }
}

/// `Ratio`: an allowed aspect ratio of a crop variant; `0.0` is a free ratio.
#[derive(Debug, Clone, PartialEq)]
pub struct Ratio {
    id: String,
    title: String,
    value: f64,
}

impl Ratio {
    pub fn new(id: &str, title: &str, value: f64) -> Self {
        Ratio {
            id: Ratio::prepare_aspect_ratio_id(id),
            title: title.to_string(),
            value,
        }
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    /// `prepareAspectRatioId()`.
    pub fn prepare_aspect_ratio_id(id: &str) -> String {
        id.replace('.', "_")
    }

    /// `createMultipleFromConfiguration()`.
    pub fn create_multiple_from_configuration(config: &Array) -> Result<Vec<Ratio>, Error> {
        let mut ratios = Vec::new();
        for (id, ratio_config) in config.iter() {
            let Key::String(id) = id else {
                let error = type_error(
                    &format!("{RATIO_CLASS}::__construct()"),
                    1,
                    "id",
                    "string",
                    &id.to_value(),
                );
                return Err(invalid_configuration(
                    1486313971,
                    format!("Invalid type for ratio id given: {}", error.message()),
                ));
            };
            let entry = |name: &str| match ratio_config {
                Value::Array(array) => get(array, name).filter(|value| !value.is_null()).cloned(),
                _ => None,
            };
            let title = entry("title").map_or_else(String::new, |title| values::string(&title));
            let value = entry("value").map_or(0.0, |value| float(&value));
            ratios.push(Ratio::new(&String::from_utf8_lossy(id), &title, value));
        }
        Ok(ratios)
    }

    /// `asArray()`.
    pub fn as_array(&self) -> Array {
        values::array([
            ("id", Value::from(self.id.as_str())),
            ("title", Value::from(self.title.as_str())),
            ("value", Value::Float(self.value)),
        ])
    }

    pub fn ratio_value(&self) -> f64 {
        self.value
    }

    pub fn is_free(&self) -> bool {
        self.value == 0.0
    }
}

/// `CropVariant`.
#[derive(Debug, Clone, PartialEq)]
pub struct CropVariant {
    id: String,
    title: String,
    crop_area: Area,
    allowed_aspect_ratios: Vec<Ratio>,
    selected_ratio: String,
    focus_area: Option<Area>,
    cover_areas: Option<Vec<Area>>,
    exclude_from_sync: bool,
}

impl CropVariant {
    /// `new CropVariant(...)`: fails for duplicate ratio ids.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: &str,
        title: &str,
        crop_area: Area,
        allowed_aspect_ratios: Option<Vec<Ratio>>,
        selected_ratio: Option<&str>,
        focus_area: Option<Area>,
        cover_areas: Option<Vec<Area>>,
        exclude_from_sync: bool,
    ) -> Result<Self, Error> {
        let mut variant = CropVariant {
            id: id.to_string(),
            title: title.to_string(),
            crop_area,
            allowed_aspect_ratios: Vec::new(),
            selected_ratio: String::new(),
            focus_area,
            cover_areas,
            exclude_from_sync,
        };
        if let Some(ratios) = allowed_aspect_ratios.filter(|ratios| !ratios.is_empty()) {
            for ratio in ratios {
                if variant.ratio(ratio.id()).is_some() {
                    return Err(invalid_configuration(
                        1485274618,
                        format!(
                            "Ratio with with duplicate ID ({}) is configured. Make sure all configured ratios have different ids.",
                            ratio.id()
                        ),
                    ));
                }
                variant.allowed_aspect_ratios.push(ratio);
            }
            variant.selected_ratio = match selected_ratio {
                Some(selected)
                    if !selected.is_empty()
                        && selected != "0"
                        && variant.ratio(selected).is_some() =>
                {
                    selected.to_string()
                }
                _ => variant.allowed_aspect_ratios[0].id().to_string(),
            };
        }
        Ok(variant)
    }

    /// The ratio with the id, as the array keyed by ratio ids finds it.
    fn ratio(&self, id: &str) -> Option<&Ratio> {
        let key = Key::from(id);
        self.allowed_aspect_ratios
            .iter()
            .find(|ratio| Key::from(ratio.id()) == key)
    }

    /// `createFromConfiguration()`.
    pub fn create_from_configuration(id: &str, config: &Array) -> Result<CropVariant, Error> {
        Self::from_configuration(id, config).map_err(|error| {
            invalid_configuration(
                1485278693,
                format!(
                    "Invalid type in configuration for crop variant: {}",
                    error.message()
                ),
            )
        })
    }

    fn from_configuration(id: &str, config: &Array) -> Result<CropVariant, Error> {
        let isset = |name: &str| get(config, name).filter(|value| !value.is_null());
        let crop_area = Area::from_configuration_value(get(config, "cropArea"))?;
        let ratios = match isset("allowedAspectRatios") {
            Some(Value::Array(ratios)) => Some(Ratio::create_multiple_from_configuration(ratios)?),
            Some(other) => {
                return Err(type_error(
                    &format!("{RATIO_CLASS}::createMultipleFromConfiguration()"),
                    1,
                    "config",
                    "array",
                    other,
                ));
            }
            None => None,
        };
        let focus_area = isset("focusArea")
            .map(|value| Area::from_configuration_value(Some(value)))
            .transpose()?;
        let cover_areas = isset("coverAreas")
            .map(Area::multiple_from_configuration_value)
            .transpose()?;
        let exclude_from_sync = isset("excludeFromSync").is_some_and(filter_validate_boolean);
        let constructor = format!("{CROP_VARIANT_CLASS}::__construct()");
        let title = match isset("title") {
            None => String::new(),
            Some(Value::String(title)) => String::from_utf8_lossy(title).into_owned(),
            Some(other) => return Err(type_error(&constructor, 2, "title", "string", other)),
        };
        let selected_ratio = match isset("selectedRatio") {
            None => None,
            Some(Value::String(selected)) => Some(String::from_utf8_lossy(selected).into_owned()),
            Some(other) => {
                return Err(type_error(
                    &constructor,
                    5,
                    "selectedRatio",
                    "?string",
                    other,
                ));
            }
        };
        CropVariant::new(
            id,
            &title,
            crop_area,
            ratios,
            selected_ratio.as_deref(),
            focus_area,
            cover_areas,
            exclude_from_sync,
        )
    }

    /// `asArray()`.
    pub fn as_array(&self) -> Array {
        let ratios: Array = self
            .allowed_aspect_ratios
            .iter()
            .map(|ratio| (ratio.id(), Value::Array(ratio.as_array())))
            .collect();
        let cover_areas = self.cover_areas.as_ref().map_or(Value::Null, |areas| {
            Value::Array(
                areas
                    .iter()
                    .map(|area| Value::Array(area.as_array()))
                    .collect(),
            )
        });
        values::array([
            ("id", Value::from(self.id.as_str())),
            ("title", Value::from(self.title.as_str())),
            ("cropArea", Value::Array(self.crop_area.as_array())),
            ("allowedAspectRatios", Value::Array(ratios)),
            ("selectedRatio", Value::from(self.selected_ratio.as_str())),
            (
                "focusArea",
                self.focus_area
                    .map_or(Value::Null, |area| Value::Array(area.as_array())),
            ),
            ("coverAreas", cover_areas),
            ("excludeFromSync", Value::Bool(self.exclude_from_sync)),
        ])
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn crop_area(&self) -> Area {
        self.crop_area
    }

    pub fn focus_area(&self) -> Option<Area> {
        self.focus_area
    }

    pub fn is_exclude_from_sync(&self) -> bool {
        self.exclude_from_sync
    }

    pub fn set_exclude_from_sync(&mut self, exclude: bool) {
        self.exclude_from_sync = exclude;
    }

    /// `applyRatioRestrictionToSelectedCropArea()` with the `width` and `height` of the file.
    pub fn apply_ratio_restriction_to_selected_crop_area(
        &self,
        file_width: &Value,
        file_height: &Value,
    ) -> Result<CropVariant, Error> {
        if self.selected_ratio.is_empty() || self.selected_ratio == "0" {
            return Ok(self.clone());
        }
        let ratio = self.ratio(&self.selected_ratio).cloned().ok_or_else(|| {
            Error::exception("TypeError", 0, format!("{AREA_CLASS}::applyRatioRestriction(): Argument #1 ($ratio) must be of type {RATIO_CLASS}, null given"))
        })?;
        let area = self
            .crop_area
            .make_absolute(file_width, file_height)?
            .apply_ratio_restriction(&ratio);
        let mut variant = self.clone();
        variant.crop_area = area.make_relative(file_width, file_height)?;
        Ok(variant)
    }
}

/// `filter_var($value, FILTER_VALIDATE_BOOLEAN)` without `FILTER_NULL_ON_FAILURE`.
fn filter_validate_boolean(value: &Value) -> bool {
    match value {
        Value::Bool(b) => *b,
        Value::Int(i) => *i == 1,
        Value::Float(f) => *f == 1.0,
        Value::String(s) => matches!(
            String::from_utf8_lossy(typo3_php::string::trim(s))
                .to_ascii_lowercase()
                .as_str(),
            "1" | "true" | "on" | "yes"
        ),
        _ => false,
    }
}

/// `CropVariantCollection`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CropVariantCollection {
    crop_variants: Vec<CropVariant>,
}

impl CropVariantCollection {
    /// `new CropVariantCollection($cropVariants)`: fails for duplicate ids.
    pub fn new(crop_variants: Vec<CropVariant>) -> Result<Self, Error> {
        let mut collection = CropVariantCollection::default();
        for variant in crop_variants {
            if collection.variant(variant.id()).is_some() {
                return Err(invalid_configuration(
                    1485284352,
                    format!(
                        "Crop variant with with duplicate ID ({}) is configured. Make sure all configured cropVariants have different ids.",
                        variant.id()
                    ),
                ));
            }
            collection.crop_variants.push(variant);
        }
        Ok(collection)
    }

    fn variant(&self, id: &str) -> Option<&CropVariant> {
        let key = Key::from(id);
        self.crop_variants
            .iter()
            .find(|variant| Key::from(variant.id()) == key)
    }

    /// `create($jsonString, $tcaConfig)`: the persisted crop (JSON) merged into the crop variants
    /// of the TCA; any error yields the empty collection.
    pub fn create(json: &str, tca_config: &Array) -> CropVariantCollection {
        let persisted = if json.is_empty() {
            None
        } else {
            json_decode_assoc(json)
        };
        let persisted_empty = persisted.as_ref().is_none_or(|value| !value.to_bool());
        if persisted_empty && tca_config.is_empty() {
            return CropVariantCollection::default();
        }
        Self::create_from(persisted, tca_config).unwrap_or_default()
    }

    fn create_from(persisted: Option<Value>, tca_config: &Array) -> Option<CropVariantCollection> {
        let config = if tca_config.is_empty() {
            match persisted {
                None => Array::new(),
                Some(value) => typo3_php::operators::to_array(&value),
            }
        } else {
            let persisted = match persisted {
                Some(Value::Array(array)) => array,
                _ => Array::new(),
            };
            let mut merged = Array::new();
            for (id, variant_config) in tca_config.iter() {
                let persisted_variant = match persisted.get(id) {
                    Some(Value::Array(variant)) => variant.clone(),
                    Some(_) | None => {
                        merged.insert(id.clone(), variant_config.clone());
                        continue;
                    }
                };
                let mut variant_config = match variant_config {
                    Value::Array(array) => array.clone(),
                    Value::Null | Value::Bool(false) => Array::new(),
                    _ => return None,
                };
                let persisted_value = |name: &str| {
                    get(&persisted_variant, name)
                        .filter(|value| !value.is_null())
                        .cloned()
                };
                if let Some(crop_area) = persisted_value("cropArea") {
                    variant_config.insert("cropArea", crop_area);
                }
                if let Some(focus_area) = persisted_value("focusArea")
                    && get(&variant_config, "focusArea").is_some_and(|value| !value.is_null())
                {
                    variant_config.insert("focusArea", focus_area);
                }
                if let Some(selected) = persisted_value("selectedRatio")
                    && let Some(Value::Array(ratios)) = get(&variant_config, "allowedAspectRatios")
                    && let Ok(key) =
                        typo3_php::php::array_key(&selected, &mut Warnings(&mut Vec::new()))
                    && ratios.get(&key).is_some_and(|value| !value.is_null())
                {
                    variant_config.insert("selectedRatio", selected);
                }
                merged.insert(id.clone(), Value::Array(variant_config));
            }
            merged
        };
        let mut variants = Vec::new();
        for (id, variant_config) in config.iter() {
            let (Key::String(id), Value::Array(variant_config)) = (id, variant_config) else {
                return None;
            };
            variants.push(
                CropVariant::create_from_configuration(
                    &String::from_utf8_lossy(id),
                    variant_config,
                )
                .ok()?,
            );
        }
        CropVariantCollection::new(variants).ok()
    }

    /// `asArray()`.
    pub fn as_array(&self) -> Array {
        self.crop_variants
            .iter()
            .map(|variant| (variant.id(), Value::Array(variant.as_array())))
            .collect()
    }

    /// `applyRatioRestrictionToSelectedCropArea()` with the `width` and `height` of the file.
    pub fn apply_ratio_restriction_to_selected_crop_area(
        &self,
        file_width: &Value,
        file_height: &Value,
    ) -> Result<CropVariantCollection, Error> {
        let crop_variants = self
            .crop_variants
            .iter()
            .map(|variant| {
                variant.apply_ratio_restriction_to_selected_crop_area(file_width, file_height)
            })
            .collect::<Result<_, _>>()?;
        Ok(CropVariantCollection { crop_variants })
    }

    /// `__toString()`: the persistent keys of the crop variants as JSON.
    pub fn to_php_string(&self) -> String {
        let variants: Array = self
            .crop_variants
            .iter()
            .map(|variant| {
                let filtered = values::without(
                    &variant.as_array(),
                    &["id", "title", "allowedAspectRatios", "coverAreas"],
                );
                (variant.id(), Value::Array(filtered))
            })
            .collect();
        match typo3_php::format::json_encode(&Value::Array(variants), 0) {
            Some(json) if !json.is_empty() => String::from_utf8_lossy(&json).into_owned(),
            _ => "[]".into(),
        }
    }

    /// `getCropArea($id)`.
    pub fn crop_area(&self, id: &str) -> Area {
        self.variant(id)
            .map_or_else(Area::create_empty, CropVariant::crop_area)
    }

    /// `getFocusArea($id)`.
    pub fn focus_area(&self, id: &str) -> Area {
        self.variant(id)
            .and_then(CropVariant::focus_area)
            .unwrap_or_else(Area::create_empty)
    }
}
