//! The ViewHelpers of `sysext/fluid` that need Extbase: forms and links to actions. They replace
//! the ones of `typo3-fluid-typo3`, which know no Extbase request.

mod action;
mod field;
mod form;
mod select;

use std::rc::Rc;

use typo3_fluid::view_helper::ArgumentDefinitions;
use typo3_fluid::{ArgumentDefinition, Exception, Invocation, ViewHelper, ViewHelperRegistry};
use typo3_php::Value;

use crate::Extbase;
use crate::mvc::Request;

type Result<T> = typo3_fluid::Result<T>;

/// Attribute of the rendering contexts of Extbase views.
pub(crate) struct ExtbaseView {
    pub extbase: Rc<Extbase>,
    pub request: Rc<Request>,
}

impl ExtbaseView {
    fn of(this: &Invocation) -> Option<Rc<Self>> {
        this.rendering_context().attribute::<Self>()
    }

    /// `getRequest()` of the form ViewHelpers.
    fn for_form(this: &Invocation) -> Result<Rc<Self>> {
        Self::of(this).ok_or_else(|| {
            runtime(
                "Form ViewHelpers are Extbase specific and need an Extbase Request to work",
                1663617170,
            )
        })
    }
}

fn runtime(message: impl Into<String>, code: i64) -> Exception {
    Exception::new("RuntimeException", message, code)
}

fn string(value: &Value) -> Result<String> {
    typo3_fluid_typo3::php::value_to_string(value)
}

/// An argument as string, `None` when it is null.
fn optional(this: &Invocation, name: &str) -> Result<Option<String>> {
    match this.argument(name) {
        Value::Null => Ok(None),
        value => string(&value).map(Some),
    }
}

fn argument(arguments: &mut ArgumentDefinitions, name: &str, type_: &str) -> Result<()> {
    arguments.register(ArgumentDefinition::new(name, type_, name))?;
    Ok(())
}

fn argument_default(
    arguments: &mut ArgumentDefinitions,
    name: &str,
    type_: &str,
    default: impl Into<Value>,
) -> Result<()> {
    arguments.register(ArgumentDefinition::new(name, type_, name).default(default))?;
    Ok(())
}

fn argument_required(arguments: &mut ArgumentDefinitions, name: &str, type_: &str) -> Result<()> {
    arguments.register(ArgumentDefinition::new(name, type_, name).required())?;
    Ok(())
}

/// What `AbstractTagBasedViewHelper` does for a ViewHelper with a `tag: TagBased` field.
macro_rules! tag_based {
    ($class:literal) => {
        fn class_name(&self) -> &str {
            $class
        }

        fn as_any(&self) -> &dyn std::any::Any {
            self
        }

        fn validate_additional_arguments(
            &self,
            _node: &typo3_fluid::node::ViewHelperNode,
            _arguments: &[typo3_php::Key],
        ) -> Result<()> {
            Ok(())
        }

        fn handle_additional_arguments(
            &self,
            _this: &Invocation,
            arguments: typo3_php::Array,
        ) -> Result<()> {
            self.tag.handle_additional_arguments(arguments);
            Ok(())
        }

        fn initialize(&self, this: &Invocation) -> Result<()> {
            self.tag.initialize(this)
        }

        fn escape_output(&self) -> bool {
            false
        }
    };
}
use tag_based;

/// Registers the ViewHelpers.
pub(crate) fn register(registry: &ViewHelperRegistry) {
    fn add<V: ViewHelper + 'static>(registry: &ViewHelperRegistry, create: fn() -> V) {
        let class = create().class_name().to_owned();
        registry.register(&class, move || Rc::new(create()) as Rc<dyn ViewHelper>);
    }
    add(registry, action::LinkAction::default);
    add(registry, action::UriAction::default);
    add(registry, action::ActionMenuItem::default);
    add(registry, form::Form::default);
    add(registry, form::ValidationResults::default);
    add(registry, field::Button::default);
    add(registry, field::Checkbox::default);
    add(registry, field::Hidden::default);
    add(registry, field::Password::default);
    add(registry, field::Radio::default);
    add(registry, field::Submit::default);
    add(registry, field::Textarea::default);
    add(registry, field::Textfield::default);
    add(registry, field::Upload::default);
    add(registry, field::UploadDeleteCheckbox::default);
    add(registry, select::Select::default);
}
