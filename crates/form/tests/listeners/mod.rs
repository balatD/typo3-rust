//! `EventRecorder` of the fixture extension "rust_oracle_formfrontend".

use typo3_extbase::event::Event;
use typo3_extbase::{Extbase, Extension, Result};
use typo3_form::event::*;
use typo3_form::model::Renderable;
use typo3_form::translation_frontend::Target;
use typo3_php::array::ArrayPath;
use typo3_php::format::{JSON_UNESCAPED_SLASHES, JSON_UNESCAPED_UNICODE, json_encode};
use typo3_php::{Array, Value};

/// Writes the event while `EXTCONF/rust_oracle_formfrontend` has a mode, which it returns.
fn record<E: Event>(extbase: &Extbase, detail: impl IntoIterator<Item = Value>) -> Result<String> {
    let services = extbase.services();
    let variables = services.configuration_variables();
    let mode = variables.at(&["EXTCONF", "rust_oracle_formfrontend"]);
    let Some(mode) = mode.and_then(Value::as_str).filter(|mode| !mode.is_empty()) else {
        return Ok(String::new());
    };
    let detail: Array = detail.into_iter().collect();
    let flags = JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE;
    let detail = json_encode(&detail.into(), flags).unwrap();
    let row = [
        ("name", E::CLASS.rsplit('\\').next().unwrap().to_owned()),
        ("detail", String::from_utf8(detail).unwrap()),
    ];
    let row = row
        .into_iter()
        .map(|(column, value)| (column.to_owned(), value.into()))
        .collect();
    let connection = services.connection();
    connection.insert("tx_rustoracleformfrontend_event", &row)?;
    Ok(mode.to_owned())
}

/// The name of a honeypot is random.
fn identifier(renderable: &Renderable) -> &str {
    match renderable.r#type() {
        "Honeypot" => "",
        _ => renderable.identifier(),
    }
}

fn of(renderable: Option<&Renderable>) -> Value {
    renderable.map_or(Value::Null, |renderable| renderable.identifier().into())
}

fn built(event: &mut AfterFormIsBuiltEvent, extbase: &Extbase) -> Result<()> {
    let form = &event.form;
    let detail = [form.identifier().into(), (form.pages().len() as i64).into()];
    if record::<AfterFormIsBuiltEvent>(extbase, detail)? == "modify" {
        form.root()
            .set_rendering_option("submitButtonLabel", &"From the listener".into());
    }
    Ok(())
}

fn added(event: &mut BeforeRenderableIsAddedToFormEvent, extbase: &Extbase) -> Result<()> {
    let renderable = &event.renderable;
    let detail = [
        renderable.identifier().into(),
        renderable.r#type().into(),
        renderable.label().into(),
    ];
    let mode = record::<BeforeRenderableIsAddedToFormEvent>(extbase, detail)?;
    if mode == "modify" && renderable.identifier() == "two" {
        renderable.set_label("Label of the listener");
    }
    Ok(())
}

fn removed(event: &mut BeforeRenderableIsRemovedFromFormEvent, extbase: &Extbase) -> Result<()> {
    let detail = [event.renderable.r#type().into()];
    if record::<BeforeRenderableIsRemovedFromFormEvent>(extbase, detail)? == "modify" {
        event.prevent_removal = true;
    }
    Ok(())
}

fn page(event: &mut AfterCurrentPageIsResolvedEvent, extbase: &Extbase) -> Result<()> {
    let form = event.form_runtime.form();
    let detail = [
        of(event.current_page.as_deref()),
        of(event.last_displayed_page.as_deref()),
        form.identifier().into(),
        event.request.action_name.as_str().into(),
    ];
    if record::<AfterCurrentPageIsResolvedEvent>(extbase, detail)? == "jump"
        && let Some(last) = &event.last_displayed_page
    {
        event.current_page = match last.index() {
            0 => form.page(2),
            _ => None,
        };
    }
    Ok(())
}

fn validated(event: &mut BeforeRenderableIsValidatedEvent, extbase: &Extbase) -> Result<()> {
    let identifier = identifier(&event.renderable);
    let detail = [
        identifier.into(),
        event.value.clone(),
        event.form_runtime.element_value("one")?,
    ];
    let mode = record::<BeforeRenderableIsValidatedEvent>(extbase, detail)?;
    if mode == "modify" && identifier == "one" {
        let value = event.value.as_str().unwrap_or_default();
        event.value = format!("{value} and more").into();
    }
    Ok(())
}

fn mail(event: &mut BeforeEmailFinisherInitializedEvent, extbase: &Extbase) -> Result<()> {
    let detail = [
        event.options.at(&["subject"]).unwrap().clone(),
        event.runtime.form().identifier().into(),
        event.runtime.state().form_value("name"),
    ];
    if record::<BeforeEmailFinisherInitializedEvent>(extbase, detail)? == "modify" {
        let subject = "Subject of the listener for {name}";
        event.options.insert("subject", subject);
        event.options.insert("addHtmlPart", "0");
    }
    Ok(())
}

fn rendered(event: &mut BeforeRenderableIsRenderedEvent, extbase: &Extbase) -> Result<()> {
    let runtime = &event.form_runtime;
    let identifier = match &event.renderable {
        Target::Runtime(runtime) => runtime.form().identifier(),
        Target::Renderable(renderable) => identifier(renderable),
    };
    let page = runtime.current_page();
    let count = runtime.form().elements().len() as i64;
    let detail = [identifier.into(), of(page.as_deref()), count.into()];
    let mode = record::<BeforeRenderableIsRenderedEvent>(extbase, detail)?;
    if mode == "modify"
        && identifier == "two"
        && let Target::Renderable(element) = &event.renderable
    {
        element.set_property("elementDescription", &"Description of the listener".into());
    }
    Ok(())
}

pub fn extension() -> Extension {
    Extension::new("rust_oracle_formfrontend")
        .listen(built)
        .listen(added)
        .listen(removed)
        .listen(page)
        .listen(validated)
        .listen(mail)
        .listen(rendered)
}
