//! `ConstraintDecoratingValidator`: constraints of symfony/validator as validators. The
//! constraints themselves belong to the extension that uses them.

use std::rc::Rc;

use sha2::{Digest, Sha256};
use typo3_php::{Array, Value};

use super::Validator;
use crate::error::{ErrorResult, Message};
use crate::{Extbase, Result, translation};

/// `ConstraintViolationInterface`.
pub struct Violation {
    /// `getMessageTemplate()`, with placeholders like "{{ value }}".
    pub message_template: String,
    /// `getParameters()`: the placeholders with their values.
    pub parameters: Vec<(String, Value)>,
    /// `getCode()`, the UUID of the error.
    pub code: Option<String>,
}

/// `Symfony\Component\Validator\Constraint` with its validator.
pub trait Constraint {
    fn validate(&self, value: &Value) -> Result<Vec<Violation>>;
}

pub(super) struct ConstraintDecoratingValidator(pub Rc<dyn Constraint>);

/// `convertConstraintViolationCode()`.
fn numeric_code(code: Option<&str>) -> i64 {
    match code {
        None | Some("") => 0,
        Some(code) => {
            let hash = Sha256::digest(code.as_bytes());
            hash[..4]
                .iter()
                .fold(0, |code, byte| code << 8 | i64::from(*byte))
        }
    }
}

/// `convertConstraintViolationMessageTemplate()`: "{{ value }}" to "%1$s"; like `strtr()` the
/// longest placeholder wins.
fn numbered_placeholders(violation: &Violation) -> String {
    let template = &violation.message_template;
    let mut out = String::new();
    let mut rest = template.as_str();
    while let Some(first) = rest.chars().next() {
        let found = violation
            .parameters
            .iter()
            .enumerate()
            .filter(|(_, (name, _))| !name.is_empty() && rest.starts_with(name.as_str()))
            .max_by_key(|(_, (name, _))| name.len());
        match found {
            Some((index, (name, _))) => {
                out.push_str(&format!("%{}$s", index + 1));
                rest = &rest[name.len()..];
            }
            None => {
                out.push(first);
                rest = &rest[first.len_utf8()..];
            }
        }
    }
    out
}

impl Validator for ConstraintDecoratingValidator {
    fn validate(&self, value: &Value, _: &Array, extbase: &Extbase) -> Result<Rc<ErrorResult>> {
        let result = ErrorResult::new();
        for violation in self.0.validate(value)? {
            let arguments: Array = violation
                .parameters
                .iter()
                .map(|(_, value)| value.clone())
                .collect();
            let message = translation::translate_error_message(
                extbase,
                &numbered_placeholders(&violation),
                "",
                &arguments,
            )?;
            result.add_error(
                Message::error(message, numeric_code(violation.code.as_deref()))
                    .with_arguments(arguments),
            );
        }
        Ok(result)
    }
}
