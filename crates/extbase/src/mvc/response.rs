//! The response of an action, also `Http\ForwardResponse`.

use std::rc::Rc;

use typo3_php::Array;

use crate::error::ErrorResult;

#[derive(Clone)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// Set for a `ForwardResponse`: the dispatcher runs this action next.
    pub forward: Option<Forward>,
}

/// The target of a forward; `None` keeps what the current request has.
#[derive(Clone, Default)]
pub struct Forward {
    pub action_name: String,
    pub controller_name: Option<String>,
    pub extension_name: Option<String>,
    pub arguments: Option<Array>,
    pub arguments_validation_result: Option<Rc<ErrorResult>>,
}
