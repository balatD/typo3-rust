//! `core:iconForResource` of backend templates that get a folder as array: the markup of
//! `IconFactory::getIconForResource()` in the small size, rendered before the template.

use std::rc::Rc;

use typo3_fluid::view_helper::{ArgumentDefinition, ArgumentDefinitions};
use typo3_fluid::{Invocation, ViewHelper, ViewHelperRegistry};
use typo3_php::{Key, Value};

/// The key of the resource array holding the rendered icon.
pub(crate) const MARKUP: &str = "__iconForResource";

struct IconForResource;

impl IconForResource {
    const CLASS: &'static str = "TYPO3\\CMS\\Core\\ViewHelpers\\IconForResourceViewHelper";
}

impl ViewHelper for IconForResource {
    fn class_name(&self) -> &str {
        Self::CLASS
    }

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> typo3_fluid::Result<()> {
        arguments.register(ArgumentDefinition::new("resource", "mixed", "Resource").required())?;
        arguments.register(
            ArgumentDefinition::new("size", "string", "The icon size").default(Value::from("small")),
        )?;
        arguments.register(ArgumentDefinition::new("overlay", "string", "Overlay identifier"))?;
        arguments.register(
            ArgumentDefinition::new("options", "array", "Options")
                .default(Value::Array(typo3_php::Array::new())),
        )?;
        arguments.register(ArgumentDefinition::new(
            "alternativeMarkupIdentifier",
            "string",
            "Alternative markup identifier",
        ))?;
        Ok(())
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn render(&self, this: &Invocation) -> typo3_fluid::Result<Value> {
        let unsupported = |what: &str| typo3_fluid::Exception::new("Unsupported", what, 0);
        let size = crate::php::to_string(&this.argument("size"));
        if size != "small"
            || !this.argument("overlay").is_null()
            || this.argument("options").to_bool()
            || !this.argument("alternativeMarkupIdentifier").is_null()
        {
            return Err(unsupported("options of icons of FAL resources"));
        }
        match this.argument("resource") {
            Value::Array(resource) => match resource.get(&Key::from(MARKUP)) {
                Some(markup) => Ok(markup.clone()),
                None => Err(unsupported("icons of FAL resources")),
            },
            _ => Err(unsupported("icons of FAL resources")),
        }
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

/// Registers the stand-in over the stub of the registry.
pub(crate) fn register(registry: &ViewHelperRegistry) {
    registry.register(IconForResource::CLASS, || {
        Rc::new(IconForResource) as Rc<dyn ViewHelper>
    });
}
