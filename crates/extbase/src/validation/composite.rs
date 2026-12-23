//! `ConjunctionValidator` and `DisjunctionValidator`.

use std::rc::Rc;

use typo3_php::{Array, Value};

use super::{ConfiguredValidator, Validator, complete_options};
use crate::error::ErrorResult;
use crate::{Extbase, Result};

/// `offsetSet()` of an object storage: a validator is added once.
fn add(validators: &mut Vec<ConfiguredValidator>, validator: ConfiguredValidator) {
    let known = validators
        .iter()
        .any(|known| Rc::ptr_eq(&known.validator, &validator.validator));
    if !known {
        validators.push(validator);
    }
}

/// All validators have to accept a value.
#[derive(Clone, Default)]
pub struct ConjunctionValidator {
    pub validators: Vec<ConfiguredValidator>,
}

impl ConjunctionValidator {
    /// `addValidator()`.
    pub fn add_validator(&mut self, validator: ConfiguredValidator) {
        add(&mut self.validators, validator);
    }

    /// `validate()`: the merged results.
    pub fn validate(&self, value: &Value, extbase: &Extbase) -> Result<Rc<ErrorResult>> {
        let result = ErrorResult::new();
        for validator in &self.validators {
            result.merge(&*validator.validate(value, extbase)?);
        }
        Ok(result)
    }
}

/// One of the validators has to accept a value.
#[derive(Clone, Default)]
pub struct DisjunctionValidator {
    pub validators: Vec<ConfiguredValidator>,
}

impl DisjunctionValidator {
    /// `addValidator()`.
    pub fn add_validator(&mut self, validator: ConfiguredValidator) {
        add(&mut self.validators, validator);
    }

    /// `validate()`: the merged errors if no validator accepts the value.
    pub fn validate(&self, value: &Value, extbase: &Extbase) -> Result<Rc<ErrorResult>> {
        let mut result: Option<Rc<ErrorResult>> = None;
        for validator in &self.validators {
            let current = validator.validate(value, extbase)?;
            let has_errors = current.has_errors();
            match &result {
                None => result = Some(current),
                Some(result) if has_errors => result.merge(&current),
                Some(result) => result.clear(),
            }
            if !has_errors {
                break;
            }
        }
        Ok(result.unwrap_or_else(ErrorResult::new))
    }
}

macro_rules! composite {
    ($class:ident) => {
        impl Validator for $class {
            fn set_options(&self, options: &Array) -> Result<Array> {
                complete_options(options, Vec::new(), [1339079804, 1339163922])
            }

            fn validate(
                &self,
                value: &Value,
                _: &Array,
                extbase: &Extbase,
            ) -> Result<Rc<ErrorResult>> {
                $class::validate(self, value, extbase)
            }

            fn is_object_validator(&self) -> bool {
                true
            }
        }
    };
}

composite!(ConjunctionValidator);
composite!(DisjunctionValidator);
