//! `TYPO3\CMS\Extbase\Validation`: `ValidatorResolver` and the validators of `Validator\`
//! (conjunctions, `GenericObjectValidator`, `CollectionValidator`, the simple ones). Not ported
//! yet.

use std::rc::{Rc, Weak};

use typo3_php::{Array, Value};

use crate::error::ErrorResult;
use crate::{Error, Extbase, Result};

/// `ValidatorInterface`. Validators have no state: the options come with each call.
pub trait Validator {
    /// `validate()` after `setOptions()`.
    fn validate(
        &self,
        value: &Value,
        options: &Array,
        extbase: &Extbase,
    ) -> Result<Rc<ErrorResult>>;
}

/// A validator with its options, as `createValidator()` returns it.
#[derive(Clone)]
pub struct ConfiguredValidator {
    pub validator: Rc<dyn Validator>,
    pub options: Array,
}

/// `ConjunctionValidator`: all validators have to accept a value.
#[derive(Clone, Default)]
pub struct ConjunctionValidator {
    pub validators: Vec<ConfiguredValidator>,
}

impl ConjunctionValidator {
    /// `validate()`: the merged results.
    pub fn validate(&self, value: &Value, extbase: &Extbase) -> Result<Rc<ErrorResult>> {
        let _ = (value, extbase);
        Err(Error::unsupported("the Extbase validation"))
    }
}

/// Creates validators by name and the base validators of model classes.
pub struct ValidatorResolver {
    #[allow(dead_code)]
    extbase: Weak<Extbase>,
}

impl ValidatorResolver {
    pub(crate) fn new(extbase: Weak<Extbase>) -> Self {
        Self { extbase }
    }

    /// `createValidator()` by class name: Extbase's own validators or one of an extension.
    pub fn create_validator(&self, class: &str, options: &Array) -> Result<ConfiguredValidator> {
        let _ = options;
        Err(Error::unsupported(format!("the validator {class}")))
    }

    /// `getBaseValidatorConjunction()`: what `#[Validate]` of the properties of a class and its
    /// domain validator demand; empty for simple types.
    pub fn get_base_validator_conjunction(&self, target: &str) -> Result<ConjunctionValidator> {
        Err(Error::unsupported(format!(
            "the base validators of {target}"
        )))
    }
}
