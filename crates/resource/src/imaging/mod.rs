//! `core/Classes/Imaging` as file processing needs it: image dimensions, processing
//! instructions, crop variants, SVG dimensions and the GraphicsMagick/ImageMagick command lines of
//! `GraphicalFunctions` (icons are not part of this port).

pub mod command;
pub mod graphical_functions;
pub mod instructions;
pub mod manipulation;
pub mod svg;

use std::rc::Rc;

use typo3_php::{Array, Key, Value, Warnings};

pub use graphical_functions::GraphicalFunctions;
pub use instructions::{
    Dimension, IconSize, ImageDimension, ImageProcessingInstructions, ImageProcessingResult,
};
pub use manipulation::{Area, CropVariant, CropVariantCollection, Ratio};

use crate::{Error, Fal};

/// `md5()`.
pub(crate) fn md5_hex(data: &[u8]) -> String {
    use md5::Digest;
    md5::Md5::digest(data)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// `(int)$value`.
pub(crate) fn php_int(value: &Value) -> i64 {
    crate::values::int(value)
}

/// `(float)$value`.
pub(crate) fn php_float(value: &Value) -> f64 {
    typo3_php::operators::to_float(value, &mut Warnings(&mut Vec::new()))
}

/// The `TypeError` of a parameter of a user function (without PHP's "called in" location).
pub(crate) fn type_error(
    function: &str,
    position: usize,
    name: &str,
    expected: &str,
    given: &Value,
) -> Error {
    Error::exception(
        "TypeError",
        0,
        format!(
            "{function}: Argument #{position} (${name}) must be of type {expected}, {} given",
            typo3_php::php::type_name(given)
        ),
    )
}

/// `stdClass` of `json_decode()` without `$associative`.
#[derive(Debug, Clone)]
pub(crate) struct StdClass(Array);

impl typo3_php::Object for StdClass {
    fn class_name(&self) -> &str {
        "stdClass"
    }

    fn property(&self, name: &str) -> Option<Value> {
        self.0.get(&Key::String(name.as_bytes().to_vec())).cloned()
    }

    fn properties(&self) -> Array {
        self.0.clone()
    }
}

/// `json_decode($json, $associative)`: `None` for invalid JSON and `null`.
pub(crate) fn json_decode(json: &str, associative: bool) -> Option<Value> {
    fn convert(value: serde_json::Value, associative: bool) -> Value {
        match value {
            serde_json::Value::Null => Value::Null,
            serde_json::Value::Bool(b) => Value::Bool(b),
            serde_json::Value::Number(number) => match number.as_i64() {
                Some(int) => Value::Int(int),
                None => Value::Float(number.as_f64().unwrap_or(0.0)),
            },
            serde_json::Value::String(text) => Value::from(text),
            serde_json::Value::Array(items) => Value::Array(
                items
                    .into_iter()
                    .map(|item| convert(item, associative))
                    .collect(),
            ),
            serde_json::Value::Object(map) => {
                if associative {
                    Value::Array(
                        map.into_iter()
                            .map(|(key, value)| (key, convert(value, true)))
                            .collect(),
                    )
                } else {
                    let properties: Array = map
                        .into_iter()
                        .map(|(key, value)| (Key::String(key.into_bytes()), convert(value, false)))
                        .collect();
                    Value::Object(Rc::new(StdClass(properties)))
                }
            }
        }
    }
    let parsed: serde_json::Value = serde_json::from_str(json).ok()?;
    let value = convert(parsed, associative);
    (!value.is_null()).then_some(value)
}

/// `json_decode($json, true)`.
pub(crate) fn json_decode_assoc(json: &str) -> Option<Value> {
    json_decode(json, true)
}

/// `$value->name` of a decoded JSON object; `None` for other values (a warning in PHP).
pub(crate) fn object_property(value: &Value, name: &str) -> Option<Value> {
    match value {
        Value::Object(object) => object.property(name),
        _ => None,
    }
}

/// `realpath()` of a path TYPO3 sees: the canonical path below the mount it lies in, `None` for
/// missing files.
pub fn realpath(fal: &Fal, path: &str) -> Option<String> {
    let real = fal.fs().real(path).canonicalize().ok()?;
    let mut best: Option<(usize, String)> = None;
    for (prefix, directory) in &fal.environment.mounts {
        let Ok(directory) = directory.canonicalize() else {
            continue;
        };
        if let Ok(rest) = real.strip_prefix(&directory) {
            let length = directory.as_os_str().len();
            if best
                .as_ref()
                .is_none_or(|(best_length, _)| length > *best_length)
            {
                let rest = rest.to_string_lossy();
                let virtual_path = if rest.is_empty() {
                    prefix.trim_end_matches('/').to_string()
                } else {
                    format!("{}/{rest}", prefix.trim_end_matches('/'))
                };
                best = Some((length, virtual_path));
            }
        }
    }
    Some(best.map_or_else(|| real.to_string_lossy().into_owned(), |(_, path)| path))
}
