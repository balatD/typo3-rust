//! `GalleryProcessor`: rows and columns of the media and their dimensions, with PHP's
//! integer and float arithmetic.

use typo3_fluid_typo3::resource::{self as fluid_resource, Resource};
use typo3_php::operators::{Arithmetic, arithmetic};
use typo3_php::{Array as PhpArray, Key, Value as PhpValue, Warnings};
use typo3_resource::imaging::CropVariantCollection;
use typo3_typoscript::TypoScriptArray;

use super::{applies, wrapped};
use crate::fal::fal_error;
use crate::renderer::ContentObjectRenderer;
use crate::{Error, Value};

/// The positions of an orientation with their `imageorient` values.
type Positions = &'static [(&'static str, &'static [i64])];

const POSITIONS: [(&str, Positions); 2] = [
    (
        "horizontal",
        &[
            ("center", &[0, 8]),
            ("right", &[1, 9, 17, 25]),
            ("left", &[2, 10, 18, 26]),
        ],
    ),
    (
        "vertical",
        &[
            ("above", &[0, 1, 2]),
            ("intext", &[17, 18, 25, 26]),
            ("below", &[8, 9, 10]),
        ],
    ),
];

fn op(operator: Arithmetic, a: &PhpValue, b: &PhpValue) -> Result<PhpValue, Error> {
    arithmetic(operator, a, b, &mut Warnings(&mut Vec::new()))
        .map_err(|error| Error::Engine(error.message))
}

fn compare(a: &PhpValue, b: &PhpValue) -> i32 {
    typo3_php::compare::compare(a, b, &mut Warnings(&mut Vec::new()))
}

/// `max($a, $b)`: the first of equal values.
fn max(a: PhpValue, b: PhpValue) -> PhpValue {
    if compare(&b, &a) > 0 { b } else { a }
}

/// `min($a, $b)`.
fn min(a: PhpValue, b: PhpValue) -> PhpValue {
    if compare(&b, &a) < 0 { b } else { a }
}

/// `floor()`, a float.
fn floor(value: &PhpValue) -> PhpValue {
    PhpValue::Float(typo3_php::operators::to_float(value, &mut Warnings(&mut Vec::new())).floor())
}

fn int(value: i64) -> PhpValue {
    PhpValue::Int(value)
}

/// `getCroppedDimensionalProperty()`.
fn cropped_property(
    fal: &typo3_resource::Fal,
    file: &Resource,
    crop_variant: &str,
    property: &str,
) -> Result<PhpValue, Error> {
    let has_crop = file.has_property(fal, "crop").map_err(fal_error)?
        && file.property(fal, "crop").map_err(fal_error)?.to_bool();
    if !has_crop {
        return file.property(fal, property).map_err(fal_error);
    }
    let crop = typo3_resource::values::string(&file.property(fal, "crop").map_err(fal_error)?);
    let area = CropVariantCollection::create(&crop, &PhpArray::new()).crop_area(crop_variant);
    let absolute = area
        .make_absolute(
            &file.property(fal, "width").map_err(fal_error)?,
            &file.property(fal, "height").map_err(fal_error)?,
        )
        .map_err(fal_error)?;
    let value = absolute
        .as_array()
        .get(&Key::from(property))
        .cloned()
        .unwrap_or(PhpValue::Null);
    Ok(int(typo3_php::operators::to_int(
        &value,
        &mut Warnings(&mut Vec::new()),
    )))
}

/// `GalleryProcessor::process()`.
pub(crate) fn process(
    renderer: &mut ContentObjectRenderer<'_>,
    configuration: &TypoScriptArray,
    mut data: PhpArray,
) -> Result<PhpArray, Error> {
    if !applies(renderer, configuration)? {
        return Ok(data);
    }
    let key = wrapped(
        renderer,
        "filesProcessedDataKey",
        configuration,
        Value::from("files"),
    )?
    .to_php_string();
    let files = match data.get(&Key::from(key.as_str())) {
        Some(PhpValue::Array(files)) => files.clone(),
        _ => {
            return Err(Error::exception(
                1436809789,
                format!("No files found for key {key} in $processedData."),
            ));
        }
    };
    let file_count = files.len() as i64;
    let value = |renderer: &mut ContentObjectRenderer<'_>, key: &str, field: Option<&str>| {
        let default = field
            .and_then(|field| renderer.data.get(field).filter(|v| !v.is_null()).cloned())
            .unwrap_or(Value::from(""));
        renderer.std_wrap_value(key, configuration, default)
    };
    let columns_configured = value(renderer, "numberOfColumns", Some("imagecols"))?.to_int();
    let orientation = value(renderer, "mediaOrientation", Some("imageorient"))?.to_int();
    let max_width = match value(renderer, "maxGalleryWidth", None)?.to_int() {
        0 => 600,
        width => width,
    };
    let max_width_in_text = match value(renderer, "maxGalleryWidthInText", None)?.to_int() {
        0 => 300,
        width => width,
    };
    let equal_height = value(renderer, "equalMediaHeight", Some("imageheight"))?.to_int();
    let equal_width = value(renderer, "equalMediaWidth", Some("imagewidth"))?.to_int();
    let column_spacing = value(renderer, "columnSpacing", None)?.to_int();
    let border_enabled = value(renderer, "borderEnabled", Some("imageborder"))?.truthy();
    let border_width = value(renderer, "borderWidth", None)?.to_int();
    let border_padding = value(renderer, "borderPadding", None)?.to_int();
    let crop_variant = value(renderer, "cropVariant", None)?;
    let crop_variant = if crop_variant.truthy() {
        crop_variant.to_php_string()
    } else {
        "default".to_string()
    };

    let mut position = PhpArray::new();
    position.insert("horizontal", "");
    position.insert("vertical", "");
    position.insert("noWrap", false);
    for (direction, keys) in POSITIONS {
        for (name, orientations) in keys {
            if orientations.contains(&orientation) {
                position.insert(direction, *name);
            }
        }
    }
    if orientation == 25 || orientation == 26 {
        position.insert("noWrap", true);
    }
    let in_text =
        matches!(position.get(&Key::from("vertical")), Some(PhpValue::String(s)) if s == b"intext");
    let mut width = int(if in_text {
        max_width_in_text
    } else {
        max_width
    });

    // calculateRowsAndColumns()
    let mut columns = columns_configured.max(1);
    if columns > file_count {
        columns = file_count;
    }
    if columns == 0 {
        columns = 1;
    }
    let rows = (file_count as f64 / columns as f64).ceil() as i64;

    // calculateMediaWidthsAndHeights()
    let resources: Vec<Resource> = files
        .values()
        .map(|value| {
            fluid_resource::of_value(value)
                .map(|(resource, _)| resource)
                .filter(Resource::is_file_interface)
                .ok_or_else(|| {
                    Error::type_error(
                        "GalleryProcessor::getCroppedDimensionalProperty(): Argument #1 ($fileObject) must be of type TYPO3\\CMS\\Core\\Resource\\FileInterface",
                    )
                })
        })
        .collect::<Result<_, _>>()?;
    let fal = if resources.is_empty() {
        None
    } else {
        Some(renderer.fal()?)
    };
    let fal_context = fal.as_ref().map(|fal| fal.get());
    let property = |file: &Resource, name: &str| -> Result<PhpValue, Error> {
        let fal = fal_context.as_ref().expect("FAL for files");
        cropped_property(fal, file, &crop_variant, name)
    };
    let spacing_total = (columns - 1) * column_spacing;
    let mut available = max(op(Arithmetic::Sub, &width, &int(spacing_total))?, int(1));
    if border_enabled {
        let padding_total = columns * 2 * border_padding;
        let border_total = columns * 2 * border_width;
        available = op(Arithmetic::Sub, &available, &int(padding_total))?;
        available = op(Arithmetic::Sub, &available, &int(border_total))?;
    }
    let mut dimensions: Vec<(PhpValue, PhpValue)> = Vec::new();
    if equal_height != 0 {
        let mut correction = int(1);
        let mut maximum_row_width = int(0);
        'rows: for row in 1..=rows {
            let mut total_row_width = int(0);
            for column in 1..=columns {
                let key = (row - 1) * columns + column - 1;
                if key > file_count - 1 {
                    break 'rows;
                }
                let file = &resources[key as usize];
                let scaling = op(
                    Arithmetic::Div,
                    &int(equal_height),
                    &max(property(file, "height")?, int(1)),
                )?;
                total_row_width = op(
                    Arithmetic::Add,
                    &total_row_width,
                    &op(Arithmetic::Mul, &property(file, "width")?, &scaling)?,
                )?;
            }
            maximum_row_width = max(total_row_width.clone(), maximum_row_width);
            let row_scaling = op(Arithmetic::Div, &total_row_width, &available)?;
            correction = max(row_scaling, correction);
        }
        for file in &resources {
            let height = floor(&op(Arithmetic::Div, &int(equal_height), &correction)?);
            let width = floor(&op(
                Arithmetic::Mul,
                &property(file, "width")?,
                &op(
                    Arithmetic::Div,
                    &height,
                    &max(property(file, "height")?, int(1)),
                )?,
            )?);
            dimensions.push((width, height));
        }
        width = floor(&op(Arithmetic::Div, &maximum_row_width, &correction)?);
    } else if equal_width != 0 {
        let total_row_width = int(columns * equal_width);
        let row_scaling = op(Arithmetic::Div, &total_row_width, &available)?;
        let correction = max(row_scaling, int(1));
        for file in &resources {
            let media_width = floor(&op(Arithmetic::Div, &int(equal_width), &correction)?);
            let media_height = floor(&op(
                Arithmetic::Mul,
                &property(file, "height")?,
                &op(
                    Arithmetic::Div,
                    &media_width,
                    &max(property(file, "width")?, int(1)),
                )?,
            )?);
            dimensions.push((media_width, media_height));
        }
        width = floor(&op(Arithmetic::Div, &total_row_width, &correction)?);
    } else {
        let max_media_width = int(typo3_php::operators::to_int(
            &op(Arithmetic::Div, &available, &int(columns))?,
            &mut Warnings(&mut Vec::new()),
        ));
        for file in &resources {
            let cropped_width = property(file, "width")?;
            let media_width = if compare(&cropped_width, &int(0)) > 0 {
                min(max_media_width.clone(), cropped_width)
            } else {
                max_media_width.clone()
            };
            let media_height = floor(&op(
                Arithmetic::Mul,
                &property(file, "height")?,
                &op(
                    Arithmetic::Div,
                    &media_width,
                    &max(property(file, "width")?, int(1)),
                )?,
            )?);
            dimensions.push((media_width, media_height));
        }
    }

    // prepareGalleryData()
    let mut gallery_rows = PhpArray::new();
    for row in 1..=rows {
        let mut row_columns = PhpArray::new();
        for column in 1..=columns {
            let key = ((row - 1) * columns + column - 1) as usize;
            let mut dimension = PhpArray::new();
            let (media_width, media_height) = dimensions
                .get(key)
                .cloned()
                .unwrap_or((PhpValue::Null, PhpValue::Null));
            dimension.insert("width", media_width);
            dimension.insert("height", media_height);
            let mut cell = PhpArray::new();
            cell.insert(
                "media",
                files.values().nth(key).cloned().unwrap_or(PhpValue::Null),
            );
            cell.insert("dimensions", PhpValue::Array(dimension));
            row_columns.insert(Key::Int(column), PhpValue::Array(cell));
        }
        let mut row_data = PhpArray::new();
        row_data.insert("columns", PhpValue::Array(row_columns));
        gallery_rows.insert(Key::Int(row), PhpValue::Array(row_data));
    }
    let mut count = PhpArray::new();
    count.insert("files", file_count);
    count.insert("columns", columns);
    count.insert("rows", rows);
    let mut border = PhpArray::new();
    border.insert("enabled", border_enabled);
    border.insert("width", border_width);
    border.insert("padding", border_padding);
    let mut gallery = PhpArray::new();
    gallery.insert("position", PhpValue::Array(position));
    gallery.insert("width", width);
    gallery.insert("count", PhpValue::Array(count));
    gallery.insert("columnSpacing", column_spacing);
    gallery.insert("border", PhpValue::Array(border));
    gallery.insert("rows", PhpValue::Array(gallery_rows));
    let name = wrapped(renderer, "as", configuration, Value::from("gallery"))?.to_php_string();
    data.insert(name.as_str(), PhpValue::Array(gallery));
    Ok(data)
}
