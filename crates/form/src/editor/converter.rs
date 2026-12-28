//! `FormDefinitionArrayConverter`: the JSON of the form editor. What only a module can do with it
//! follows in the action ([`super::conversion::for_storage`]).

use typo3_datahandler::php::from_json;
use typo3_extbase::property::{Converted, PropertyMappingConfiguration, TypeConverter};
use typo3_extbase::{Error, Extbase, Result, domain_object};
use typo3_fluid_typo3::php::value_to_string;
use typo3_php::{Array, Value};

use super::conversion::{FORM, filter_empty_arrays, signatures, values_for_storage};
use super::setup::EditorSetup;
use super::validation::{PROPERTY_EXCEPTION, Validator, property_error, type_error};
use crate::array::isset;
use crate::{Forms, class};

pub(super) const DEFINITION: &str = class!("Type\\FormDefinitionArray");
pub(crate) const CONVERTER: &str =
    class!("Mvc\\Property\\TypeConverter\\FormDefinitionArrayConverter");

pub(crate) struct FormDefinitionConverter;

fn decode(source: &[u8]) -> Result<Array> {
    let json = serde_json::from_slice(source).map_err(|_| {
        let reason = match std::str::from_utf8(source) {
            Ok(_) => "Syntax error",
            Err(_) => "Malformed UTF-8 characters, possibly incorrectly encoded",
        };
        let message = format!("Unable to decode JSON source: {reason}");
        property_error(1512578002, message)
    })?;
    match from_json(&json) {
        Value::Array(definition) => Ok(definition),
        Value::Null | Value::Bool(false) => Ok(Array::new()),
        value => {
            let message = match value {
                Value::String(_) => "Cannot unset string offsets",
                _ => "Cannot unset offset in a non-array variable",
            };
            Err(Error::new(typo3_php::Error::ERROR, 0, message))
        }
    }
}

fn convert(extbase: &Extbase, source: &[u8]) -> Result<Array> {
    let mut definition = decode(source)?;
    let form = match isset(&definition, FORM) {
        None => String::new(),
        Some(Value::String(form)) => String::from_utf8_lossy(form).into_owned(),
        Some(form) => {
            return Err(type_error(
                "Mvc\\Property\\TypeConverter\\FormDefinitionArrayConverter::retrieveSessionToken(): Argument #1 ($formPersistenceIdentifier) must be of type string",
                form,
            ));
        }
    };
    definition.remove(&FORM.into());
    let signatures = signatures(extbase, &form)?;

    let value = |name: &str| isset(&definition, name).cloned().unwrap_or(Value::Null);
    let identifier = value("identifier");
    for name in ["identifier", "prototypeName"] {
        let signature = isset(&definition, &format!("_orig_{name}")).cloned();
        let signature = signature.unwrap_or_else(|| Array::new().into());
        let content = [identifier.clone(), name.into()];
        match signatures.is_unchanged(&content, &value(name), &signature) {
            Ok(true) => {}
            Err(Error::Exception(error)) if error.class != PROPERTY_EXCEPTION => {
                return Err(Error::Exception(error));
            }
            _ => {
                return Err(property_error(
                    1528538322,
                    "Unauthorized modification of \"prototype name\" or \"identifier\".",
                ));
            }
        }
    }

    let forms = Forms::new(&extbase.shared(), None);
    let prototype = forms.prototype(&value_to_string(&value("prototypeName"))?)?;
    let validator = Validator {
        setup: &EditorSetup::new(extbase, &prototype)?,
        signatures: &signatures,
    };
    validator.validate(&definition)?;
    values_for_storage(&filter_empty_arrays(&definition))
}

impl TypeConverter for FormDefinitionConverter {
    fn source_types(&self) -> &[&str] {
        &["string"]
    }

    fn target_type(&self) -> &str {
        DEFINITION
    }

    fn priority(&self) -> i64 {
        10
    }

    fn convert_from(
        &self,
        source: &Value,
        _: &str,
        _: &Array,
        _: &PropertyMappingConfiguration,
        extbase: &Extbase,
    ) -> Result<Converted> {
        let source = domain_object::string(source)?;
        let definition = convert(extbase, &source)?;
        Ok(Converted::Value(definition.into()))
    }
}
