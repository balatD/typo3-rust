//! `Mvc\Request` with `ExtbaseRequestParameters`.

use std::rc::Rc;

use typo3_php::Array;

use crate::error::ErrorResult;

/// The Extbase part of a request. Its arguments are raw input: controllers get the converted
/// ones.
#[derive(Clone, Default)]
pub struct Request {
    pub plugin_name: String,
    /// In upper camel case, e.g. "BlogExample".
    pub extension_name: String,
    pub controller_class: String,
    /// The alias, e.g. "Blog".
    pub controller_name: String,
    /// Without the "Action" suffix.
    pub action_name: String,
    pub arguments: Array,
    pub format: String,
    /// The request whose arguments did not validate, after a forward to the referring action.
    pub original_request: Option<Rc<Request>>,
    pub original_request_mapping_results: Option<Rc<ErrorResult>>,
}
