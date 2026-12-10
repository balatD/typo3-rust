//! `TemplateView`: renders templates with layouts, sections and partials.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use typo3_php::{Array, Value};

use crate::context::RenderingContext;
use crate::error::{
    Exception, INVALID_ARGUMENT_VALUE_EXCEPTION, INVALID_SECTION_EXCEPTION,
    INVALID_TEMPLATE_RESOURCE_EXCEPTION, MISSING_ARGUMENT_EXCEPTION, PASSTHROUGH_SOURCE_EXCEPTION,
    Result, VIEW_EXCEPTION,
};
use crate::parser::ParsingState;
use crate::php;
use crate::variables::VariableProvider;
use crate::view_helper::{ArgumentProcessor, ViewRenderer};

/// The class `SectionViewHelper` registers its rendering flag under.
pub const SECTION_VIEW_HELPER: &str = "TYPO3Fluid\\Fluid\\ViewHelpers\\SectionViewHelper";

#[derive(Clone, Copy, PartialEq, Eq)]
enum RenderingType {
    Template,
    Partial,
    Layout,
}

#[derive(Clone)]
struct StackEntry {
    kind: RenderingType,
    template: Rc<ParsingState>,
    context: RenderingContext,
}

struct ViewState {
    base: RefCell<RenderingContext>,
    stack: RefCell<Vec<StackEntry>>,
    this: Weak<ViewState>,
}

/// `TemplateView`.
#[derive(Clone)]
pub struct TemplateView(Rc<ViewState>);

impl TemplateView {
    /// `new TemplateView($context)`; without a context, a new one with controller and action
    /// `Default`.
    pub fn new(context: Option<RenderingContext>) -> Self {
        let context = context.unwrap_or_else(|| {
            let context = RenderingContext::default();
            context.set_controller_name("Default");
            context.set_controller_action(Some("Default"));
            context
        });
        let view = TemplateView(Rc::new_cyclic(|this| ViewState {
            base: RefCell::new(context.clone()),
            stack: RefCell::new(Vec::new()),
            this: this.clone(),
        }));
        view.set_rendering_context(context);
        view
    }

    pub fn rendering_context(&self) -> RenderingContext {
        self.0.base.borrow().clone()
    }

    /// `setRenderingContext()`: also registers this view in the context's container.
    pub fn set_rendering_context(&self, context: RenderingContext) {
        *self.0.base.borrow_mut() = context.clone();
        let this: Weak<dyn ViewRenderer> = self.0.this.clone();
        context.view_helper_variable_container().set_view(this);
    }

    /// `assign()`.
    pub fn assign(&self, key: &str, value: impl Into<Value>) -> Result<&Self> {
        self.rendering_context()
            .variable_provider()
            .add(key.as_bytes(), value.into())?;
        Ok(self)
    }

    /// `assignMultiple()`.
    pub fn assign_multiple(&self, values: &Array) -> Result<&Self> {
        let provider = self.rendering_context().variable_provider();
        for (key, value) in values.iter() {
            provider.add(&php::to_string(&key.to_value())?, value.clone())?;
        }
        Ok(self)
    }

    /// `render($actionName)`.
    pub fn render(&self, action: Option<&str>) -> Result<Value> {
        self.0.render(action)
    }

    /// `renderSection()`.
    pub fn render_section(
        &self,
        name: &[u8],
        variables: Array,
        ignore_unknown: bool,
    ) -> Result<Value> {
        self.0.render_section_impl(name, variables, ignore_unknown)
    }

    /// `renderPartial()`.
    pub fn render_partial(
        &self,
        partial: &[u8],
        section: Option<&[u8]>,
        variables: Array,
        ignore_unknown: bool,
    ) -> Result<Value> {
        self.0
            .render_partial_impl(partial, section, variables, ignore_unknown)
    }
}

fn passthrough(error: &Exception) -> Option<Value> {
    error
        .is_a(PASSTHROUGH_SOURCE_EXCEPTION)
        .then(|| Value::String(error.source().unwrap_or_default().to_vec()))
}

impl ViewState {
    fn current_rendering_type(&self) -> RenderingType {
        self.stack
            .borrow()
            .last()
            .map_or(RenderingType::Template, |entry| entry.kind)
    }

    fn current_rendering_context(&self) -> RenderingContext {
        self.stack
            .borrow()
            .last()
            .map_or_else(|| self.base.borrow().clone(), |entry| entry.context.clone())
    }

    fn start_rendering(
        &self,
        kind: RenderingType,
        template: Rc<ParsingState>,
        context: RenderingContext,
    ) {
        context.set_original_template_path(template.original_template_path.as_deref());
        self.stack.borrow_mut().push(StackEntry {
            kind,
            template,
            context,
        });
    }

    fn stop_rendering(&self) {
        self.stack.borrow_mut().pop();
    }

    fn current_parsed_template(&self) -> Result<Rc<ParsingState>> {
        if let Some(entry) = self.stack.borrow().last() {
            return Ok(entry.template.clone());
        }
        let context = self.current_rendering_context();
        let paths = context.template_paths();
        let controller = context.controller_name();
        let action = context.controller_action();
        let identifier = paths.template_identifier(Some(&controller), action.as_deref())?;
        let original = paths.resolve_template_file_for_controller_and_action_and_format(
            &controller,
            action.as_deref().unwrap_or_default(),
            None,
            false,
        )?;
        context.template_parser().get_or_parse_and_store_template(
            &context,
            &identifier,
            || {
                context
                    .template_paths()
                    .template_source(Some(&controller), action.as_deref())
            },
            original.as_deref(),
        )
    }

    fn render(&self, action: Option<&str>) -> Result<Value> {
        let context = self.current_rendering_context();
        if let Some(action) = action.filter(|a| !a.is_empty() && *a != "0") {
            context.set_controller_action(Some(action));
        }
        let template = match self.current_parsed_template() {
            Ok(template) => template,
            Err(error) => return passthrough(&error).ok_or(error),
        };
        if !template.has_layout() {
            self.start_rendering(RenderingType::Template, template.clone(), context.clone());
            if let Err(error) = self.process_and_validate_template_variables(
                &template,
                &*context.variable_provider(),
                &*context.argument_processor(),
            ) {
                if error.is_a(VIEW_EXCEPTION) {
                    return Ok(Value::String(
                        context.error_handler().handle_view_error(error)?,
                    ));
                }
                return Err(error);
            }
            let output = template.render(&context)?;
            self.stop_rendering();
            return Ok(output);
        }
        let layout_name = php::to_string(&template.layout_name(&context)?)?;
        let layout_name = String::from_utf8_lossy(&layout_name).into_owned();
        let layout_context = context.php_clone();
        layout_context.set_view_helper_resolver(context.view_helper_resolver().get_scoped_copy());
        let parsed = (|| -> Result<Rc<ParsingState>> {
            let paths = layout_context.template_paths();
            let identifier = paths.layout_identifier(&layout_name)?;
            let original = paths.layout_path_and_filename(&layout_name)?;
            layout_context
                .template_parser()
                .get_or_parse_and_store_template(
                    &layout_context,
                    &identifier,
                    || layout_context.template_paths().layout_source(&layout_name),
                    Some(&original),
                )
        })();
        let layout = match parsed {
            Ok(layout) => layout,
            Err(error) => return passthrough(&error).ok_or(error),
        };
        self.start_rendering(RenderingType::Layout, template, layout_context.clone());
        layout_context.set_original_template_path(layout.original_template_path.as_deref());
        if let Err(error) = self.process_and_validate_template_variables(
            &layout,
            &*layout_context.variable_provider(),
            &*layout_context.argument_processor(),
        ) {
            if error.is_a(VIEW_EXCEPTION) {
                return Ok(Value::String(
                    layout_context.error_handler().handle_view_error(error)?,
                ));
            }
            return Err(error);
        }
        let output = layout.render(&layout_context)?;
        self.stop_rendering();
        Ok(output)
    }

    fn render_section_impl(
        &self,
        name: &[u8],
        variables: Array,
        ignore_unknown: bool,
    ) -> Result<Value> {
        let (context, next) = if self.current_rendering_type() == RenderingType::Layout {
            (self.base.borrow().clone(), RenderingType::Template)
        } else {
            let context = self.current_rendering_context().php_clone();
            context.set_variable_provider(
                context
                    .variable_provider()
                    .get_scope_copy(Value::Array(variables)),
            );
            (context, self.current_rendering_type())
        };
        let template = match self.current_parsed_template() {
            Ok(template) => template,
            Err(error) => {
                if let Some(source) = passthrough(&error) {
                    return Ok(source);
                }
                if (error.is_a(INVALID_TEMPLATE_RESOURCE_EXCEPTION)
                    || error.is_a(INVALID_SECTION_EXCEPTION))
                    && ignore_unknown
                {
                    return Ok(Value::from(""));
                }
                if error.is_a(VIEW_EXCEPTION) {
                    return Ok(Value::String(
                        context.error_handler().handle_view_error(error)?,
                    ));
                }
                return Err(error);
            }
        };
        let key = typo3_php::Key::from_bytes(name);
        let Some(section) = template.sections.get(&key).cloned() else {
            if ignore_unknown {
                return Ok(Value::from(""));
            }
            let error = Exception::new(
                INVALID_SECTION_EXCEPTION,
                format!(
                    "Section \"{}\" does not exist.",
                    String::from_utf8_lossy(name)
                ),
                0,
            );
            return Ok(Value::String(
                context.error_handler().handle_view_error(error)?,
            ));
        };
        context.view_helper_variable_container().add(
            SECTION_VIEW_HELPER,
            "isCurrentlyRenderingSection",
            Value::Bool(true),
        );
        self.start_rendering(next, template, context.clone());
        let output = crate::node::evaluate(&section, &context)?;
        self.stop_rendering();
        Ok(output)
    }

    fn render_partial_impl(
        &self,
        partial: &[u8],
        section: Option<&[u8]>,
        variables: Array,
        ignore_unknown: bool,
    ) -> Result<Value> {
        let paths = self.base.borrow().template_paths();
        let context = self.current_rendering_context().php_clone();
        context.set_view_helper_resolver(context.view_helper_resolver().get_scoped_copy());
        let name = String::from_utf8_lossy(partial).into_owned();
        let parsed = (|| -> Result<Rc<ParsingState>> {
            let identifier = paths.partial_identifier(&name)?;
            let original = paths.partial_path_and_filename(&name)?;
            context.template_parser().get_or_parse_and_store_template(
                &context,
                &identifier,
                || context.template_paths().partial_source(&name),
                Some(&original),
            )
        })();
        let template = match parsed {
            Ok(template) => template,
            Err(error) => {
                if let Some(source) = passthrough(&error) {
                    return Ok(source);
                }
                if (error.is_a(INVALID_TEMPLATE_RESOURCE_EXCEPTION)
                    || error.is_a(INVALID_SECTION_EXCEPTION))
                    && ignore_unknown
                {
                    return Ok(Value::from(""));
                }
                if error.is_a(VIEW_EXCEPTION) {
                    return Ok(Value::String(
                        context.error_handler().handle_view_error(error)?,
                    ));
                }
                return Err(error);
            }
        };
        context.set_variable_provider(
            context
                .variable_provider()
                .get_scope_copy(Value::Array(variables.clone())),
        );
        self.start_rendering(RenderingType::Partial, template.clone(), context.clone());
        let output = match section {
            Some(section) => self.render_section_impl(section, variables, ignore_unknown)?,
            None => {
                if let Err(error) = self.process_and_validate_template_variables(
                    &template,
                    &*context.variable_provider(),
                    &*context.argument_processor(),
                ) {
                    if error.is_a(VIEW_EXCEPTION) {
                        return Ok(Value::String(
                            context.error_handler().handle_view_error(error)?,
                        ));
                    }
                    return Err(error);
                }
                template.render(&context)?
            }
        };
        self.stop_rendering();
        Ok(output)
    }

    /// `processAndValidateTemplateVariables()`: declared template arguments.
    fn process_and_validate_template_variables(
        &self,
        template: &ParsingState,
        provider: &dyn VariableProvider,
        processor: &dyn ArgumentProcessor,
    ) -> Result<()> {
        let label = match self.current_rendering_type() {
            RenderingType::Partial => "partial",
            RenderingType::Template => "template",
            RenderingType::Layout => "layout",
        };
        for definition in template.argument_definitions.values() {
            let name = definition.name.as_bytes();
            if provider.exists(name) {
                let value = processor.process(provider.get(name)?, definition)?;
                if !processor.is_valid(&value, definition) {
                    return Err(Exception::new(
                        INVALID_ARGUMENT_VALUE_EXCEPTION,
                        format!(
                            "The argument \"{}\" for {label} \"{}\" is registered with type \"{}\", but the provided value is of type \"{}\".",
                            definition.name,
                            template.identifier,
                            definition.type_,
                            php::type_or_class(&value)
                        ),
                        1746637333,
                    ));
                }
                provider.add(name, value)?;
            } else if definition.required {
                return Err(Exception::new(
                    MISSING_ARGUMENT_EXCEPTION,
                    format!(
                        "The argument \"{}\" for {label} \"{}\" is required, but was not provided.",
                        definition.name, template.identifier
                    ),
                    1746637334,
                ));
            } else {
                provider.add(name, definition.default.clone())?;
            }
        }
        Ok(())
    }
}

impl ViewRenderer for ViewState {
    fn render_section(
        &self,
        section: &[u8],
        variables: Array,
        ignore_unknown: bool,
    ) -> Result<Value> {
        self.render_section_impl(section, variables, ignore_unknown)
    }

    fn render_partial(
        &self,
        partial: &[u8],
        section: Option<&[u8]>,
        variables: Array,
        ignore_unknown: bool,
    ) -> Result<Value> {
        self.render_partial_impl(partial, section, variables, ignore_unknown)
    }
}
