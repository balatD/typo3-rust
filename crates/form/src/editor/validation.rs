//! `FormDefinitionValidationService` and its validators: an editor changes only what the form editor offers. All
//! other values have a signature with a key that is known to the session of the user alone, from loading to saving.

use typo3_authentication::password_hashing::constant_time_eq;
use typo3_authentication::security::{HashAlgo, HashService};
use typo3_extbase::{Error, Result};
use typo3_fluid_typo3::php::value_to_string;
use typo3_php::php::type_name;
use typo3_php::{Array, Value};

use super::setup::{EditorSetup, Subject};
use crate::array::{as_array, flatten_plain, isset, key_string, value_at_path};
use crate::class;

pub(super) const PROPERTY_EXCEPTION: &str =
    class!("Domain\\Configuration\\Exception\\PropertyException");

pub(super) fn property_error(code: i64, message: impl Into<String>) -> Error {
    Error::new(PROPERTY_EXCEPTION, code, message)
}

/// The `TypeError` of PHP, `what` names the class below that of the extension and what it expects.
pub(super) fn type_error(what: &str, given: &Value) -> Error {
    let message = format!(class!("{}, {} given"), what, type_name(given));
    Error::new(typo3_php::Error::TYPE_ERROR, 0, message)
}

/// The signatures of a session of the form editor.
pub(super) struct Signatures {
    pub hashes: HashService,
    /// Without a token there is no valid signature.
    pub token: String,
}

impl Signatures {
    /// `HashService::hmac(serialize([...$content, $value]), $sessionToken)`.
    pub(super) fn sign(&self, content: &[Value], value: &Value) -> Result<String> {
        if self.token.is_empty() {
            return Err(Error::new(
                "LogicException",
                1704453167,
                "The TYPO3\\CMS\\Core\\Crypto\\HashService::hmac function requires a non-empty additional secret.",
            ));
        }
        let content: Array = content.iter().chain([value]).cloned().collect();
        let content = typo3_php::serialize::serialize(&content.into());
        let content = String::from_utf8(content)
            .map_err(|_| Error::unsupported("form definitions that are not UTF-8"))?;
        Ok(self.hashes.hmac(&content, &self.token, HashAlgo::Sha1))
    }

    /// `isPropertyValueEqualToHistoricalValue()`.
    pub(super) fn is_unchanged(
        &self,
        content: &[Value],
        value: &Value,
        signature: &Value,
    ) -> Result<bool> {
        let Value::Array(signature) = signature else {
            return Err(type_error(
                "Domain\\Configuration\\FormDefinitionValidationService::isPropertyValueEqualToHistoricalValue(): Argument #3 ($hmacData) must be of type array",
                signature,
            ));
        };
        let hash = isset(signature, "hmac").filter(|hash| hash.to_bool());
        let hash =
            hash.ok_or_else(|| property_error(1528538222, "Hmac must not be empty. #1528538222"))?;
        // A value that is null counts as missing, so its signature never matches
        let empty = Value::from("");
        let old = isset(signature, "value").unwrap_or(&empty);
        let expected = self.sign(content, old)?;
        let hash = hash.as_str().ok_or_else(|| {
            let message = format!(
                "hash_equals(): Argument #2 ($user_string) must be of type string, {} given",
                type_name(hash)
            );
            Error::new(typo3_php::Error::TYPE_ERROR, 0, message)
        })?;
        if !constant_time_eq(expected.as_bytes(), hash.as_bytes()) {
            return Err(property_error(
                1528538252,
                "Unauthorized modification of historical data. #1528538252",
            ));
        }
        let expected = self.sign(content, value)?;
        Ok(constant_time_eq(expected.as_bytes(), hash.as_bytes()))
    }
}

/// `buildHmacDataPath()`.
pub(super) fn signature_path(property: &str) -> String {
    match property.rsplit_once('.') {
        Some((parent, name)) => format!("{parent}._orig_{name}"),
        None => format!("_orig_{property}"),
    }
}

pub(super) struct Validator<'v> {
    pub setup: &'v EditorSetup<'v>,
    pub signatures: &'v Signatures,
}

/// The properties and values of an element, without signatures and the names given.
fn properties(element: &Array, without: &[&str]) -> Vec<(String, Value)> {
    let entries = flatten_plain(element);
    let entries = entries
        .iter()
        .map(|(path, value)| (key_string(path), value));
    let is_signature = |path: &str| path.starts_with("_orig_") || path.contains("._orig_");
    entries
        .filter(|(path, _)| !is_signature(path) && !without.contains(&path.as_str()))
        .map(|(path, value)| (path, value.clone()))
        .collect()
}

fn element_type(element: &Array) -> Result<String> {
    match isset(element, "type").unwrap_or(&Value::Null) {
        Value::String(text) => Ok(String::from_utf8_lossy(text).into_owned()),
        value => {
            let message = format!(
                class!(
                    "Domain\\Configuration\\FormDefinition\\Validators\\ValidationDto::getFormElementType(): Return value must be of type string, {} returned"
                ),
                type_name(value)
            );
            Err(Error::new(typo3_php::Error::TYPE_ERROR, 0, message))
        }
    }
}

impl Validator<'_> {
    /// `validateFormDefinitionProperties()`.
    pub(super) fn validate(&self, element: &Array) -> Result<()> {
        let collection = isset(element, "finishers").or_else(|| isset(element, "validators"));
        let element_type = element_type(element)?;
        let collection_name = match element_type.as_str() {
            "Form" => "finishers",
            _ => "validators",
        };
        let mut own = element.clone();
        for name in ["renderables", "finishers", "validators"] {
            own.remove(&name.into());
        }
        let subject = Subject {
            element_type,
            // An element without identifier can only have what the editor offers
            element: match isset(element, "identifier") {
                None => String::new(),
                Some(Value::String(text)) => String::from_utf8_lossy(text).into_owned(),
                Some(value) => {
                    return Err(type_error(
                        "Domain\\Configuration\\FormDefinition\\Validators\\ValidationDto::__construct(): Argument #3 ($formElementIdentifier) must be of type ?string",
                        value,
                    ));
                }
            },
            collection: None,
        };
        let is_creatable = self.setup.is_creatable_element(&subject);
        self.validate_properties(&own, &subject, is_creatable, &["type", "identifier"])?;
        for part in arrays(collection)? {
            let identifier = isset(part, "identifier").unwrap_or(&Value::Null);
            let Value::String(identifier) = identifier else {
                return Err(type_error(
                    "Domain\\Configuration\\FormDefinition\\Validators\\ValidationDto::withPropertyCollectionElementIdentifier(): Argument #1 ($propertyCollectionElementIdentifier) must be of type string",
                    identifier,
                ));
            };
            let identifier = String::from_utf8_lossy(identifier).into_owned();
            let subject = Subject {
                collection: Some((collection_name.into(), identifier)),
                ..subject.clone()
            };
            let is_creatable = is_creatable && self.setup.is_creatable_collection(&subject);
            self.validate_properties(part, &subject, is_creatable, &["identifier"])?;
        }
        for child in arrays(isset(element, "renderables"))? {
            self.validate(child)?;
        }
        Ok(())
    }

    /// What the editor can create has no signature for the names given.
    fn validate_properties(
        &self,
        element: &Array,
        subject: &Subject,
        is_creatable: bool,
        names: &[&str],
    ) -> Result<()> {
        if !is_creatable {
            for (path, value) in properties(element, &[]) {
                self.validate_signature(element, subject, &path, &value)?;
            }
            return Ok(());
        }
        for (path, value) in properties(element, names) {
            if self.setup.offers(subject, &path) {
                if self.setup.allows(subject, &path, &value)? == Some(false) {
                    self.validate_signature(element, subject, &path, &value)?;
                }
                continue;
            }
            let has_signature = value_at_path(element, &signature_path(&path)).is_some();
            match self.setup.is_default(subject, &path, &value)? {
                Some(result) if !has_signature => result
                    .or_else(|default| self.refuse_default(subject, &path, &value, &default))?,
                _ => self.validate_signature(element, subject, &path, &value)?,
            }
        }
        Ok(())
    }

    fn refuse_default(
        &self,
        subject: &Subject,
        path: &str,
        value: &Value,
        default: &Value,
    ) -> Result<()> {
        let code = match subject.collection {
            Some(_) => 1528591502,
            None => 1528588035,
        };
        let (value, default) = (value_to_string(value)?, value_to_string(default)?);
        Err(property_error(
            code,
            format!(
                "The value \"{value}\" of property \"{path}\" ({}) is not equal to the default value \"{default}\" #{code}",
                subject.description()
            ),
        ))
    }

    /// `validateFormElementPropertyValueByHmacData()` and the same for finishers and validators.
    fn validate_signature(
        &self,
        element: &Array,
        subject: &Subject,
        path: &str,
        value: &Value,
    ) -> Result<()> {
        let (missing, changed) = match subject.collection {
            Some(_) => (1528591585, 1528591586),
            None => (1528588037, 1528588036),
        };
        let Some(signature) = value_at_path(element, &signature_path(path)) else {
            return Err(property_error(
                missing,
                format!(
                    "No hmac found for property \"{path}\" ({}) #{missing}",
                    subject.description()
                ),
            ));
        };
        let content = subject.signed_content(path);
        if self.signatures.is_unchanged(&content, value, signature)? {
            return Ok(());
        }
        let old = as_array(signature).and_then(|data| isset(data, "value"));
        let old = old.map(value_to_string).transpose()?.unwrap_or_default();
        Err(property_error(
            changed,
            format!(
                "The value \"{}\" of property \"{path}\" ({}) is not equal to the historical value \"{old}\" #{changed}",
                value_to_string(value)?,
                subject.description()
            ),
        ))
    }
}

impl Subject {
    fn description(&self) -> String {
        match &self.collection {
            Some((name, identifier)) => format!(
                "form element \"{}\" / \"{name}.{identifier}\"",
                self.element
            ),
            None => format!("form element \"{}\"", self.element),
        }
    }

    /// What a signature covers besides the value.
    pub(super) fn signed_content(&self, path: &str) -> Vec<Value> {
        let mut content = vec![Value::from(self.element.as_str())];
        if let Some((name, identifier)) = &self.collection {
            content.extend([name.as_str().into(), identifier.as_str().into()]);
        }
        content.push(path.into());
        content
    }
}

/// The entries of a list of elements, finishers or validators.
fn arrays(list: Option<&Value>) -> Result<Vec<&Array>> {
    let entries = match list {
        None => return Ok(Vec::new()),
        Some(Value::Array(list)) => list.values(),
        // foreach only warns
        Some(_) => return Ok(Vec::new()),
    };
    let entries = entries.map(|entry| match entry {
        Value::Array(entry) => Ok(entry),
        entry => Err(type_error(
            "Domain\\Configuration\\FormDefinitionValidationService::validateFormDefinitionProperties(): Argument #1 ($currentFormElement) must be of type array",
            entry,
        )),
    });
    entries.collect()
}
