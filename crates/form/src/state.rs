//! `FormState` and `FormSession`: what the form keeps in the browser between its pages.

use std::cell::RefCell;

use typo3_extbase::persistence::OBJECT_STORAGE;
use typo3_extbase::{Error, Extbase, Result};
use typo3_fluid_typo3::date::PhpDateTime;
use typo3_php::array::ArrayPath;
use typo3_php::datetime::DateTime;
use typo3_php::serialize::{serialize, unserialize_with_objects};
use typo3_php::{Array, Key, Object, Value};

use crate::array::{set_value_by_path, value_by_path};
use crate::class;
use crate::signature::{Scope, sign, verify};
use crate::upload::{self, PSEUDO_FILE_REFERENCE, PseudoFileReference};

const CLASS: &str = class!("Domain\\Runtime\\FormState");
const BAD_REQUEST: &str = "TYPO3\\CMS\\Core\\Error\\Http\\BadRequestException";

pub(crate) fn bad_request(code: i64, message: &str) -> Error {
    Error::new(BAD_REQUEST, code, message)
}

/// `FormState`: the last displayed page, the values so far and the names of the honeypots.
#[derive(Debug, Clone)]
pub struct FormState {
    /// -1 before the first page was submitted.
    pub last_displayed_page_index: i64,
    pub form_values: Array,
    /// By index of the page.
    pub honeypot_names: Array,
}

impl Default for FormState {
    fn default() -> Self {
        Self {
            last_displayed_page_index: -1,
            form_values: Array::new(),
            honeypot_names: Array::new(),
        }
    }
}

/// The values of a state are written with PHP's `serialize()`; other objects than those the form
/// framework creates itself would get lost there.
fn check_objects(values: &Array) -> Result<()> {
    for value in values.values() {
        match value {
            Value::Array(nested) => check_objects(nested)?,
            Value::Object(object) if object.serialized_properties().is_none() => {
                return Err(Error::unsupported(format!(
                    "the state of a form with an object of {}",
                    object.class_name()
                )));
            }
            _ => {}
        }
    }
    Ok(())
}

/// The state as an object, for `serialize()` and for templates.
struct StateObject(FormState);

impl Object for StateObject {
    fn class_name(&self) -> &str {
        CLASS
    }

    fn serialized_properties(&self) -> Option<Array> {
        let state = &self.0;
        let entries: [(&str, Value); 3] = [
            (
                "\0*\0lastDisplayedPageIndex",
                state.last_displayed_page_index.into(),
            ),
            ("\0*\0formValues", state.form_values.clone().into()),
            ("\0*\0honeypotNames", state.honeypot_names.clone().into()),
        ];
        Some(entries.into_iter().collect())
    }

    fn has_method(&self, name: &str) -> bool {
        [
            "getFormValues",
            "getLastDisplayedPageIndex",
            "isFormSubmitted",
        ]
        .iter()
        .any(|method| method.eq_ignore_ascii_case(name))
    }

    fn call_method(&self, name: &str, _: Vec<Value>) -> Result<Value, typo3_php::Error> {
        Ok(match name.to_ascii_lowercase().as_str() {
            "getformvalues" => self.0.form_values.clone().into(),
            "getlastdisplayedpageindex" => self.0.last_displayed_page_index.into(),
            _ => self.0.is_form_submitted().into(),
        })
    }
}

impl FormState {
    pub fn is_form_submitted(&self) -> bool {
        self.last_displayed_page_index != -1
    }

    pub fn to_value(&self) -> Value {
        Value::object(StateObject(self.clone()))
    }

    /// `getFormValue()`.
    pub fn form_value(&self, path: &str) -> Value {
        value_by_path(&self.form_values, path).unwrap_or(Value::Null)
    }

    /// `setFormValue()`.
    pub fn set_form_value(&mut self, path: &str, value: Value) -> Result<()> {
        set_value_by_path(&mut self.form_values, path, value)
    }

    pub fn honeypot_name(&self, page: usize) -> Option<String> {
        let name = self.honeypot_names.get(&Key::Int(page as i64))?;
        name.as_str().map(str::to_owned)
    }

    /// The signed state for the hidden field `__state`.
    pub(crate) fn to_signed(&self, extbase: &Extbase) -> Result<String> {
        let state = Self {
            form_values: upload::serializable(&self.form_values)?,
            ..self.clone()
        };
        check_objects(&state.form_values)?;
        let serialized = serialize(&state.to_value());
        let encoded = typo3_php::base64::base64_encode(&serialized);
        sign(
            extbase,
            &String::from_utf8_lossy(&encoded),
            Scope::FormState,
        )
    }

    /// The state of the hidden field; nothing of it is read before its signature is checked.
    pub(crate) fn from_signed(extbase: &Extbase, signed: &str) -> Result<Self> {
        let encoded = verify(extbase, signed, Scope::FormState).map_err(|error| match error {
            Error::Exception(_) => bad_request(
                1581862823,
                "The HMAC of the form state could not be validated.",
            ),
            error => error,
        })?;
        let serialized = typo3_php::base64::base64_decode(encoded.as_bytes());
        let failure = RefCell::new(None);
        let keep_error = |value: Result<Value>| match value {
            Ok(value) => Some(value),
            Err(error) => {
                *failure.borrow_mut() = Some(error);
                None
            }
        };
        let create = |class: &[u8], properties: Array| match class {
            b"DateTime" => date_time(&properties),
            class if class == CLASS.as_bytes() => Some(properties.into()),
            class if class == OBJECT_STORAGE.as_bytes() => {
                keep_error(upload::storage_from_state(&properties))
            }
            class if class == PSEUDO_FILE_REFERENCE.as_bytes() => {
                keep_error(PseudoFileReference::from_state(&properties, extbase))
            }
            class => {
                *failure.borrow_mut() = Some(Error::unsupported(format!(
                    "the state of a form with an object of {}",
                    String::from_utf8_lossy(class)
                )));
                None
            }
        };
        let Some(Value::Array(properties)) = unserialize_with_objects(&serialized, &create) else {
            return Err(failure
                .take()
                .unwrap_or_else(|| Error::unsupported("the serialized state of the form")));
        };
        let array = |name: &str| match properties.get(&name.into()) {
            Some(Value::Array(array)) => array.clone(),
            _ => Array::new(),
        };
        let index = properties.at(&["\0*\0lastDisplayedPageIndex"]);
        Ok(Self {
            last_displayed_page_index: index.map_or(-1, typo3_fluid_typo3::php::to_int),
            form_values: array("\0*\0formValues"),
            honeypot_names: array("\0*\0honeypotNames"),
        })
    }
}

/// `DateTime::__unserialize()`.
fn date_time(properties: &Array) -> Option<Value> {
    let text = |name: &str| properties.at(&[name]).and_then(Value::as_str);
    let zone = typo3_fluid_typo3::date::timezone(text("timezone")?)?;
    let date = text("date")?.split('.').next()?.as_bytes();
    let date = DateTime::create_from_format(b"Y-m-d H:i:s", date, zone, 0).ok()??;
    Some(Value::object(PhpDateTime::new(
        date.timestamp,
        date.timezone,
        false,
    )))
}

/// `FormSession`: the identifier that separates the uploads of one visitor from those of others.
#[derive(Debug, Clone)]
pub struct FormSession {
    pub identifier: String,
}

impl FormSession {
    /// A new session, or the one of the hidden field `__session`.
    pub(crate) fn new(extbase: &Extbase, authenticated: Option<&str>) -> Result<Self> {
        let Some(authenticated) = authenticated else {
            return Ok(Self {
                identifier: typo3_authentication::php::random_hex(40),
            });
        };
        let identifier = verify(extbase, authenticated, Scope::FormSession);
        let identifier = identifier.map_err(|error| match error {
            Error::Exception(_) => bad_request(
                1613300274,
                "The HMAC of the form session could not be validated.",
            ),
            error => error,
        })?;
        Ok(Self {
            identifier: identifier.trim_end_matches('|').to_owned(),
        })
    }

    /// `getAuthenticatedIdentifier()`.
    pub(crate) fn authenticated_identifier(&self, extbase: &Extbase) -> Result<String> {
        sign(
            extbase,
            &format!("{}|", self.identifier),
            Scope::FormSession,
        )
    }
}
