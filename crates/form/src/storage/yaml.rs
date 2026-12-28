//! `YamlSource::save()`: how form definitions look in files.

use typo3_php::{Key, Value};

fn site_value(value: &Value) -> typo3_site::Value {
    use typo3_site::Value as Site;
    match value {
        Value::Null | Value::Object(_) => Site::Null,
        Value::Bool(value) => Site::Bool(*value),
        Value::Int(value) => Site::Int(*value),
        Value::Float(value) => Site::Float(*value),
        Value::String(text) => Site::String(String::from_utf8_lossy(text).into_owned()),
        Value::Array(array) => {
            let entries = array.iter().map(|(key, value)| {
                let key = match key {
                    Key::Int(index) => typo3_site::Key::Int(*index),
                    Key::String(name) => {
                        typo3_site::Key::String(String::from_utf8_lossy(name).into_owned())
                    }
                };
                (key, site_value(value))
            });
            Site::Array(entries.collect())
        }
    }
}

/// The definition with the comments the file begins with (`getHeaderFromFile()`), which `lines`
/// holds with or without their line breaks.
pub(super) fn with_header<'l>(
    lines: impl Iterator<Item = &'l str>,
    definition: typo3_php::Array,
) -> String {
    let header: String = lines.take_while(|line| line.starts_with('#')).collect();
    let yaml = typo3_site::yaml_dump::dump(&site_value(&definition.into()), false);
    format!("{header}\n{yaml}")
}
