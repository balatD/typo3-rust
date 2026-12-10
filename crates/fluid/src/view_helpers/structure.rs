//! Template structure ViewHelpers: layouts, sections, partials, template arguments, slots.

use std::rc::Rc;

use typo3_php::{Array, Key, Value};

use super::class;
use crate::context::RenderingContext;
use crate::error::{Exception, MISSING_ARGUMENT_EXCEPTION, Result};
use crate::node::{Node, NodeRef, ViewHelperNode, evaluate};
use crate::parser::{LayoutName, ParsingState};
use crate::php;
use crate::resolver::ViewHelperRegistry;
use crate::view::SECTION_VIEW_HELPER;
use crate::view_helper::{
    ArgumentDefinition as Arg, ArgumentDefinitions, ContainerValue, Invocation, NodeArguments,
    ViewHelper,
};

/// The class the slot closures are registered under.
pub const SLOT_VIEW_HELPER: &str = "TYPO3Fluid\\Fluid\\ViewHelpers\\SlotViewHelper";

/// A slot closure in the variable container (`is_callable($slot)` upstream).
pub type SlotClosure = Rc<dyn Fn() -> Result<Value>>;

/// `new RenderingContext()` as structural ViewHelpers use it to evaluate arguments at parse time.
fn empty_context() -> RenderingContext {
    RenderingContext::new(ViewHelperRegistry::new())
}

fn evaluate_empty(node: &NodeRef) -> Result<Value> {
    evaluate(node, &empty_context())
}

/// `f:layout`.
#[derive(Default)]
pub struct Layout;

impl ViewHelper for Layout {
    class!("LayoutViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(Arg::new(
            "name",
            "string",
            "Name of layout to use. If none given, \"Default\" is used.",
        ))?;
        Ok(())
    }

    fn node_initialized(
        &self,
        _node: &NodeRef,
        arguments: &NodeArguments,
        state: &mut ParsingState,
    ) -> Result<()> {
        state.layout_name = Some(match arguments.get(&Key::from("name")) {
            Some(name) => LayoutName::Node(name.clone()),
            None => LayoutName::Name("Default".into()),
        });
        Ok(())
    }

    fn render(&self, _this: &Invocation) -> Result<Value> {
        Ok(Value::from(""))
    }
}

/// `f:section`.
#[derive(Default)]
pub struct Section;

impl ViewHelper for Section {
    class!("SectionViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(Arg::new("name", "string", "Name of the section").required())?;
        Ok(())
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn node_initialized(
        &self,
        node: &NodeRef,
        arguments: &NodeArguments,
        state: &mut ParsingState,
    ) -> Result<()> {
        let name = match arguments.get(&Key::from("name")) {
            Some(name) => evaluate_empty(name)?,
            None => {
                php::warning("Undefined array key \"name\"");
                return Err(Exception::new(
                    "Error",
                    "Call to a member function evaluate() on null",
                    0,
                ));
            }
        };
        let key = php::with(|w| typo3_php::php::array_key(&name, w))?;
        state.sections.insert(key, node.clone());
        Ok(())
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let container = this.rendering_context().view_helper_variable_container();
        if container.exists(SECTION_VIEW_HELPER, "isCurrentlyRenderingSection") {
            container.remove(SECTION_VIEW_HELPER, "isCurrentlyRenderingSection");
            return this.render_children();
        }
        Ok(Value::from(""))
    }
}

/// `f:render`.
#[derive(Default)]
pub struct Render;

impl ViewHelper for Render {
    class!("RenderViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(Arg::new(
            "section",
            "string",
            "Section to render - combine with partial to render section in partial",
        ))?;
        arguments.register(Arg::new(
            "partial",
            "string",
            "Partial to render, with or without section",
        ))?;
        arguments.register(Arg::new(
            "delegate",
            "string",
            "Optional PHP class name of a permanent, included-in-app ParsedTemplateInterface implementation to override partial/section",
        ))?;
        arguments.register(
            Arg::new(
                "arguments",
                "array",
                "Array of variables to be transferred. Use {_all} for all variables",
            )
            .default(Value::Array(Array::new())),
        )?;
        arguments.register(
            Arg::new(
                "optional",
                "boolean",
                "If true, considers the *section* optional. Partial never is.",
            )
            .default(false),
        )?;
        arguments.register(Arg::new(
            "default",
            "mixed",
            "Value (usually string) to be displayed if the section or partial does not exist",
        ))?;
        arguments.register(Arg::new(
            "contentAs",
            "string",
            "If used, renders the child content and adds it as a template variable with this name for use in the partial/section",
        ))?;
        Ok(())
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let section = this.argument("section");
        let partial = this.argument("partial");
        let mut variables = typo3_php::operators::to_array(&this.argument("arguments"));
        let optional = this.argument("optional").to_bool();
        let delegate = this.argument("delegate");
        let mut tag_content = Value::Null;
        if this.argument("contentAs").to_bool() {
            tag_content = this.render_children()?;
            let key = php::with(|w| typo3_php::php::array_key(&this.argument("contentAs"), w))?;
            variables.insert(key, tag_content.clone());
        }
        let context = this.rendering_context();
        let Some(view) = context.view_helper_variable_container().view() else {
            return Err(Exception::view_helper(
                "The f:render ViewHelper was used in a context where the ViewHelperVariableContainer does not contain a reference to the View. Normally this is taken care of by the TemplateView, so most likely this error is because you overrode AbstractTemplateView->setRenderingContext() and did not call $renderingContext->getViewHelperVariableContainer()->setView($this). This is an issue you must fix in your code as f:render is fully unable to render anything without a View.",
                0,
            ));
        };
        let mut content = Value::from("");
        if !delegate.is_null() {
            return Err(Exception::invalid_argument_value(
                format!(
                    "Cannot render {} - must implement ParsedTemplateInterface!",
                    String::from_utf8_lossy(&php::to_string(&delegate)?)
                ),
                0,
            ));
        } else if !partial.is_null() {
            let section = if section.is_null() {
                None
            } else {
                Some(php::to_string(&section)?)
            };
            content = view.render_partial(
                &php::to_string(&partial)?,
                section.as_deref(),
                variables,
                optional,
            )?;
        } else if !section.is_null() {
            content = view.render_section(&php::to_string(&section)?, variables, optional)?;
        } else if !optional {
            return Err(Exception::new(
                MISSING_ARGUMENT_EXCEPTION,
                "ViewHelper f:render called without either argument section, partial or delegate and optional flag is false",
                0,
            ));
        }
        if matches!(&content, Value::String(s) if s.is_empty()) {
            let default = this.argument("default");
            content = if default.to_bool() {
                default
            } else if tag_content.to_bool() {
                tag_content
            } else {
                this.render_children()?
            };
        }
        Ok(content)
    }
}

/// `f:argument`.
#[derive(Default)]
pub struct Argument;

impl ViewHelper for Argument {
    class!("ArgumentViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments
            .register(Arg::new("name", "string", "name of the template argument").required())?;
        arguments
            .register(Arg::new("type", "string", "type of the template argument").required())?;
        arguments.register(Arg::new(
            "description",
            "string",
            "description of the template argument",
        ))?;
        arguments.register(
            Arg::new(
                "optional",
                "boolean",
                "true if the defined argument should be optional",
            )
            .default(false),
        )?;
        arguments.register(Arg::new(
            "default",
            "mixed",
            "default value for optional argument",
        ))?;
        Ok(())
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn node_initialized(
        &self,
        _node: &NodeRef,
        arguments: &NodeArguments,
        state: &mut ParsingState,
    ) -> Result<()> {
        let context = empty_context();
        let mut evaluated = Array::new();
        for (key, node) in arguments {
            evaluated.insert(key.clone(), evaluate(node, &context)?);
        }
        let get = |name: &str| evaluated.get(&Key::from(name)).cloned();
        let name = String::from_utf8_lossy(&php::to_string(&get("name").unwrap_or(Value::Null))?)
            .into_owned();
        if state.has_view_helper_node_in_stack() {
            return Err(Exception::parser(
                format!(
                    "Template argument \"{name}\" needs to be defined at the root level of the template, not within a ViewHelper."
                ),
                1744908510,
            ));
        }
        let key = Key::from(name.as_str());
        if state.argument_definitions.contains_key(&key) {
            return Err(Exception::parser(
                format!("Template argument \"{name}\" has been defined multiple times."),
                1744908509,
            ));
        }
        let default = get("default");
        let optional = get("optional").is_some_and(|v| v.to_bool()) || default.is_some();
        let description = match get("description") {
            Some(d) => String::from_utf8_lossy(&php::to_string(&d)?).into_owned(),
            None => String::new(),
        };
        let type_ = String::from_utf8_lossy(&php::to_string(&get("type").unwrap_or(Value::Null))?)
            .into_owned();
        let definition = Arg {
            name: name.clone(),
            type_,
            description,
            required: !optional,
            default: default.unwrap_or(Value::Null),
            escape: None,
        };
        definition.validate()?;
        state.argument_definitions.insert(key, definition);
        Ok(())
    }

    fn render(&self, _this: &Invocation) -> Result<Value> {
        Ok(Value::from(""))
    }
}

/// `f:slot`.
#[derive(Default)]
pub struct Slot;

impl ViewHelper for Slot {
    class!("SlotViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(
            Arg::new(
                "name",
                "string",
                "Name of the slot, can be omitted for default slot",
            )
            .default("default"),
        )?;
        Ok(())
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn node_initialized(
        &self,
        _node: &NodeRef,
        arguments: &NodeArguments,
        state: &mut ParsingState,
    ) -> Result<()> {
        let name = match arguments.get(&Key::from("name")) {
            Some(name) => {
                String::from_utf8_lossy(&php::to_string(&evaluate_empty(name)?)?).into_owned()
            }
            None => "default".to_owned(),
        };
        if !state.available_slots.contains(&name) {
            state.available_slots.push(name);
        }
        Ok(())
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let name = php::to_string(&this.argument("name"))?;
        let container = this.rendering_context().view_helper_variable_container();
        let entry = container.get_entry(SLOT_VIEW_HELPER, &String::from_utf8_lossy(&name));
        if let Some(ContainerValue::Any(any)) = entry
            && let Some(slot) = any.downcast_ref::<SlotClosure>()
        {
            return Ok(Value::String(php::to_string(&slot()?)?));
        }
        Ok(Value::Null)
    }
}

/// `f:fragment`.
#[derive(Default)]
pub struct Fragment;

impl ViewHelper for Fragment {
    class!("FragmentViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(
            Arg::new("name", "string", "Name of the slot that should be filled").default("default"),
        )?;
        Ok(())
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn node_initialized(
        &self,
        _node: &NodeRef,
        _arguments: &NodeArguments,
        state: &mut ParsingState,
    ) -> Result<()> {
        let parent = state.node_from_stack()?;
        let is_component = matches!(&*parent, Node::ViewHelper(vh)
            if vh.view_helper().as_any().is::<crate::component::ComponentAdapter>());
        if !is_component {
            return Err(Exception::parser(
                "Fragments can only be used as a direct descendent of components.",
                1750865702,
            ));
        }
        Ok(())
    }

    fn render(&self, _this: &Invocation) -> Result<Value> {
        Ok(Value::from(""))
    }
}

/// `TemplateStructurePlaceholderViewHelper`.
#[derive(Default)]
pub struct Placeholder;

impl ViewHelper for Placeholder {
    fn class_name(&self) -> &str {
        crate::resolver::PLACEHOLDER_CLASS
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn validate_additional_arguments(
        &self,
        _node: &ViewHelperNode,
        _arguments: &[Key],
    ) -> Result<()> {
        Ok(())
    }

    fn render(&self, _this: &Invocation) -> Result<Value> {
        Ok(Value::from(""))
    }
}
