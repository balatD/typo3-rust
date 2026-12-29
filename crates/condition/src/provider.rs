//! What extensions add to conditions (`Configuration/ExpressionLanguage.php`).

use std::rc::Rc;

use typo3_core::event::{CoreEvent, EventError, Events};
use typo3_expression_language::ExpressionFunction;
use typo3_php::{Array, Value};
use typo3_site::Site;

use crate::Exception;
use crate::exception::throw;

/// `SiteFinder::getSiteByPageId()`, `None` without a site.
pub type SiteOfPage = Rc<dyn Fn(i64) -> Option<Rc<Site>>>;

/// A class that extends `AbstractProvider`, for one of the contexts it is registered for, such as
/// "typoscript".
#[derive(Clone)]
pub struct ConditionProvider {
    pub(crate) context: String,
    pub(crate) functions: Vec<ExpressionFunction>,
    pub(crate) variables: Array,
}

impl ConditionProvider {
    pub fn new(context: &str) -> Self {
        Self {
            context: context.to_string(),
            functions: Vec::new(),
            variables: Array::new(),
        }
    }

    /// A function, which gets the variables of the condition and its arguments. Its errors are those the
    /// original reports for the condition.
    pub fn function(
        mut self,
        name: &str,
        evaluate: impl Fn(&Array, Vec<Value>) -> Result<Value, Exception> + 'static,
    ) -> Self {
        let evaluate = move |variables: &Array, arguments: Vec<Value>| {
            evaluate(variables, arguments)
                .map_err(|error| throw(&error.class, error.code, error.message))
        };
        self.functions.push(ExpressionFunction::new(name, evaluate));
        self
    }

    pub fn variable(mut self, name: &str, value: Value) -> Self {
        self.variables.insert(name, value);
        self
    }
}

/// Asks the extensions for their providers.
pub struct ConditionProviders {
    pub site_of_page: SiteOfPage,
    pub providers: Vec<ConditionProvider>,
}

impl CoreEvent for ConditionProviders {
    /// The original reads the files of the packages instead.
    const CLASS: &'static str = "typo3-rust\\ConditionProviders";
}

/// The providers of all extensions with Rust code, in the order of the extensions.
pub(crate) fn of_extensions(
    events: &Events,
    site_of_page: SiteOfPage,
) -> Result<Vec<ConditionProvider>, EventError> {
    let event = events.dispatch(|| ConditionProviders {
        site_of_page,
        providers: Vec::new(),
    })?;
    Ok(event.map_or_else(Vec::new, |event| event.providers))
}
