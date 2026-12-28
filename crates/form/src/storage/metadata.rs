//! `FormDefinitionMetadataExtractor`: identifier, type, label and prototype of a definition
//! without parsing the whole file.

use typo3_fluid_typo3::link::site_array_to_php;
use typo3_php::{Array, Value};

const PROPERTIES: [&str; 4] = ["identifier", "type", "label", "prototypeName"];

/// `trim(explode(':', $line, 2)[0])`.
fn property(line: &str) -> &str {
    typo3_fluid_typo3::php::php_trim(line.split(':').next().unwrap_or_default())
}

/// `extract()`: the properties as strings.
pub fn extract(definition: &str) -> Array {
    let mut metadata = Array::new();
    let mut block: Vec<&str> = Vec::new();
    for line in definition.split('\n') {
        if line.starts_with([' ', '#']) || typo3_fluid_typo3::php::php_trim(line).is_empty() {
            if !block.is_empty() {
                block.push(line);
            }
            continue;
        }
        parse_block(&block, &mut metadata);
        block.clear();
        if PROPERTIES.contains(&property(line)) {
            block.push(line);
        }
    }
    parse_block(&block, &mut metadata);
    metadata
}

fn parse_block(block: &[&str], metadata: &mut Array) {
    let Some(first) = block.first() else {
        return;
    };
    let name = property(first);
    let value = match typo3_site::yaml::parse(&block.join("\n"), false) {
        Ok(typo3_site::Value::Array(parsed)) => {
            let parsed = site_array_to_php(&parsed);
            parsed.get(&name.into()).cloned().unwrap_or(Value::Null)
        }
        Ok(_) => Value::Null,
        Err(_) => "".into(),
    };
    if !matches!(value, Value::Null | Value::Array(_))
        && let Ok(text) = typo3_fluid_typo3::php::value_to_string(&value)
    {
        metadata.insert(name, text);
    }
}
