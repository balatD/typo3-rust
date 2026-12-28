//! `EmailFinisher`: a mail to the editor or to the visitor.

use typo3_extbase::mvc::attach_request;
use typo3_extbase::{Error, Result};
use typo3_fluid_typo3::php::{php_trim, value_to_string};
use typo3_html::utility::valid_email;
use typo3_mail::{Address, FluidEmail, Mailer, TemplatePathOverrides};
use typo3_php::array::ArrayPath;
use typo3_php::pcre::preg_replace;
use typo3_php::{Array, Key, Value};

use super::{Execution, Finisher, array_option, finisher_exception};
use crate::array::isset;
use crate::event::BeforeEmailFinisherInitializedEvent;
use crate::view_helpers::RENDER_RENDERABLE;

const PLACEHOLDER: &str = "{formValues}";

pub(super) struct Email;

fn text(value: Value) -> String {
    match value {
        Value::String(text) => String::from_utf8_lossy(&text).into_owned(),
        _ => String::new(),
    }
}

/// `getRecipients()`: names by address, or a list of addresses; those that are none are left out.
fn recipients(finisher: &Execution, option: &str) -> Result<Vec<Address>> {
    let Value::Array(recipients) = finisher.option(option)? else {
        return Ok(Vec::new());
    };
    let mut addresses = Vec::new();
    for (key, value) in recipients.iter() {
        let (address, name) = match (key, value) {
            (Key::Int(_), Value::Array(pair)) => {
                let part = |index: &str| pair.at(&[index]).cloned().unwrap_or("".into());
                (part("0"), part("1"))
            }
            (Key::Int(_), address) => (address.clone(), "".into()),
            (address, name) => (address.to_value(), name.clone()),
        };
        let address = value_to_string(&address)?;
        let address = php_trim(&address);
        if valid_email(address.as_bytes()) {
            addresses.push(Address::new(address, &value_to_string(&name)?)?);
        }
    }
    Ok(addresses)
}

impl Finisher for Email {
    fn default_options(&self) -> Array {
        let mut options = Array::new();
        options.insert("recipientName", "");
        options.insert("senderName", "");
        options.insert("addHtmlPart", true);
        options.insert("attachUploads", true);
        options
    }

    fn execute(&self, finisher: &Execution) -> Result<Option<String>> {
        let options = finisher.options.borrow().clone();
        let event = finisher
            .extbase()
            .dispatch(|| BeforeEmailFinisherInitializedEvent {
                runtime: finisher.runtime().clone(),
                options: options.clone(),
            })?;
        let mut options = event.map_or(options, |event| event.options);
        // FlexForms have texts only.
        if options.at(&["addHtmlPart"]).and_then(Value::as_str) == Some("0") {
            options.insert("addHtmlPart", false);
        }
        *finisher.options.borrow_mut() = options.clone();

        let subject = match finisher.display_option("subject")? {
            Value::Array(parts) => {
                let parts = parts.values().map(value_to_string);
                let parts = parts.collect::<std::result::Result<Vec<_>, _>>()?;
                parts.join(", ")
            }
            subject => value_to_string(&subject)?,
        };
        let to = recipients(finisher, "recipients")?;
        let sender_address = text(finisher.option("senderAddress")?);
        let sender_name = text(finisher.display_option("senderName")?);
        let reply_to = recipients(finisher, "replyToRecipients")?;
        let copies = recipients(finisher, "carbonCopyRecipients")?;
        let blind_copies = recipients(finisher, "blindCarbonCopyRecipients")?;
        let has_html = finisher.option("addHtmlPart")?.to_bool();
        let attaches_uploads = finisher.option("attachUploads")?.to_bool();
        let title = value_to_string(&finisher.display_option("title")?)?;
        let is_empty = typo3_fluid_typo3::php::php_empty;
        for (is_missing, name, code) in [
            (subject.is_empty(), "subject", 1327060320),
            (to.is_empty(), "recipients", 1327060200),
            (is_empty(&sender_address), "senderAddress", 1327060210),
        ] {
            if is_missing {
                let message = format!("The option \"{name}\" must be set for the EmailFinisher.");
                return Err(finisher_exception(code, message));
            }
        }
        let mut mail = initialize(finisher, &options)?;
        let sender = Address::new(&sender_address, &sender_name)?;
        mail.email.set_addresses("From", vec![sender]);
        mail.email.set_addresses("To", to);
        mail.email.set_subject(&subject);
        mail.set_format(if has_html { "both" } else { "plain" })?;
        let title = if is_empty(&title) { subject } else { title };
        mail.assign("title", title)?;
        for (header, addresses) in [
            ("Reply-To", reply_to),
            ("Cc", copies),
            ("Bcc", blind_copies),
        ] {
            if !addresses.is_empty() {
                mail.email.set_addresses(header, addresses);
            }
        }
        if let Some(Value::String(language)) = options.at(&["translation", "language"])
            && !language.is_empty()
        {
            mail.assign("languageKey", Value::String(language.clone()))?;
        }
        assign_message(&mail, &text(finisher.display_option("message")?))?;
        if attaches_uploads {
            mail.email.attachments = crate::upload::attachments(finisher.runtime())?;
        }
        send(finisher, mail)?;
        Ok(None)
    }
}

/// The text before and after the table of all values.
fn assign_message(mail: &FluidEmail, message: &str) -> Result<()> {
    if message.is_empty() {
        return Ok(());
    }
    // Blanks between tags would become lines.
    let message = preg_replace(b"/>\\s+</", b"><", message.as_bytes(), -1);
    let message = message.unwrap_or_default();
    let message = String::from_utf8_lossy(&message);
    match message.split_once(PLACEHOLDER) {
        Some((before, after)) => {
            mail.assign("messageBefore", before)?;
            mail.assign("messageAfter", after)?;
        }
        None => {
            mail.assign("messageBefore", &*message)?;
            mail.assign("messageAfter", "")?;
            mail.assign("hideFormValues", true)?;
        }
    }
    Ok(())
}

/// `initializeFluidEmail()`.
fn initialize(finisher: &Execution, options: &Array) -> Result<FluidEmail> {
    let (extbase, runtime) = (finisher.extbase(), finisher.runtime());
    let mut mail = extbase.create_email(&TemplatePathOverrides {
        templates: array_option(options, "templateRootPaths"),
        layouts: array_option(options, "layoutRootPaths"),
        partials: array_option(options, "partialRootPaths"),
    })?;
    let template = isset(options, "templateName").map(value_to_string);
    let template = template.transpose()?.unwrap_or_default();
    mail.template = match template.as_str() {
        "" => {
            return Err(finisher_exception(
                1599834020,
                "The option \"templateName\" must be set to use FluidEmail.",
            ));
        }
        "{@format}.html" => "Default".into(),
        _ => template,
    };
    let variables = Value::Object(finisher.context.variables.clone());
    mail.assign("finisherVariableProvider", variables)?;
    mail.assign("form", runtime.to_value())?;
    for (name, value) in array_option(options, "variables").iter() {
        mail.assign(&crate::array::key_string(name), value.clone())?;
    }
    let context = mail.rendering_context();
    attach_request(extbase, &runtime.request(), &context)?;
    let container = context.view_helper_variable_container();
    container.add_or_update(RENDER_RENDERABLE, "formRuntime", runtime.to_value());
    Ok(mail)
}

fn send(finisher: &Execution, mail: FluidEmail) -> Result<()> {
    let services = finisher.extbase().services();
    let fluid = services.fluid();
    let variables = services.configuration_variables();
    let mailer = Mailer::new(&variables, &fluid.services().environment)?;
    match finisher.extbase().send_email(&mailer, mail) {
        Err(Error::Exception(exception))
            if exception
                .class
                .starts_with("Symfony\\Component\\Mailer\\Exception\\") =>
        {
            let message = format!("Failed to send the email: {}", exception.message);
            Err(finisher_exception(1754047320, message))
        }
        result => result,
    }
}
