//! `f:transform.html` for the texts of the backend: markup with links is left out.

use std::rc::Rc;

use typo3_fluid::view_helper::{ArgumentDefinition, ArgumentDefinitions};
use typo3_fluid::{Invocation, ViewHelper, ViewHelperRegistry};
use typo3_php::Value;

use crate::php::to_string;

const CLASS: &str = "TYPO3\\CMS\\Fluid\\ViewHelpers\\Transform\\HtmlViewHelper";

pub(crate) fn register(registry: &ViewHelperRegistry) {
    registry.register(CLASS, || Rc::new(Html) as Rc<dyn ViewHelper>);
}

struct Html;

impl ViewHelper for Html {
    fn class_name(&self) -> &str {
        CLASS
    }

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> typo3_fluid::Result<()> {
        let description = "comma separated list of node attributes to be considered";
        arguments.register(
            ArgumentDefinition::new("selector", "string", description).default("a.href"),
        )?;
        let description =
            "behavior on failure, either `removeTag`, `removeAttr`, `removeEnclosure` or `null`";
        arguments.register(
            ArgumentDefinition::new("onFailure", "string", description).default("removeEnclosure"),
        )?;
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
        if to_string(&this.argument("selector")) != "a.href"
            || content.to_ascii_lowercase().contains("href")
        {
            return Err(typo3_fluid_typo3::unsupported(
                "f:transform.html with links",
            ));
        }
        let (document, fragment) = typo3_html::html5::parse_fragment(content.as_bytes())
            .map_err(|error| super::sanitize::fluid_error(error.into()))?;
        let html = typo3_html::html5::save_html(&document, fragment);
        Ok(Value::from(String::from_utf8_lossy(&html).into_owned()))
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}
