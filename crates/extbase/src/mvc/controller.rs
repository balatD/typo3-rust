//! `Mvc\Controller\ActionController`. Its request handling is not ported yet.

use std::rc::Rc;

use indexmap::IndexMap;
use typo3_php::{Array, Value};

use super::{Request, Response};
use crate::domain_object::DomainObject;
use crate::property::PropertyMappingConfiguration;
use crate::reflection::ClassSchema;
use crate::{Error, Extbase, Result};

/// A controller of an extension. It has no state between requests; what the PHP class keeps in
/// properties comes with the [`ActionContext`].
pub trait Controller {
    /// `ClassSchema::controller()` with the actions as methods named "…Action".
    fn schema(&self) -> ClassSchema;

    /// `initializeAction()` and `initialize<Name>Action()`: runs before the arguments are
    /// converted and may change their property mapping configuration.
    fn initialize_action(&self, method: &str, context: &mut ActionContext) -> Result<()> {
        let _ = (method, context);
        Ok(())
    }

    /// `initializeView()`.
    fn initialize_view(&self, method: &str, context: &mut ActionContext) -> Result<()> {
        let _ = (method, context);
        Ok(())
    }

    /// The callback of `#[Authorize]` that is a method of the controller.
    fn authorize(
        &self,
        callback: &str,
        context: &ActionContext,
        arguments: &ActionArguments,
    ) -> Result<bool> {
        let _ = (context, arguments);
        Err(Error::unsupported(format!(
            "the authorization callback {}::{callback}()",
            self.schema().class_name()
        )))
    }

    /// Runs the action `method`, e.g. "listAction". The arguments are converted and validated.
    /// Unknown methods have to answer [`ActionContext::unknown_action`].
    fn call_action(
        &self,
        method: &str,
        context: &mut ActionContext,
        arguments: &ActionArguments,
    ) -> Result<Response>;
}

/// `Mvc\Controller\Argument` before its value is mapped.
#[derive(Clone)]
pub struct Argument {
    pub name: String,
    pub data_type: String,
    pub required: bool,
    pub default_value: Value,
    pub property_mapping_configuration: PropertyMappingConfiguration,
}

/// The converted arguments of an action, by parameter name.
#[derive(Clone, Default)]
pub struct ActionArguments(pub IndexMap<String, Value>);

impl ActionArguments {
    /// The value of a parameter, null if there is none.
    pub fn value(&self, name: &str) -> Value {
        self.0.get(name).cloned().unwrap_or(Value::Null)
    }

    /// The domain object of a parameter, `None` for null.
    pub fn object(&self, name: &str) -> Option<Rc<DomainObject>> {
        DomainObject::from_value(self.0.get(name)?)
    }

    /// The domain object of a parameter that does not allow null.
    pub fn required_object(&self, name: &str) -> Result<Rc<DomainObject>> {
        self.object(name).ok_or_else(|| {
            Error::new(
                typo3_php::Error::TYPE_ERROR,
                0,
                format!("Argument ${name} must be a domain object"),
            )
        })
    }
}

/// `$this` of a running action.
pub struct ActionContext {
    pub extbase: Rc<Extbase>,
    pub request: Request,
    /// `$this->settings`.
    pub settings: Array,
    /// `$this->arguments`.
    pub arguments: IndexMap<String, Argument>,
}

fn unsupported<T>(method: &str) -> Result<T> {
    Err(Error::unsupported(format!(
        "Extbase action controllers: {method}()"
    )))
}

impl ActionContext {
    /// The error of an action without Rust implementation.
    pub fn unknown_action<T>(&self, method: &str) -> Result<T> {
        Err(Error::unsupported(format!(
            "{}::{method}() without Rust implementation",
            self.request.controller_class
        )))
    }

    /// `$this->view->assign()`.
    pub fn assign(&mut self, name: &str, value: impl Into<Value>) -> Result<()> {
        let _ = (name, value.into());
        unsupported("assign")
    }

    /// `htmlResponse()`: the given content or the rendered view.
    pub fn html_response(&mut self, html: Option<&str>) -> Result<Response> {
        let _ = html;
        unsupported("htmlResponse")
    }

    /// `jsonResponse()`.
    pub fn json_response(&mut self, json: Option<&str>) -> Result<Response> {
        let _ = json;
        unsupported("jsonResponse")
    }

    /// `redirect()`; without controller and extension to those of the current request.
    pub fn redirect(
        &mut self,
        action: &str,
        controller: Option<&str>,
        extension: Option<&str>,
        arguments: &Array,
    ) -> Result<Response> {
        let _ = (action, controller, extension, arguments);
        unsupported("redirect")
    }

    /// `redirectToUri()`.
    pub fn redirect_to_uri(&mut self, uri: &str) -> Result<Response> {
        let _ = uri;
        unsupported("redirectToUri")
    }

    /// `addFlashMessage()` with a severity of `ContextualFeedbackSeverity`.
    pub fn add_flash_message(&mut self, body: &str, title: &str, severity: i64) -> Result<()> {
        let _ = (body, title, severity);
        unsupported("addFlashMessage")
    }
}
