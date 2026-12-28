//! `FlashMessageFinisher`.

use typo3_extbase::Result;
use typo3_extbase::error::{Message, MessageKind};
use typo3_extbase::mvc::flash_message_queue;
use typo3_fluid_typo3::messaging;
use typo3_fluid_typo3::messaging::Severity;
use typo3_fluid_typo3::php::{to_int, value_to_string};
use typo3_html::utility::can_be_interpreted_as_integer;
use typo3_php::{Array, Value};

use super::{Execution, Finisher, finisher_exception};
use crate::model::type_error;
use crate::validation::gettype;

pub(super) struct FlashMessage;

impl Finisher for FlashMessage {
    fn default_options(&self) -> Array {
        let mut options = Array::new();
        options.insert("messageBody", Value::Null);
        options.insert("messageTitle", "");
        options.insert("messageArguments", Array::new());
        options.insert("messageCode", Value::Null);
        options.insert("severity", 0);
        options
    }

    fn execute(&self, finisher: &Execution) -> Result<Option<String>> {
        let body = finisher.display_option("messageBody")?;
        let Value::String(body) = &body else {
            return Err(finisher_exception(
                1335980069,
                format!(
                    "The message body must be of type string, \"{}\" given.",
                    gettype(&body)
                ),
            ));
        };
        let title = finisher.display_option("messageTitle")?;
        let arguments = finisher.option("messageArguments")?;
        let code = finisher.option("messageCode")?;
        let severity = finisher.option("severity")?;
        let severity = Some(&severity)
            .filter(|severity| can_be_interpreted_as_integer(severity))
            .and_then(|severity| Severity::try_from(to_int(severity)))
            .unwrap_or(Severity::Ok);
        let kind = match severity {
            Severity::Notice => MessageKind::Notice,
            Severity::Warning => MessageKind::Warning,
            Severity::Error => MessageKind::Error,
            _ => MessageKind::Message,
        };
        let constructor = "TYPO3\\CMS\\Extbase\\Error\\Message::__construct()";
        let Value::Int(code) = code else {
            return Err(type_error(constructor, 2, "code", "int", &code));
        };
        let Value::Array(arguments) = arguments else {
            return Err(type_error(constructor, 3, "arguments", "array", &arguments));
        };
        let message = Message {
            arguments,
            ..Message::new(kind, String::from_utf8_lossy(body), code)
        };
        let queue = flash_message_queue(finisher.extbase(), &finisher.runtime().request())?;
        let message = messaging::FlashMessage {
            message: message.render()?,
            title: value_to_string(&title)?,
            severity,
            store_in_session: true,
        };
        let fluid = finisher.extbase().services().fluid();
        fluid
            .services()
            .flash_messages
            .add_message(&queue, message)?;
        Ok(None)
    }
}
