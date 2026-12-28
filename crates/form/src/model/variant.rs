//! `RenderableVariant`: options that apply when a condition matches.

use std::cell::Cell;

use typo3_extbase::Result;
use typo3_php::{Array, Value};

use super::{identifier_not_valid, string};
use crate::array::isset;
use crate::class;

pub struct Variant {
    pub identifier: String,
    pub condition: String,
    /// What `setOptions()` gets when the variant applies.
    pub options: Array,
    pub applied: Cell<bool>,
}

impl Variant {
    /// `createVariant()`.
    pub(super) fn new(configuration: &Array) -> Result<Self> {
        let method = class!("Domain\\Model\\Renderable\\RenderableVariant::__construct()");
        let identifier = match isset(configuration, "identifier") {
            Some(identifier) => string(identifier, method, 1, "identifier")?,
            None => String::new(),
        };
        if identifier.is_empty() {
            return Err(identifier_not_valid(
                1519998923,
                "The given variant identifier was empty.",
            ));
        }
        let condition = isset(configuration, "condition").and_then(Value::as_str);
        let condition = condition.unwrap_or_default().to_owned();
        let mut options = configuration.clone();
        for name in ["condition", "identifier", "variants"] {
            options.remove(&name.into());
        }
        Ok(Self {
            identifier,
            condition,
            options,
            applied: Cell::new(false),
        })
    }
}
