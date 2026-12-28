//! `formvh:render`, `formvh:renderRenderable`, `formvh:renderFormValue` and
//! `formvh:renderAllFormValues`.

use std::any::Any;
use std::rc::Rc;

use typo3_extbase::configuration::ConfigurationType;
use typo3_extbase::persistence::ObjectStorage;
use typo3_extbase::view_helpers::ExtbaseView;
use typo3_fluid::view_helper::ArgumentDefinitions;
use typo3_fluid::{
    Exception, Invocation, Result, ScopedVariableProvider, StandardVariableProvider, ViewHelper,
};
use typo3_fluid_typo3::php::{php_empty, value_to_bytes, value_to_string};
use typo3_page_renderer::util::merge_recursive_with_overrule;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Value};

use super::argument;
use super::{RENDER_RENDERABLE, RENDERABLE, ROOT_RENDERABLE, form_runtime, required, with_default};
use crate::event::BeforeRenderableIsRenderedEvent;
use crate::model::{self, Renderable, rendering_exception};
use crate::runtime::FormRuntime;
use crate::translation_frontend::Target;
use crate::{Forms, class, form_value};

const ARRAY_FACTORY: &str = class!("Domain\\Factory\\ArrayFormFactory");
const RENDER_FORM_VALUE: &str = class!("ViewHelpers\\RenderFormValueViewHelper");

/// `formvh:render`: a whole form.
pub(super) struct Render;

impl ViewHelper for Render {
    fn class_name(&self) -> &str {
        class!("ViewHelpers\\RenderViewHelper")
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        argument(arguments, "persistenceIdentifier", "string")?;
        with_default(arguments, "factoryClass", "string", ARRAY_FACTORY)?;
        argument(arguments, "prototypeName", "string")?;
        with_default(arguments, "overrideConfiguration", "array", Array::new())
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let view = ExtbaseView::of(this).ok_or_else(|| {
            rendering_exception(
                1791965474,
                "The ViewHelper formvh:render can only be used in an Extbase context. Render the form with the form plugin, an EXTBASEPLUGIN content object or a FLUIDTEMPLATE with \"extbase.*\" settings instead.",
            )
        })?;
        let text = |name: &str| match this.argument(name) {
            Value::Null => Ok(String::new()),
            value => value_to_string(&value),
        };
        let mut configuration = match this.argument("overrideConfiguration") {
            Value::Array(configuration) => configuration,
            _ => Array::new(),
        };
        let forms = Forms::new(&view.extbase, None);
        let identifier = text("persistenceIdentifier")?;
        if !php_empty(&identifier) {
            let settings = view.extbase.configuration_manager().get_configuration(
                ConfigurationType::Settings,
                Some("form"),
                None,
            )?;
            let request = view.extbase.services().request();
            let persistence = forms.persistence();
            let mut form = persistence.load(&identifier, Some(&settings), Some(&request))?;
            merge_recursive_with_overrule(&mut form, &configuration);
            form.insert("persistenceIdentifier", identifier);
            configuration = form;
        }
        let factory = text("factoryClass")?;
        if factory.trim_start_matches('\\') != ARRAY_FACTORY {
            return Err(typo3_fluid_typo3::unsupported(format!(
                "the form factory {factory} without Rust implementation"
            )));
        }
        let prototype = text("prototypeName")?;
        let form = model::build(&forms, &configuration, Some(&prototype))?;
        let runtime = FormRuntime::bind(form, view.request.clone())?;
        Ok(runtime.render()?.into())
    }
}

/// `formvh:renderRenderable`: the frame of the form and of each of its elements.
pub(super) struct RenderRenderable;

impl ViewHelper for RenderRenderable {
    fn class_name(&self) -> &str {
        RENDER_RENDERABLE
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        required(arguments, "renderable", ROOT_RENDERABLE)
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let runtime = form_runtime(this)?;
        let target = target(this, "renderable")?;
        runtime
            .extbase()
            .dispatch(|| BeforeRenderableIsRenderedEvent {
                renderable: target.clone(),
                form_runtime: runtime.clone(),
            })?;
        let is_enabled = match &target {
            Target::Runtime(_) => true,
            Target::Renderable(renderable) => renderable.is_enabled(),
        };
        if !is_enabled {
            return Ok("".into());
        }
        let content = value_to_bytes(&this.render_children()?)?;
        let options = runtime.form().rendering_options();
        let is_preview = matches!(options.at(&["previewMode"]), Some(Value::Bool(true)));
        if content.is_empty() || content == b"0" || !is_preview {
            return Ok(Value::String(content));
        }
        let mut path = target.identifier().to_owned();
        let mut parent = match &target {
            Target::Renderable(renderable) => renderable.parent(),
            Target::Runtime(_) => None,
        };
        while let Some(renderable) = parent {
            path = format!("{}/{path}", renderable.identifier());
            parent = renderable.parent();
        }
        let mut html = format!("<span data-element-identifier-path=\"{path}\">").into_bytes();
        html.extend(content);
        html.extend(b"</span>");
        Ok(Value::String(html))
    }
}

/// An argument that is the form or a part of it.
pub(super) fn target(this: &Invocation, name: &str) -> Result<Target> {
    Target::from_value(&this.argument(name)).ok_or_else(|| {
        typo3_fluid_typo3::unsupported(format!(
            "a \"{name}\" of {} that comes from no form",
            this.view_helper().class_name()
        ))
    })
}

/// `formvh:renderFormValue`.
pub(super) struct RenderFormValue;

/// The children of a ViewHelper with the value of an element as variable.
fn render_value(this: &Invocation, element: &Rc<Renderable>) -> Result<Vec<u8>> {
    if !element.is_form_element() || !element.is_enabled_with_parents() {
        return Ok(Vec::new());
    }
    let options = element.rendering_options();
    let is = |name: &str| options.at(&[name]).is_some_and(Value::to_bool);
    let mut data: Array = [("element", element.to_value())].into_iter().collect();
    if is("_isSection") {
        data.insert("isSection", true);
    } else if is("_isCompositeFormElement") {
        return Ok(Vec::new());
    } else {
        let runtime = form_runtime(this)?;
        let value = runtime.value(element.identifier())?;
        data.insert("value", value.clone());
        let processed = form_value::display_value(element, &value, &runtime)?;
        data.insert("processedValue", processed);
        let is_multi_value =
            matches!(value, Value::Array(_)) || ObjectStorage::from_value(&value).is_some();
        data.insert("isMultiValue", is_multi_value);
    }
    let name = value_to_string(&this.argument("as"))?;
    let variables: Array = [(name.as_str(), data)].into_iter().collect();
    let context = this.rendering_context();
    let global = context.variable_provider();
    context.set_variable_provider(Rc::new(ScopedVariableProvider::new(
        global.clone(),
        StandardVariableProvider::from_array(variables),
    )));
    let content = this.render_children();
    context.set_variable_provider(global);
    value_to_bytes(&content?)
}

impl ViewHelper for RenderFormValue {
    fn class_name(&self) -> &str {
        RENDER_FORM_VALUE
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        required(arguments, "renderable", RENDERABLE)?;
        with_default(arguments, "as", "string", "formValue")
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        match target(this, "renderable")? {
            Target::Renderable(element) => render_value(this, &element).map(Value::String),
            Target::Runtime(_) => Ok("".into()),
        }
    }
}

/// `formvh:renderAllFormValues`: the values of all elements in a page, section or form.
pub(super) struct RenderAllFormValues;

impl ViewHelper for RenderAllFormValues {
    fn class_name(&self) -> &str {
        class!("ViewHelpers\\RenderAllFormValuesViewHelper")
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        required(arguments, "renderable", ROOT_RENDERABLE)?;
        with_default(arguments, "as", "string", "formValue")
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let renderable = match target(this, "renderable")? {
            Target::Renderable(renderable) => renderable,
            Target::Runtime(runtime) => {
                return Err(Exception::invalid_argument_value(
                    format!(
                        "The argument \"renderable\" was registered with type \"{RENDERABLE}\", but is of type \"{}\" in view helper \"{RENDER_FORM_VALUE}\".",
                        typo3_php::Object::class_name(&*runtime)
                    ),
                    1256475113,
                ));
            }
        };
        let elements = match renderable.is_composite() {
            true => renderable.renderables_recursively(),
            false => vec![renderable],
        };
        let mut html = Vec::new();
        for element in elements {
            html.extend(render_value(this, &element)?);
        }
        Ok(Value::String(html))
    }
}
