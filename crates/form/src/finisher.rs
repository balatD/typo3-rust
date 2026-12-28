//! `Domain\Finishers`: what happens with the values of a submitted form.

mod confirmation;
mod email;
mod flash_message;
mod options;
mod redirect;
mod save_to_database;
mod variables;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use typo3_extbase::{Error, Extbase, Result};
use typo3_fluid::TemplateView;
use typo3_fluid_typo3::context::TemplatePathsArray;
use typo3_fluid_typo3::php::{php_empty, value_to_string};
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Value};

use crate::array::isset;
use crate::class;
use crate::model::Renderable;
use crate::renderer;
use crate::runtime::FormRuntime;

pub use variables::FinisherVariables;

const EXCEPTION: &str = class!("Domain\\Finishers\\Exception\\FinisherException");

/// A finisher. An extension registers its own with [`Classes`](crate::model::Classes).
pub trait Finisher {
    /// `$defaultOptions`.
    fn default_options(&self) -> Array {
        Array::new()
    }

    /// `executeInternal()`: the output, if there is any. After a `FinisherException` the visitor
    /// sees an error message and no further finisher runs.
    fn execute(&self, finisher: &Execution) -> Result<Option<String>>;
}

/// The error a finisher ends with.
pub fn finisher_exception(code: i64, message: impl Into<String>) -> Error {
    Error::new(EXCEPTION, code, message)
}

/// The finishers of the form framework by class name.
pub(crate) fn all() -> Vec<(String, Rc<dyn Finisher>)> {
    let finishers: [(&str, Rc<dyn Finisher>); 7] = [
        (
            class!("Domain\\Finishers\\ClosureFinisher"),
            Rc::new(Closure),
        ),
        (
            class!("Domain\\Finishers\\ConfirmationFinisher"),
            Rc::new(confirmation::Confirmation),
        ),
        (
            class!("Domain\\Finishers\\DeleteUploadsFinisher"),
            Rc::new(DeleteUploads),
        ),
        (
            class!("Domain\\Finishers\\EmailFinisher"),
            Rc::new(email::Email),
        ),
        (
            class!("Domain\\Finishers\\FlashMessageFinisher"),
            Rc::new(flash_message::FlashMessage),
        ),
        (
            class!("Domain\\Finishers\\RedirectFinisher"),
            Rc::new(redirect::Redirect),
        ),
        (
            class!("Domain\\Finishers\\SaveToDatabaseFinisher"),
            Rc::new(save_to_database::SaveToDatabase),
        ),
    ];
    let finishers = finishers.into_iter();
    finishers
        .map(|(class, finisher)| (class.to_owned(), finisher))
        .collect()
}

/// `ClosureFinisher`: a function in PHP, which only code can set as option.
struct Closure;

impl Finisher for Closure {
    fn execute(&self, finisher: &Execution) -> Result<Option<String>> {
        match finisher.option("closure")? {
            Value::Null => Ok(None),
            closure => Err(finisher_exception(
                1332155239,
                format!(
                    "The option \"closure\" must be of type Closure, \"{}\" given.",
                    crate::validation::gettype(&closure)
                ),
            )),
        }
    }
}

/// `DeleteUploadsFinisher`.
struct DeleteUploads;

impl Finisher for DeleteUploads {
    fn execute(&self, finisher: &Execution) -> Result<Option<String>> {
        crate::upload::delete_uploads(finisher.runtime())?;
        Ok(None)
    }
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
    /// `getFinisherVariableProvider()`: what finishers leave for those after them.
    pub variables: Rc<FinisherVariables>,
    is_cancelled: Cell<bool>,
}

impl FinisherContext {
    pub(crate) fn new(runtime: Rc<FormRuntime>) -> Self {
        Self {
            runtime,
            variables: Rc::default(),
            is_cancelled: Cell::new(false),
        }
    }

    /// `cancel()`: no finisher runs after this one.
    pub fn cancel(&self) {
        self.is_cancelled.set(true);
    }

    /// `invokeFinishers()`.
    pub(crate) fn run_all(&self) -> Result<String> {
        let mut output = String::new();
        for finisher in self.runtime.form().finishers() {
            self.runtime.set_current_finisher(&finisher);
            self.runtime.process_variants()?;
            let execution = Execution {
                context: self,
                identifier: finisher.identifier.clone(),
                class: finisher.class.clone(),
                options: RefCell::new(finisher.options.borrow().clone()),
            };
            let own = execution.run()?.unwrap_or_default();
            if !php_empty(&own) {
                output += &own;
            }
            if self.is_cancelled.get() {
                break;
            }
        }
        Ok(output)
    }
}

/// `$this` of a running finisher.
pub struct Execution<'a> {
    pub context: &'a FinisherContext,
    pub identifier: String,
    class: Rc<dyn Finisher>,
    pub options: RefCell<Array>,
}

/// An array among the options, empty for anything else.
fn array_option(options: &Array, name: &str) -> Array {
    options.array_at(&[name]).cloned().unwrap_or_default()
}

fn paths(options: &Array) -> Result<TemplatePathsArray> {
    let paths = |name: &str| renderer::paths(&array_option(options, name));
    Ok(TemplatePathsArray {
        template_root_paths: paths("templateRootPaths")?,
        layout_root_paths: paths("layoutRootPaths")?,
        partial_root_paths: paths("partialRootPaths")?,
    })
}

impl Execution<'_> {
    pub fn runtime(&self) -> &Rc<FormRuntime> {
        &self.context.runtime
    }

    pub fn extbase(&self) -> &Rc<Extbase> {
        self.runtime().extbase()
    }

    /// A view with the template paths of the options, where they are arrays.
    fn view(&self, options: &Array) -> Result<TemplateView> {
        renderer::view(self.runtime(), &paths(options)?)
    }

    /// `isEnabled()`.
    fn is_enabled(&self) -> Result<bool> {
        let options = self.options.borrow().clone();
        let options = options.array_at(&["renderingOptions"]);
        match options.and_then(|options| isset(options, "enabled")) {
            None => Ok(true),
            Some(_) => Ok(self.option("renderingOptions.enabled")?.to_bool()),
        }
    }

    /// `execute()`.
    fn run(&self) -> Result<Option<String>> {
        if !self.is_enabled()? {
            return Ok(None);
        }
        match self.class.execute(self) {
            Err(Error::Exception(exception)) if exception.class == EXCEPTION => {
                self.context.cancel();
                self.error_message().map(Some)
            }
            result => result,
        }
    }

    /// What the visitor sees of a `FinisherException`: nothing of its message.
    fn error_message(&self) -> Result<String> {
        let mut message = self.option("errorMessage")?;
        if !message.to_bool() {
            let label = "EXT:form/Resources/Private/Language/locallang.xlf:form.finisher.error";
            let label = crate::translation_frontend::translate(self.extbase(), label, None, None)?;
            message = label.map_or(Value::Null, Value::from);
        }
        let view = self.view(&self.runtime().form().rendering_options())?;
        view.assign("message", message)?;
        Ok(value_to_string(&view.render(Some("Finishers/Error"))?)?)
    }

    /// The form element a placeholder means.
    fn element_of(&self, property: &str) -> Option<Rc<Renderable>> {
        let identifier = match property.contains('.') {
            false => property,
            true => property
                .strip_prefix("formState.formValues.")
                .or_else(|| property.strip_prefix("formValues."))?,
        };
        self.runtime().form().element(identifier)
    }
}
