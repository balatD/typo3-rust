//! `Mvc\Request` with `ExtbaseRequestParameters`.

use std::rc::Rc;

use indexmap::IndexMap;
use typo3_fluid_typo3::messaging::FlashMessage;
use typo3_php::{Array, Key, Value};

use super::Forward;
use crate::error::ErrorResult;
use crate::{Error, Result};

const RESERVED_NAMES: [&str; 5] = [
    "@extension",
    "@subpackage",
    "@controller",
    "@action",
    "@format",
];

/// The Extbase part of a request. Its arguments are raw input: controllers get the converted
/// ones.
#[derive(Clone)]
pub struct Request {
    pub plugin_name: String,
    /// In upper camel case, e.g. "BlogExample".
    pub extension_name: String,
    pub controller_class: String,
    /// The alias, e.g. "Blog".
    pub controller_name: String,
    /// The controller classes of the plugin by alias.
    pub controller_aliases: IndexMap<String, String>,
    /// Without the "Action" suffix.
    pub action_name: String,
    pub arguments: Array,
    /// Arguments of the framework like `__referrer`, whose names start with "__".
    pub internal_arguments: Array,
    /// The uploaded files by argument.
    pub uploaded_files: Array,
    pub format: String,
    /// The request whose arguments did not validate, after a forward to the referring action.
    pub original_request: Option<Rc<Request>>,
    pub original_request_mapping_results: Option<Rc<ErrorResult>>,
    pub original_flash_messages: Vec<FlashMessage>,
}

impl Default for Request {
    fn default() -> Self {
        Self {
            plugin_name: String::new(),
            extension_name: String::new(),
            controller_class: String::new(),
            controller_name: "Standard".into(),
            controller_aliases: IndexMap::new(),
            action_name: "index".into(),
            arguments: Array::new(),
            internal_arguments: Array::new(),
            uploaded_files: Array::new(),
            format: "html".into(),
            original_request: None,
            original_request_mapping_results: None,
            original_flash_messages: Vec::new(),
        }
    }
}

impl Request {
    /// `getControllerExtensionKey()`.
    pub fn extension_key(&self) -> String {
        typo3_fluid_typo3::php::camel_case_to_lower_case_underscored(&self.extension_name)
    }

    /// `setControllerName()`: also selects the class.
    pub fn set_controller_name(&mut self, name: &str) {
        self.controller_name = name.to_owned();
        self.controller_class = self
            .controller_aliases
            .get(name)
            .cloned()
            .unwrap_or_default();
    }

    /// `setArgument()`.
    pub fn set_argument(&mut self, name: &Key, value: Value) -> Result<()> {
        let Key::String(bytes) = name else {
            return Err(Error::new(
                typo3_php::Error::TYPE_ERROR,
                0,
                "TYPO3\\CMS\\Extbase\\Mvc\\ExtbaseRequestParameters::setArgument(): Argument #1 ($argumentName) must be of type string, int given",
            ));
        };
        if bytes.is_empty() {
            return Err(invalid_argument_name(1210858767));
        }
        if bytes.starts_with(b"__") {
            self.internal_arguments.insert(name.clone(), value);
        } else if !RESERVED_NAMES.iter().any(|n| n.as_bytes() == &**bytes) {
            self.arguments.insert(name.clone(), value);
        }
        Ok(())
    }

    /// `setArguments()`: internal arguments stay.
    pub fn set_arguments(&mut self, arguments: &Array) -> Result<()> {
        self.arguments = Array::new();
        for (name, value) in arguments.iter() {
            self.set_argument(name, value.clone())?;
        }
        Ok(())
    }

    /// The value of an argument, `None` if it is missing or null.
    pub fn argument(&self, name: &str) -> Option<&Value> {
        self.arguments
            .get(&name.into())
            .filter(|value| !value.is_null())
    }

    /// `getInternalArgument()`.
    pub fn internal_argument(&self, name: &str) -> Option<&Value> {
        self.internal_arguments
            .get(&name.into())
            .filter(|value| !value.is_null())
    }

    /// `Dispatcher::buildRequestFromCurrentRequestAndForwardResponse()`.
    pub fn forwarded(&self, forward: &Forward) -> Result<Self> {
        let mut request = self.clone();
        request.action_name = forward.action_name.clone();
        if let Some(name) = &forward.controller_name {
            request.set_controller_name(name);
        }
        if let Some(name) = &forward.extension_name {
            request.extension_name = name.clone();
        }
        if let Some(arguments) = &forward.arguments {
            request.set_arguments(arguments)?;
        }
        request.original_request = Some(Rc::new(self.clone()));
        request.original_request_mapping_results = Some(
            forward
                .arguments_validation_result
                .clone()
                .unwrap_or_else(ErrorResult::new),
        );
        request.original_flash_messages = forward.flash_messages.clone();
        Ok(request)
    }
}

pub(super) fn invalid_argument_name(code: i64) -> Error {
    Error::new(
        "TYPO3\\CMS\\Extbase\\Mvc\\Exception\\InvalidArgumentNameException",
        code,
        "Invalid argument name.",
    )
}
