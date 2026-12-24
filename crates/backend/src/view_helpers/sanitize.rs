//! `f:sanitize.html` with the sanitizer builders of the backend request.

use std::rc::Rc;

use typo3_fluid::view_helper::{ArgumentDefinition, ArgumentDefinitions};
use typo3_fluid::{Exception, Invocation, ViewHelper, ViewHelperRegistry};
use typo3_html::{RequestContext, SanitizerBuilderFactory};
use typo3_php::Value;

use crate::php::to_string;
use crate::shell::Shell;

const CLASS: &str = "TYPO3\\CMS\\Fluid\\ViewHelpers\\Sanitize\\HtmlViewHelper";

pub(crate) fn register(shell: &Shell<'_, '_>, registry: &ViewHelperRegistry) {
    let builders = Rc::new(crate::data_handler::sanitizer_builders(shell));
    registry.register(CLASS, move || {
        Rc::new(Html {
            builders: builders.clone(),
        }) as Rc<dyn ViewHelper>
    });
}

struct Html {
    builders: Rc<(SanitizerBuilderFactory, RequestContext)>,
}

impl ViewHelper for Html {
    fn class_name(&self) -> &str {
        CLASS
    }

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> typo3_fluid::Result<()> {
        let description = "preset name or class-like name of sanitization builder";
        let build = ArgumentDefinition::new("build", "string", description).default("default");
        arguments.register(build)?;
        Ok(())
    }

    fn argument_definitions(&self) -> typo3_fluid::Result<Rc<ArgumentDefinitions>> {
        super::image::own_arguments(self)
    }

    fn escape_children(&self) -> Option<bool> {
        Some(false)
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn render(&self, this: &Invocation) -> typo3_fluid::Result<Value> {
        let content = to_string(&this.render_children()?);
        let build = to_string(&this.argument("build"));
        let (factory, context) = &*self.builders;
        let builder = match typo3_html::sanitizer::builder_of_class(&build, context) {
            Some(builder) if build.contains('\\') => builder,
            _ => factory.build(&build).map_err(fluid_error)?,
        };
        let sanitized = builder
            .build()
            .map_err(fluid_error)?
            .sanitize(content.as_bytes(), Some(CLASS))
            .map_err(|error| fluid_error(error.into()))?;
        Ok(Value::String(sanitized))
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

pub(super) fn fluid_error(error: typo3_html::Error) -> Exception {
    match error {
        typo3_html::Error::Exception {
            class,
            code,
            message,
        } => Exception::new(class, message, code),
        typo3_html::Error::Unsupported(what) => typo3_fluid_typo3::unsupported(what),
    }
}
