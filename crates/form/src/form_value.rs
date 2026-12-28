//! `Service\FormValueResolver`: values as the summary page and the mails show them.

use std::rc::Rc;

use typo3_extbase::Result;
use typo3_extbase::persistence::ObjectStorage;
use typo3_fluid_typo3::date::PhpDateTime;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Value};

use crate::elements::option_labels;
use crate::model::Renderable;
use crate::runtime::FormRuntime;
use crate::translation_frontend::translate_element_value;

/// `resolveDisplayValue()`.
pub(crate) fn display_value(
    element: &Rc<Renderable>,
    value: &Value,
    runtime: &Rc<FormRuntime>,
) -> Result<Value> {
    if let Some(processed) = element.class().process_value(element, value, runtime)? {
        return Ok(processed);
    }
    if element.properties().array_at(&["options"]).is_some() {
        let target = element.clone().into();
        let options = translate_element_value(&target, &["options"], runtime, None)?;
        if let Value::Array(options) = options {
            return Ok(option_labels(value, &options));
        }
    }
    if let Some(storage) = ObjectStorage::from_value(value) {
        let names = storage.to_vec()?;
        let names = names.iter().map(|object| object_text(element, object));
        return Ok(Value::Array(names.collect::<Result<Array>>()?));
    }
    match value {
        Value::Object(_) => object_text(element, value),
        value => Ok(value.clone()),
    }
}

/// `processObject()`.
fn object_text(element: &Renderable, value: &Value) -> Result<Value> {
    if let Some(text) = element.class().value_to_string(element, value)? {
        return Ok(text.into());
    }
    let Value::Object(object) = value else {
        return Ok(value.clone());
    };
    let date = object
        .as_any()
        .and_then(|object| object.downcast_ref::<PhpDateTime>());
    if let Some(date) = date {
        return Ok(date.get().format(b"Y-m-d\\TH:i:sP").into());
    }
    if object.instance_of(typo3_extbase::domain::FILE_REFERENCE) {
        let resource = object.call_method("getOriginalResource", Vec::new())?;
        if let Value::Object(resource) = resource {
            return Ok(resource.call_method("getName", Vec::new())?);
        }
    }
    if object.instance_of("TYPO3\\CMS\\Core\\Resource\\File") {
        return Ok(object.call_method("getName", Vec::new())?);
    }
    Ok(match object.to_php_string() {
        Some(text) => Value::String(text),
        None => format!("Object [{}]", object.class_name()).into(),
    })
}
