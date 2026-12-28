//! `FluidFormRenderer`: the page of a form with its templates.

use std::rc::Rc;

use typo3_extbase::Result;
use typo3_extbase::mvc::attach_request;
use typo3_fluid::TemplateView;
use typo3_fluid_typo3::context::TemplatePathsArray;
use typo3_fluid_typo3::php::{to_int, value_to_string};
use typo3_php::Array;

use crate::array::isset;
use crate::event::BeforeRenderableIsRenderedEvent;
use crate::model::rendering_exception;
use crate::runtime::FormRuntime;
use crate::view_helpers::RENDER_RENDERABLE;

type Paths = Vec<(i64, String)>;

/// The root paths of an option that has to be there; `target` ends the message.
fn root_paths(options: &Array, name: &str, code: i64, target: &str) -> Result<Paths> {
    let Some(typo3_php::Value::Array(paths)) = isset(options, name) else {
        return Err(rendering_exception(
            code,
            format!("The option {name} must be set for {target}"),
        ));
    };
    self::paths(paths)
}

pub(crate) fn paths(paths: &Array) -> Result<Paths> {
    let paths = paths
        .iter()
        .map(|(key, path)| Ok((to_int(&key.to_value()), value_to_string(path)?)));
    paths.collect()
}

/// The three root paths of a form or finisher, whose exceptions have codes in this order.
pub(crate) fn template_paths(
    options: &Array,
    codes: [i64; 3],
    target: &str,
) -> Result<TemplatePathsArray> {
    Ok(TemplatePathsArray {
        template_root_paths: root_paths(options, "templateRootPaths", codes[0], target)?,
        layout_root_paths: root_paths(options, "layoutRootPaths", codes[1], target)?,
        partial_root_paths: root_paths(options, "partialRootPaths", codes[2], target)?,
    })
}

/// A view with the variable "form" and the runtime for the ViewHelpers of the form framework.
pub(crate) fn view(runtime: &Rc<FormRuntime>, paths: &TemplatePathsArray) -> Result<TemplateView> {
    let services = runtime.extbase().services();
    let context = services.fluid().create(paths, Some(services.request()));
    attach_request(runtime.extbase(), &runtime.request(), &context)?;
    context.view_helper_variable_container().add_or_update(
        RENDER_RENDERABLE,
        "formRuntime",
        runtime.to_value(),
    );
    let view = TemplateView::new(Some(context));
    view.assign("form", runtime.to_value())?;
    Ok(view)
}

pub(crate) fn render(runtime: &Rc<FormRuntime>) -> Result<String> {
    let form = runtime.form().root();
    let target = format!("renderable \"{}\"", form.r#type());
    let codes = [1480293084, 1480293085, 1480293086];
    let paths = template_paths(&form.rendering_options(), codes, &target)?;
    let view = view(runtime, &paths)?;
    runtime
        .extbase()
        .dispatch(|| BeforeRenderableIsRenderedEvent {
            renderable: form.clone().into(),
            form_runtime: runtime.clone(),
        })?;
    Ok(value_to_string(&view.render(Some(&form.template_name()))?)?)
}
