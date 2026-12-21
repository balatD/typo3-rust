//! `GalleryProcessor`: the gallery of media without files; media dimensions need FAL.

use typo3_php::{Array as PhpArray, Key, Value as PhpValue};
use typo3_typoscript::TypoScriptArray;

use super::{applies, wrapped};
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
    if !files.is_empty() {
        return Err(Error::unsupported(
            "the gallery data processor with files (media dimensions need FAL)",
        ));
    }
    let value = |renderer: &mut ContentObjectRenderer<'_>, key: &str, field: Option<&str>| {
        let default = field
            .and_then(|field| renderer.data.get(field).cloned())
            .unwrap_or(Value::from(""));
        renderer.std_wrap_value(key, configuration, default)
    };
    let _columns = value(renderer, "numberOfColumns", Some("imagecols"))?.to_int();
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
    let _crop_variant = value(renderer, "cropVariant", None)?;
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
    let vertical = position
        .get(&Key::from("vertical"))
        .map(crate::bridge::php_string)
        .unwrap_or_default();
    let mut width = PhpValue::Int(if vertical == "intext" {
        max_width_in_text
    } else {
        max_width
    });
    // calculateRowsAndColumns() without files: one column, no rows.
    let columns = 1;
    let spacing_total = (columns - 1) * column_spacing;
    let mut available = (crate::bridge::php_int(&width) - spacing_total).max(1) as f64;
    if border_enabled {
        available -= ((columns * 2) * border_padding + (columns * 2) * border_width) as f64;
    }
    if equal_height != 0 {
        width = PhpValue::Float(0.0);
    } else if equal_width != 0 {
        let total = (columns * equal_width) as f64;
        let correction = (total / available).max(1.0);
        width = PhpValue::Float((total / correction).floor());
    }
    let mut count = PhpArray::new();
    count.insert("files", 0);
    count.insert("columns", columns);
    count.insert("rows", 0);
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
    gallery.insert("rows", PhpValue::Array(PhpArray::new()));
    let name = wrapped(renderer, "as", configuration, Value::from("gallery"))?.to_php_string();
    data.insert(name.as_str(), PhpValue::Array(gallery));
    Ok(data)
}
