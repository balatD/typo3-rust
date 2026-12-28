//! `FinisherVariableProvider`.

use std::cell::RefCell;

use typo3_extbase::Result;
use typo3_fluid_typo3::php::value_to_string;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Object, Value};

use crate::array::set_value_by_path;
use crate::class;

/// Values by the identifier of the finisher they come from.
#[derive(Default)]
pub struct FinisherVariables(RefCell<Array>);

impl FinisherVariables {
    /// `add()`; `key` is a path.
    pub fn add(&self, finisher: &str, key: &str, value: Value) -> Result<()> {
        let mut variables = self.0.borrow_mut();
        let mut own = variables.array_at(&[finisher]).cloned().unwrap_or_default();
        set_value_by_path(&mut own, key, value)?;
        variables.insert(finisher, own);
        Ok(())
    }

    fn get(&self, finisher: &Value) -> Option<Value> {
        let finisher = value_to_string(finisher).ok()?;
        let variables = self.0.borrow();
        variables
            .at(&[&finisher])
            .filter(|value| !value.is_null())
            .cloned()
    }
}

impl Object for FinisherVariables {
    fn class_name(&self) -> &str {
        class!("Domain\\Finishers\\FinisherVariableProvider")
    }

    fn is_array_access(&self) -> bool {
        true
    }

    fn offset_exists(&self, offset: &Value) -> bool {
        self.get(offset).is_some()
    }

    fn offset_get(&self, offset: &Value) -> Result<Value, typo3_php::Error> {
        Ok(self.get(offset).unwrap_or(Value::Null))
    }
}
