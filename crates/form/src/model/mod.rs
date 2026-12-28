//! `Domain\Model`: a form with its pages, sections and elements, built from a definition and
//! the prototype it uses.

mod class;
mod definition;
mod element;
mod factory;
mod processing_rule;
mod variant;

pub use class::{Classes, ElementClass, ElementKind};
pub(crate) use class::{FILE_UPLOAD, element_class};
pub use definition::FormDefinition;
pub use element::Renderable;
pub(crate) use element::list;
pub use factory::build;
pub use processing_rule::ProcessingRule;
pub use variant::Variant;

use typo3_extbase::{Error, Result};
use typo3_page_renderer::util::merge_recursive_with_overrule;
use typo3_php::php::type_name;
use typo3_php::{Array, Key, Value};

use crate::array::{isset, key_string, remove_null_values};
use crate::class;

macro_rules! model_exception {
    ($($name:ident = $class:literal,)*) => {
        $(pub(crate) fn $name(code: i64, message: impl Into<String>) -> Error {
            Error::new(class!($class), code, message)
        })*
    };
}

model_exception! {
    form_exception = "Exception",
    rendering_exception = "Domain\\Exception\\RenderingException",
    identifier_not_valid = "Domain\\Exception\\IdentifierNotValidException",
    type_not_found = "Domain\\Exception\\TypeDefinitionNotFoundException",
    type_not_valid = "Domain\\Exception\\TypeDefinitionNotValidException",
    duplicate_element = "Domain\\Model\\Exception\\DuplicateFormElementException",
    finisher_not_found = "Domain\\Model\\Exception\\FinisherPresetNotFoundException",
    validator_not_found = "Domain\\Model\\Exception\\ValidatorPresetNotFoundException",
    inconsistent_definition = "Domain\\Model\\Exception\\FormDefinitionConsistencyException",
}

/// The `TypeError` of a method whose parameter has another type.
pub(crate) fn type_error(
    method: &str,
    position: usize,
    name: &str,
    expected: &str,
    given: &Value,
) -> Error {
    Error::new(
        typo3_php::Error::TYPE_ERROR,
        0,
        format!(
            "{method}: Argument #{position} (${name}) must be of type {expected}, {} given",
            type_name(given)
        ),
    )
}

/// A `string` parameter of a method.
pub(crate) fn string(value: &Value, method: &str, position: usize, name: &str) -> Result<String> {
    match value {
        Value::String(text) => Ok(String::from_utf8_lossy(text).into_owned()),
        value => Err(type_error(method, position, name, "string", value)),
    }
}

/// `foreach` over an option that has to be an array.
pub(crate) fn entries(options: &Array, name: &str) -> Result<Array> {
    match isset(options, name) {
        None => Ok(Array::new()),
        Some(Value::Array(entries)) => Ok(entries.clone()),
        Some(_) => Err(Error::unsupported(format!(
            "the option \"{name}\" that is no list"
        ))),
    }
}

/// `assertAllArrayKeysAreValid()`.
pub(crate) fn assert_keys(options: &Array, allowed: &[&str]) -> Result<()> {
    let unknown: Vec<String> = options
        .keys()
        .filter(|key| !allowed.iter().any(|name| Key::from(*name) == **key))
        .map(key_string)
        .collect();
    if unknown.is_empty() {
        return Ok(());
    }
    Err(Error::new(
        "InvalidArgumentException",
        1325697085,
        format!(
            "The options \"{}\" were not allowed (allowed were: \"{}\")",
            unknown.join(", "),
            allowed.join(", ")
        ),
    ))
}

/// `setRenderingOption()` and `setProperty()`: arrays are merged, null removes the option.
pub(crate) fn set_option(options: &mut Array, key: &Key, value: &Value) {
    match (options.get(key), value) {
        (Some(Value::Array(current)), Value::Array(value)) => {
            let mut merged = current.clone();
            merge_recursive_with_overrule(&mut merged, value);
            options.insert(key.clone(), remove_null_values(&merged));
        }
        (_, Value::Null) => drop(options.remove(key)),
        (_, value) => options.insert(key.clone(), value.clone()),
    }
}
