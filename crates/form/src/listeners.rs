//! `EventListener`: the listeners of the form framework for its own events.

use typo3_extbase::error::Message;
use typo3_extbase::{Error, Extbase, Result};
use typo3_fluid_typo3::date::PhpDateTime;
use typo3_php::Value;
use typo3_php::array::ArrayPath;

use crate::array::isset;
use crate::event::{BeforeRenderableIsRenderedEvent, BeforeRenderableIsValidatedEvent};
use crate::model::Renderable;
use crate::translation_frontend::{Target, translate, translate_element_value};
use crate::validation::{is_absolute_date, relative_date};

/// `FormatDateRenderableBeforeRendering`: dates as `<input type="date">` needs them.
pub(crate) fn format_date(
    event: &mut BeforeRenderableIsRenderedEvent,
    extbase: &Extbase,
) -> Result<()> {
    let Target::Renderable(element) = &event.renderable else {
        return Ok(());
    };
    if element.r#type() != "Date" {
        return Ok(());
    }
    let value = event.form_runtime.element_value(element.identifier())?;
    let formatted = match &value {
        Value::Object(object) => object
            .as_any()
            .and_then(|object| object.downcast_ref::<PhpDateTime>())
            .map(PhpDateTime::get),
        Value::String(text) if !text.is_empty() => {
            let text = String::from_utf8_lossy(text);
            match is_absolute_date(&text) {
                true => None,
                false => relative_date(&text, extbase)?,
            }
        }
        _ => None,
    };
    if let Some(date) = formatted {
        event
            .form_runtime
            .set_element_value(element.identifier(), date.format(b"Y-m-d").into())?;
    }
    resolve_relative_attributes(element, extbase)
}

/// `resolveRelativeDateAttributes()`: "min" and "max" may be "today" or "-18 years".
fn resolve_relative_attributes(element: &Renderable, extbase: &Extbase) -> Result<()> {
    let properties = element.properties();
    let attributes = properties.array_at(&["fluidAdditionalAttributes"]);
    let mut attributes = attributes.cloned().unwrap_or_default();
    let mut is_resolved = false;
    for name in ["min", "max"] {
        let Some(value) = isset(&attributes, name) else {
            continue;
        };
        let value = typo3_fluid_typo3::php::value_to_string(value)?;
        if value.is_empty() || is_absolute_date(&value) {
            continue;
        }
        if let Some(date) = relative_date(&value, extbase)? {
            attributes.insert(name, date.format(b"Y-m-d"));
            is_resolved = true;
        }
    }
    if is_resolved {
        element.set_property("fluidAdditionalAttributes", &attributes.into());
    }
    Ok(())
}

/// `TranslateDefaultValueBeforeRendering`.
pub(crate) fn translate_default_value(
    event: &mut BeforeRenderableIsRenderedEvent,
    _: &Extbase,
) -> Result<()> {
    let Target::Renderable(element) = &event.renderable else {
        return Ok(());
    };
    if !element.is_form_element() {
        return Ok(());
    }
    let default = element.default_value()?;
    if matches!(default, Value::Null | Value::Array(_)) {
        return Ok(());
    }
    let path = ["defaultValue"];
    match translate_element_value(&event.renderable, &path, &event.form_runtime, None) {
        Ok(Value::Null) | Err(Error::Exception(_)) => Ok(()),
        Ok(translated) => element.set_default_value(&translated),
        Err(error) => Err(error),
    }
}

/// `ValidateAdvancedPasswordRenderable`: the password and its confirmation have to be equal.
pub(crate) fn validate_advanced_password(
    event: &mut BeforeRenderableIsValidatedEvent,
    extbase: &Extbase,
) -> Result<()> {
    if event.renderable.r#type() != "AdvancedPassword" {
        return Ok(());
    }
    let part = |name: &str| match &event.value {
        Value::Array(value) => Ok(value.at(&[name]).cloned().unwrap_or(Value::Null)),
        Value::String(_) => Err(Error::new(
            typo3_php::Error::TYPE_ERROR,
            0,
            "Cannot access offset of type string on string",
        )),
        _ => Ok(Value::Null),
    };
    let (password, confirmation) = (part("password")?, part("confirmation")?);
    if !is_identical(&password, &confirmation) {
        let label = translate(
            extbase,
            "EXT:form/Resources/Private/Language/locallang.xlf:validation.error.1556283177",
            None,
            None,
        )?;
        let error = Message::error(label.unwrap_or_default(), 1556283177);
        let rule = event.renderable.processing_rule()?;
        rule.messages().add_error(error);
    }
    event.value = password;
    Ok(())
}

/// `===` of submitted values, which are strings and arrays of them.
fn is_identical(a: &Value, b: &Value) -> bool {
    typo3_php::serialize::serialize(a) == typo3_php::serialize::serialize(b)
}
