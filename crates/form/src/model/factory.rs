//! `ArrayFormFactory`: the form of a definition as arrays.

use std::rc::Rc;

use typo3_extbase::{Error, Extbase, Result};
use typo3_fluid_typo3::php::value_to_string;
use typo3_php::{Array, Value};

use super::{
    ElementKind, FormDefinition, Renderable, entries, identifier_not_valid, rendering_exception,
    string,
};
use crate::array::isset;
use crate::event::{AfterFormIsBuiltEvent, BeforeRenderableIsAddedToFormEvent};
use crate::{Forms, class, conversion};

/// `build()`; without a name the prototype is that of the definition or "standard".
pub fn build(
    forms: &Forms,
    configuration: &Array,
    prototype: Option<&str>,
) -> Result<Rc<FormDefinition>> {
    let text = |name: &str| isset(configuration, name).map(value_to_string).transpose();
    let given = prototype.filter(|name| !typo3_fluid_typo3::php::php_empty(name));
    let prototype = match given {
        Some(name) => name.to_owned(),
        None => text("prototypeName")?.unwrap_or_else(|| "standard".into()),
    };
    let persistence_identifier = text("persistenceIdentifier")?.unwrap_or_default();
    let extbase = forms.extbase();
    let prototype = forms.prototype(&prototype)?;
    let mut configuration = conversion::sanitize_html(extbase, configuration, &prototype)?;
    if isset(&configuration, "invalid").is_some_and(Value::to_bool) {
        let label = isset(&configuration, "label").map(value_to_string);
        return Err(rendering_exception(
            1529710560,
            label.transpose()?.unwrap_or_default(),
        ));
    }
    let identifier = string(
        isset(&configuration, "identifier").unwrap_or(&Value::Null),
        class!("Domain\\Model\\FormDefinition::__construct()"),
        1,
        "identifier",
    )?;
    let form = FormDefinition::new(extbase, &identifier, &prototype, &persistence_identifier)?;
    // Options like "previewMode" are needed while the elements are created.
    for (name, value) in entries(&configuration, "renderingOptions")?.iter() {
        form.root()
            .set_rendering_option(&crate::array::key_string(name), value);
    }
    for page in entries(&configuration, "renderables")?.values() {
        add_nested(extbase, page, form.root())?;
    }
    for name in [
        "persistenceIdentifier",
        "prototypeName",
        "renderables",
        "type",
        "identifier",
    ] {
        configuration.remove(&name.into());
    }
    form.set_options(&configuration, false)?;
    let event = extbase.dispatch(|| AfterFormIsBuiltEvent { form: form.clone() })?;
    Ok(event.map_or(form, |event| event.form))
}

/// `addNestedRenderable()`.
fn add_nested(extbase: &Extbase, configuration: &Value, parent: &Renderable) -> Result<()> {
    let Value::Array(configuration) = configuration else {
        return Err(Error::unsupported("a renderable that is no mapping"));
    };
    let method = match parent.kind() {
        ElementKind::Form => class!("Domain\\Model\\FormDefinition::createPage()"),
        _ => class!("Domain\\Model\\FormElements\\AbstractSection::createElement()"),
    };
    let identifier = isset(configuration, "identifier")
        .ok_or_else(|| identifier_not_valid(1329289436, "Identifier not set."))?;
    let identifier = string(identifier, method, 1, "identifier")?;
    let r#type = isset(configuration, "type").unwrap_or(&Value::Null);
    let r#type = string(r#type, method, 2, "typeName")?;
    let renderable = match parent.kind() {
        ElementKind::Form => parent.root_or_self()?.create_page(&identifier, &r#type)?,
        _ => parent.create_element(&identifier, &r#type)?,
    };
    let children = match isset(configuration, "renderables") {
        Some(Value::Array(children)) => children.clone(),
        _ => Array::new(),
    };
    let mut options = configuration.clone();
    for name in ["type", "identifier", "renderables"] {
        options.remove(&name.into());
    }
    renderable.set_options(&options, false)?;
    if renderable.is_composite() {
        for child in children.values() {
            add_nested(extbase, child, &renderable)?;
        }
    }
    extbase.dispatch(|| BeforeRenderableIsAddedToFormEvent { renderable })?;
    Ok(())
}
