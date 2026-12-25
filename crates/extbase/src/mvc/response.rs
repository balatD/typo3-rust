//! The response of an action, also `Http\ForwardResponse`.

use std::rc::Rc;

use typo3_fluid_typo3::messaging::FlashMessage;
use typo3_php::Array;

use super::ModuleView;
use crate::error::ErrorResult;

#[derive(Clone)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// Set for a `ForwardResponse`: the dispatcher runs this action next.
    pub forward: Option<Forward>,
    /// Set by [`super::ActionContext::module_response`]: the host renders the body.
    pub module: Option<ModuleView>,
}

impl Response {
    /// A response with a content type.
    pub fn new(content_type: &str, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status: 200,
            headers: vec![("Content-Type".into(), content_type.into())],
            body: body.into(),
            forward: None,
            module: None,
        }
    }

    pub(super) fn of_module(view: ModuleView) -> Self {
        Self {
            module: Some(view),
            ..Self::new("text/html; charset=utf-8", Vec::new())
        }
    }

    /// `new ForwardResponse()`.
    pub fn forward(forward: Forward) -> Self {
        Self {
            status: 204,
            headers: Vec::new(),
            body: Vec::new(),
            forward: Some(forward),
            module: None,
        }
    }

    /// `withStatus()`.
    pub fn with_status(mut self, status: u16) -> Self {
        self.status = status;
        self
    }

    /// `withHeader()`.
    pub fn with_header(mut self, name: &str, value: &str) -> Self {
        self.headers.retain(|(n, _)| !n.eq_ignore_ascii_case(name));
        self.headers.push((name.to_owned(), value.to_owned()));
        self
    }
}

/// The target of a forward; `None` keeps what the current request has.
#[derive(Clone, Default)]
pub struct Forward {
    pub action_name: String,
    pub controller_name: Option<String>,
    pub extension_name: Option<String>,
    pub arguments: Option<Array>,
    pub arguments_validation_result: Option<Rc<ErrorResult>>,
    pub flash_messages: Vec<FlashMessage>,
}

impl Forward {
    /// A forward to an action of the same controller.
    pub fn to(action_name: &str) -> Self {
        Self {
            action_name: action_name.to_owned(),
            ..Self::default()
        }
    }
}
