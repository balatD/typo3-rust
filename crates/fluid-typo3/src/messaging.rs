//! Flash messages (`core/Classes/Messaging`): queues and the renderers `f:flashMessages` uses.

use std::cell::RefCell;
use std::rc::Rc;

use indexmap::IndexMap;
use typo3_php::{Array, Object, Value};

use crate::Result;
use crate::icon::{IconFactory, IconSize};
use crate::php::hsc;

/// `ContextualFeedbackSeverity`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Notice,
    Info,
    Ok,
    Warning,
    Error,
}

impl Severity {
    /// `ContextualFeedbackSeverity::tryFrom()`.
    pub fn try_from(value: i64) -> Option<Self> {
        Some(match value {
            -2 => Self::Notice,
            -1 => Self::Info,
            0 => Self::Ok,
            1 => Self::Warning,
            2 => Self::Error,
            _ => return None,
        })
    }

    pub fn value(self) -> i64 {
        match self {
            Self::Notice => -2,
            Self::Info => -1,
            Self::Ok => 0,
            Self::Warning => 1,
            Self::Error => 2,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Notice => "NOTICE",
            Self::Info => "INFO",
            Self::Ok => "OK",
            Self::Warning => "WARNING",
            Self::Error => "ERROR",
        }
    }

    pub fn css_class(self) -> &'static str {
        match self {
            Self::Notice => "notice",
            Self::Info => "info",
            Self::Ok => "success",
            Self::Warning => "warning",
            Self::Error => "danger",
        }
    }

    pub fn icon_identifier(self) -> &'static str {
        match self {
            Self::Notice => "actions-lightbulb",
            Self::Info => "actions-info",
            Self::Ok => "actions-check",
            Self::Warning => "actions-exclamation",
            Self::Error => "actions-close",
        }
    }
}

/// The class of the severity enum, as templates see it.
pub const SEVERITY_CLASS: &str = "TYPO3\\CMS\\Core\\Type\\ContextualFeedbackSeverity";

impl Object for Severity {
    fn class_name(&self) -> &str {
        SEVERITY_CLASS
    }

    fn property(&self, name: &str) -> Option<Value> {
        match name {
            "value" => Some(Value::Int(self.value())),
            "name" => Some(Value::from(self.name())),
            _ => None,
        }
    }

    fn properties(&self) -> Array {
        [
            ("name", Value::from(self.name())),
            ("value", Value::Int(self.value())),
        ]
        .into_iter()
        .collect()
    }

    fn has_method(&self, name: &str) -> bool {
        matches!(
            name.to_ascii_lowercase().as_str(),
            "getcssclass" | "geticonidentifier"
        )
    }

    fn call_method(
        &self,
        name: &str,
        _arguments: Vec<Value>,
    ) -> std::result::Result<Value, typo3_php::Error> {
        Ok(match name.to_ascii_lowercase().as_str() {
            "getcssclass" => Value::from(self.css_class()),
            _ => Value::from(self.icon_identifier()),
        })
    }

    fn instance_of(&self, class: &str) -> bool {
        ["UnitEnum", "BackedEnum", SEVERITY_CLASS]
            .iter()
            .any(|c| c.eq_ignore_ascii_case(class))
    }
}

/// `FlashMessage`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlashMessage {
    pub message: String,
    pub title: String,
    pub severity: Severity,
    pub store_in_session: bool,
}

pub const FLASH_MESSAGE_CLASS: &str = "TYPO3\\CMS\\Core\\Messaging\\FlashMessage";

impl Object for FlashMessage {
    fn class_name(&self) -> &str {
        FLASH_MESSAGE_CLASS
    }

    fn has_method(&self, name: &str) -> bool {
        matches!(
            name.to_ascii_lowercase().as_str(),
            "getmessage" | "gettitle" | "getseverity" | "isstoreinsession"
        )
    }

    fn call_method(
        &self,
        name: &str,
        _arguments: Vec<Value>,
    ) -> std::result::Result<Value, typo3_php::Error> {
        Ok(match name.to_ascii_lowercase().as_str() {
            "getmessage" => Value::from(self.message.as_str()),
            "gettitle" => Value::from(self.title.as_str()),
            "getseverity" => Value::object(self.severity),
            _ => Value::Bool(self.store_in_session),
        })
    }

    fn instance_of(&self, class: &str) -> bool {
        [
            FLASH_MESSAGE_CLASS,
            "TYPO3\\CMS\\Core\\Messaging\\AbstractMessage",
            "JsonSerializable",
        ]
        .iter()
        .any(|c| c.eq_ignore_ascii_case(class))
    }
}

/// `FlashMessageService` with its queues by identifier.
#[derive(Debug, Default)]
pub struct FlashMessageService {
    queues: RefCell<IndexMap<String, Vec<FlashMessage>>>,
}

impl FlashMessageService {
    pub fn new() -> Self {
        Self::default()
    }

    /// `getMessageQueueByIdentifier($identifier)->enqueue($message)`.
    pub fn enqueue(&self, identifier: &str, message: FlashMessage) {
        self.queues
            .borrow_mut()
            .entry(identifier.to_string())
            .or_default()
            .push(message);
    }

    /// `getMessageQueueByIdentifier($identifier)->getAllMessagesAndFlush()`: the messages
    /// stored in the session come first.
    pub fn take_all(&self, identifier: &str) -> Vec<FlashMessage> {
        let messages = self
            .queues
            .borrow_mut()
            .get_mut(identifier)
            .map(std::mem::take)
            .unwrap_or_default();
        let (mut session, memory): (Vec<_>, Vec<_>) = messages
            .into_iter()
            .partition(|message| message.store_in_session);
        session.extend(memory);
        session
    }
}

/// The renderer `FlashMessageRendererResolver::resolve()` picks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlashMessageRenderer {
    Bootstrap,
    List,
    Plaintext,
}

impl FlashMessageRenderer {
    /// CLI, then the application type of `$GLOBALS['TYPO3_REQUEST']`.
    pub fn resolve(is_cli: bool, request: Option<&crate::context::Request>) -> Self {
        if is_cli {
            return Self::Plaintext;
        }
        match request {
            Some(request) if request.is_backend() => Self::Bootstrap,
            Some(_) => Self::List,
            None => Self::Plaintext,
        }
    }

    pub fn render(self, messages: &[FlashMessage], icons: &Rc<IconFactory>) -> Result<String> {
        let mut markup = Vec::new();
        match self {
            Self::Plaintext => {
                return Ok(messages
                    .iter()
                    .map(|message| {
                        let text = if message.title.is_empty() {
                            message.message.clone()
                        } else {
                            format!("{}: {}", message.title, message.message)
                        };
                        format!("[{}] {text}", message.severity.name())
                    })
                    .collect::<Vec<_>>()
                    .join("\n"));
            }
            Self::List => {
                markup.push("<ul class=\"typo3-messages\" role=\"alert\">".to_string());
                for message in messages {
                    markup.push(format!(
                        "<li class=\"alert alert-{}\">",
                        hsc(message.severity.css_class())
                    ));
                    if !message.title.is_empty() {
                        markup.push(format!(
                            "<h4 class=\"alert-title\">{}</h4>",
                            hsc(&message.title)
                        ));
                    }
                    markup.push(format!(
                        "<p class=\"alert-message\">{}</p>",
                        hsc(&message.message)
                    ));
                    markup.push("</li>".into());
                }
                markup.push("</ul>".into());
            }
            Self::Bootstrap => {
                markup.push("<div class=\"typo3-messages\" aria-live=\"assertive\">".to_string());
                for message in messages {
                    markup.push(format!(
                        "<div class=\"alert alert-{}\">",
                        hsc(message.severity.css_class())
                    ));
                    markup.push("  <div class=\"alert-inner\">".into());
                    markup.push("    <div class=\"alert-icon\">".into());
                    markup.push("      <span class=\"icon-emphasized\">".into());
                    markup.push(
                        icons
                            .get_icon(
                                message.severity.icon_identifier(),
                                IconSize::Small,
                                None,
                                None,
                            )?
                            .render(None)?,
                    );
                    markup.push("      </span>".into());
                    markup.push("    </div>".into());
                    markup.push("    <div class=\"alert-content\">".into());
                    if !message.title.is_empty() {
                        markup.push(format!(
                            "      <div class=\"alert-title\">{}</div>",
                            hsc(&message.title)
                        ));
                    }
                    markup.push(format!(
                        "      <p class=\"alert-message\">{}</p>",
                        hsc(&message.message)
                    ));
                    markup.push("    </div>".into());
                    markup.push("  </div>".into());
                    markup.push("</div>".into());
                }
                markup.push("</div>".into());
            }
        }
        Ok(markup.concat())
    }
}
