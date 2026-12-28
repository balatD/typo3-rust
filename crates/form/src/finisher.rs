//! `Domain\Finishers`: what happens with the values of a submitted form.

use std::cell::RefCell;
use std::rc::Rc;

use typo3_extbase::{Error, Result};
use typo3_php::Array;

use crate::runtime::FormRuntime;

/// A finisher. An extension registers its own with [`Classes`](crate::model::Classes).
pub trait Finisher {
    /// `$defaultOptions`.
    fn default_options(&self) -> Array {
        Array::new()
    }

    /// `executeInternal()`: the output, if there is any.
    fn execute(&self, finisher: &Execution) -> Result<Option<String>>;
}

/// The finishers of the form framework by class name.
pub(crate) fn all() -> Vec<(String, Rc<dyn Finisher>)> {
    Vec::new()
}

/// A finisher of a form with its options.
pub struct ConfiguredFinisher {
    pub identifier: String,
    pub options: RefCell<Array>,
    pub class: Rc<dyn Finisher>,
}

impl ConfiguredFinisher {
    pub(crate) fn new(identifier: &str, options: Array, class: Rc<dyn Finisher>) -> Self {
        Self {
            identifier: identifier.to_owned(),
            options: RefCell::new(options),
            class,
        }
    }
}

/// `FinisherContext`: shared by the finishers of a submission.
pub struct FinisherContext {
    pub runtime: Rc<FormRuntime>,
}

/// `$this` of a running finisher.
pub struct Execution<'a> {
    pub context: &'a FinisherContext,
    pub finisher: &'a ConfiguredFinisher,
}

impl FinisherContext {
    /// `invokeFinishers()`.
    pub(crate) fn run_all(&self) -> Result<String> {
        if self.runtime.form().finishers().is_empty() {
            return Ok(String::new());
        }
        Err(Error::unsupported("the finishers of a form"))
    }
}
