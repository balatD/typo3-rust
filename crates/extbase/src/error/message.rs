//! `Error\Message` with its subclasses.

use std::rc::Rc;

use typo3_php::format::{FormatArguments, sprintf};
use typo3_php::{Array, Object, Value, Warnings};

use crate::Result;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageKind {
    Message,
    Error,
    Warning,
    Notice,
    /// `TYPO3\CMS\Extbase\Validation\Error`.
    ValidationError,
}

impl MessageKind {
    fn class_name(self) -> &'static str {
        match self {
            MessageKind::Message => "TYPO3\\CMS\\Extbase\\Error\\Message",
            MessageKind::Error => "TYPO3\\CMS\\Extbase\\Error\\Error",
            MessageKind::Warning => "TYPO3\\CMS\\Extbase\\Error\\Warning",
            MessageKind::Notice => "TYPO3\\CMS\\Extbase\\Error\\Notice",
            MessageKind::ValidationError => "TYPO3\\CMS\\Extbase\\Validation\\Error",
        }
    }
}

/// An error, warning or notice; `arguments` replace the placeholders of the message.
#[derive(Debug, Clone)]
pub struct Message {
    pub kind: MessageKind,
    pub message: String,
    pub code: i64,
    pub arguments: Array,
    pub title: String,
}

impl Message {
    pub fn new(kind: MessageKind, message: impl Into<String>, code: i64) -> Self {
        Self {
            kind,
            message: message.into(),
            code,
            arguments: Array::new(),
            title: String::new(),
        }
    }

    /// `new \TYPO3\CMS\Extbase\Error\Error($message, $code)`.
    pub fn error(message: impl Into<String>, code: i64) -> Self {
        Self::new(MessageKind::Error, message, code)
    }

    /// `new \TYPO3\CMS\Extbase\Validation\Error($message, $code)`.
    pub fn validation_error(message: impl Into<String>, code: i64) -> Self {
        Self::new(MessageKind::ValidationError, message, code)
    }

    pub fn with_arguments(mut self, arguments: Array) -> Self {
        self.arguments = arguments;
        self
    }

    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }

    pub fn to_value(self: &Rc<Self>) -> Value {
        Value::Object(self.clone())
    }

    pub fn from_value(value: &Value) -> Option<&Message> {
        match value {
            Value::Object(object) => object.as_any()?.downcast_ref(),
            _ => None,
        }
    }

    /// `render()`.
    pub fn render(&self) -> Result<String> {
        if self.arguments.is_empty() {
            return Ok(self.message.clone());
        }
        let arguments: Vec<Value> = self.arguments.values().cloned().collect();
        let rendered = sprintf(
            self.message.as_bytes(),
            &arguments,
            FormatArguments::Array,
            &mut Warnings(&mut Vec::new()),
        )?;
        Ok(String::from_utf8_lossy(&rendered).into_owned())
    }
}

impl Object for Message {
    fn class_name(&self) -> &str {
        self.kind.class_name()
    }

    fn properties(&self) -> Array {
        [
            ("message", Value::from(self.message.as_str())),
            ("code", self.code.into()),
            ("arguments", self.arguments.clone().into()),
            ("title", self.title.as_str().into()),
        ]
        .into_iter()
        .collect()
    }

    fn public_properties(&self) -> Array {
        Array::new()
    }

    fn has_method(&self, name: &str) -> bool {
        [
            "getMessage",
            "getCode",
            "getArguments",
            "getTitle",
            "render",
            "__toString",
        ]
        .iter()
        .any(|method| method.eq_ignore_ascii_case(name))
    }

    fn call_method(&self, name: &str, _: Vec<Value>) -> Result<Value, typo3_php::Error> {
        Ok(match name.to_ascii_lowercase().as_str() {
            "getmessage" => self.message.as_str().into(),
            "getcode" => self.code.into(),
            "getarguments" => self.arguments.clone().into(),
            "gettitle" => self.title.as_str().into(),
            "render" | "__tostring" => self.render()?.into(),
            _ => {
                return Err(typo3_php::Error::new(
                    typo3_php::Error::ERROR,
                    format!("Call to undefined method {}::{name}()", self.class_name()),
                ));
            }
        })
    }

    fn to_php_string(&self) -> Option<Vec<u8>> {
        self.render().ok().map(String::into_bytes)
    }

    fn instance_of(&self, class: &str) -> bool {
        self.class_name().eq_ignore_ascii_case(class)
            || class.eq_ignore_ascii_case(MessageKind::Message.class_name())
            || (self.kind == MessageKind::ValidationError
                && class.eq_ignore_ascii_case(MessageKind::Error.class_name()))
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }
}
