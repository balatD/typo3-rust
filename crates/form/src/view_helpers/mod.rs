//! `ViewHelpers`: the namespace "formvh".

mod grid;
mod picker;
mod preview;
mod render;
mod translate;
mod upload;

use std::rc::Rc;

use typo3_extbase::Extension;
use typo3_extbase::view_helpers::{Form, FormExtension, prefix_field_name};
use typo3_fluid::view_helper::ArgumentDefinitions;
use typo3_fluid::{ArgumentDefinition, Invocation, Result, TagBuilder, ViewHelper};
use typo3_fluid_typo3::php::value_to_string;
use typo3_php::Value;

use crate::class;
use crate::runtime::FormRuntime;

/// The ViewHelper that keeps the runtime for the others.
pub(crate) const RENDER_RENDERABLE: &str = class!("ViewHelpers\\RenderRenderableViewHelper");
const ROOT_RENDERABLE: &str = class!("Domain\\Model\\Renderable\\RootRenderableInterface");
const RENDERABLE: &str = class!("Domain\\Model\\Renderable\\RenderableInterface");

pub(crate) fn register(extension: Extension) -> Extension {
    fn add<V: ViewHelper>(extension: Extension, create: fn() -> V) -> Extension {
        let class = create().class_name().to_owned();
        extension.view_helper(&class, move || Rc::new(create()))
    }
    let extension = add(extension, || Form::extended(Rc::new(FormOfRuntime)));
    let extension = add(extension, || grid::GridColumnClassAutoConfiguration);
    let extension = add(extension, picker::DatePicker::default);
    let extension = add(extension, picker::TimePicker::default);
    let extension = add(extension, || preview::MaximumFileSize);
    let extension = add(extension, upload::UploadedResource::default);
    let extension = add(extension, upload::UploadDeleteCheckbox::default);
    let extension = add(extension, || preview::RenderContentElementPreview);
    let extension = add(extension, || render::Render);
    let extension = add(extension, || render::RenderAllFormValues);
    let extension = add(extension, || render::RenderFormValue);
    let extension = add(extension, || render::RenderRenderable);
    let extension = add(extension, || translate::TranslateElementError);
    add(extension, || translate::TranslateElementProperty)
}

/// Registers an argument of a ViewHelper.
fn argument(arguments: &mut ArgumentDefinitions, name: &str, r#type: &str) -> Result<()> {
    arguments.register(ArgumentDefinition::new(name, r#type, name))?;
    Ok(())
}

fn required(arguments: &mut ArgumentDefinitions, name: &str, r#type: &str) -> Result<()> {
    arguments.register(ArgumentDefinition::new(name, r#type, name).required())?;
    Ok(())
}

fn with_default(
    arguments: &mut ArgumentDefinitions,
    name: &str,
    r#type: &str,
    default: impl Into<Value>,
) -> Result<()> {
    arguments.register(ArgumentDefinition::new(name, r#type, name).default(default))?;
    Ok(())
}

/// The runtime of the form that is rendered.
fn form_runtime(this: &Invocation) -> Result<Rc<FormRuntime>> {
    let container = this.rendering_context().view_helper_variable_container();
    FormRuntime::from_value(&container.get(RENDER_RENDERABLE, "formRuntime")).ok_or_else(|| {
        typo3_fluid_typo3::unsupported(format!(
            "{} outside of a form",
            this.view_helper().class_name()
        ))
    })
}

/// `formvh:form`: `f:form` with the state of the form instead of the referrer.
struct FormOfRuntime;

impl FormOfRuntime {
    fn runtime(this: &Invocation) -> Result<Rc<FormRuntime>> {
        FormRuntime::from_value(&this.argument("object"))
            .ok_or_else(|| typo3_fluid_typo3::unsupported("formvh:form without a form runtime"))
    }
}

fn hidden_input(name: &str, value: &str) -> Result<String> {
    let mut tag = TagBuilder::new("input", None);
    for (attribute, value) in [("type", "hidden"), ("name", name), ("value", value)] {
        tag.add_attribute(attribute, &value.into(), true)?;
    }
    value_to_string(&Value::String(tag.render()))
}

impl FormExtension for FormOfRuntime {
    fn class_name(&self) -> &'static str {
        class!("ViewHelpers\\FormViewHelper")
    }

    fn object_name(&self, this: &Invocation) -> Result<Value> {
        Ok(Self::runtime(this)?.form().identifier().into())
    }

    fn hidden_fields(&self, this: &Invocation) -> Result<String> {
        let runtime = Self::runtime(this)?;
        let extbase = runtime.extbase();
        let prefix = prefix_field_name(this, runtime.form().identifier())?;
        let state = runtime.state().to_signed(extbase)?;
        let mut fields = hidden_input(&format!("{prefix}[__state]"), &state)?;
        // A cached page must not give all visitors the same session.
        if runtime.can_process_form_submission()?
            && let Some(session) = runtime.session()
        {
            let session = session.authenticated_identifier(extbase)?;
            fields += &hidden_input(&format!("{prefix}[__session]"), &session)?;
        }
        Ok(fields)
    }
}
