//! `FlexFormProcessor`.

use typo3_php::{Array as PhpArray, Key, Value as PhpValue};
use typo3_typoscript::{ArrayValue, TypoScriptArray};

use super::wrapped;
use crate::fluid::{from_php_array, to_php_value};
use crate::renderer::{ContentObjectRenderer, conf_array};
use crate::{Error, Value};

/// `FlexFormProcessor::process()`.
pub(crate) fn process(
    renderer: &mut ContentObjectRenderer<'_>,
    configuration: &TypoScriptArray,
    mut data: PhpArray,
) -> Result<PhpArray, Error> {
    let field = wrapped(
        renderer,
        "fieldName",
        configuration,
        Value::from("pi_flexform"),
    )?
    .to_php_string();
    let original = match data.get(&Key::from("data")) {
        Some(PhpValue::Array(record)) => record.get(&Key::from(field.as_str())).cloned(),
        _ => None,
    };
    let Some(PhpValue::String(original)) = original.filter(|value| !value.is_null()) else {
        return Ok(data);
    };
    let original = String::from_utf8(original).map_err(|_| Error::NotUtf8)?;
    let flex_form = crate::flexform::convert_flex_form_content_to_array(&original)?;
    let mut flex_form = match to_php_value(&Value::Array(flex_form)) {
        PhpValue::Array(array) => array,
        _ => PhpArray::new(),
    };
    if let Some(references) = conf_array(configuration, "references.") {
        process_file_references(renderer, &mut flex_form, references)?;
    }
    if conf_array(configuration, "dataProcessing.").is_some() {
        let mut child = ContentObjectRenderer::new(&mut *renderer.request);
        let mut wrapped_data = crate::Array::new();
        wrapped_data.insert("0".into(), Value::Array(from_php_array(&flex_form)));
        child.start(wrapped_data, "");
        flex_form = child.process_data(configuration, flex_form)?;
    }
    let name = wrapped(renderer, "as", configuration, Value::from("flexFormData"))?.to_php_string();
    data.insert(name.as_str(), PhpValue::Array(flex_form));
    Ok(data)
}

/// `processFileReferences()`.
fn process_file_references(
    renderer: &mut ContentObjectRenderer<'_>,
    data: &mut PhpArray,
    fields: &TypoScriptArray,
) -> Result<(), Error> {
    for (key, field) in fields {
        let key = key.trim_end_matches('.');
        let Some(current) = data.get_mut(&Key::from(key)) else {
            continue;
        };
        match field {
            ArrayValue::Array(nested) => {
                if let PhpValue::Array(nested_data) = current {
                    process_file_references(renderer, nested_data, nested)?;
                } else {
                    return Err(Error::type_error(
                        "FlexFormProcessor::processFileReferences(): Argument #2 ($data) must be of type array",
                    ));
                }
            }
            ArrayValue::Value(field) => {
                let services = renderer.services()?;
                let table = renderer.current_table().to_string();
                let record = renderer.data.clone();
                let files = crate::files::file_references(&services, &table, field, &record)?;
                *current = PhpValue::Array(files.into_iter().collect());
            }
        }
    }
    Ok(())
}
