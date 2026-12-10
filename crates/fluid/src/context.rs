//! `RenderingContext` and the error handlers.

use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use crate::error::{Exception, INVALID_SECTION_EXCEPTION, Result};
use crate::expression::{ExpressionNodeType, default_expression_node_types};
use crate::parser::{
    Configuration, TemplateParser, TemplateProcessor, default_template_processors,
};
use crate::resolver::{ViewHelperRegistry, ViewHelperResolver};
use crate::template_paths::TemplatePaths;
use crate::variables::{StandardVariableProvider, VariableProvider};
use crate::view_helper::{ArgumentProcessor, StrictArgumentProcessor, ViewHelperVariableContainer};

/// `ErrorHandlerInterface`: decides whether errors are thrown or rendered as text.
pub trait ErrorHandler {
    fn handle_parser_error(&self, error: Exception) -> Result<Vec<u8>>;
    fn handle_expression_error(&self, error: Exception) -> Result<Vec<u8>>;
    fn handle_view_helper_error(
        &self,
        error: Exception,
        original_template_path: Option<&str>,
    ) -> Result<Vec<u8>>;
    fn handle_compiler_error(&self, error: Exception) -> Result<Vec<u8>>;
    fn handle_view_error(&self, error: Exception) -> Result<Vec<u8>>;
}

/// `StandardErrorHandler`: rethrows, appending the template path to ViewHelper errors.
pub struct StandardErrorHandler;

impl ErrorHandler for StandardErrorHandler {
    fn handle_parser_error(&self, error: Exception) -> Result<Vec<u8>> {
        Err(error)
    }

    fn handle_expression_error(&self, error: Exception) -> Result<Vec<u8>> {
        Err(error)
    }

    fn handle_view_helper_error(
        &self,
        error: Exception,
        original_template_path: Option<&str>,
    ) -> Result<Vec<u8>> {
        match original_template_path {
            Some(path) => {
                let message = format!("{} -> {path}", error.message);
                Err(error.with_message(message))
            }
            None => Err(error),
        }
    }

    fn handle_compiler_error(&self, _error: Exception) -> Result<Vec<u8>> {
        Ok(Vec::new())
    }

    fn handle_view_error(&self, error: Exception) -> Result<Vec<u8>> {
        Err(error)
    }
}

/// `TolerantErrorHandler`: renders errors into the output.
pub struct TolerantErrorHandler;

impl ErrorHandler for TolerantErrorHandler {
    fn handle_parser_error(&self, error: Exception) -> Result<Vec<u8>> {
        Ok(format!("Parser error: {} Offending code: ", error.message).into_bytes())
    }

    fn handle_expression_error(&self, error: Exception) -> Result<Vec<u8>> {
        Ok(format!("Invalid expression: {}", error.message).into_bytes())
    }

    fn handle_view_helper_error(
        &self,
        error: Exception,
        _original_template_path: Option<&str>,
    ) -> Result<Vec<u8>> {
        Ok(format!("ViewHelper error: {} - Offending code: ", error.message).into_bytes())
    }

    fn handle_compiler_error(&self, _error: Exception) -> Result<Vec<u8>> {
        Ok(Vec::new())
    }

    fn handle_view_error(&self, error: Exception) -> Result<Vec<u8>> {
        if error.is_a(INVALID_SECTION_EXCEPTION) {
            return Ok(format!(
                "Section rendering error: {} Section rendering is mandatory; \"optional\" is false.",
                error.message
            )
            .into_bytes());
        }
        Ok(format!("View error: {}", error.message).into_bytes())
    }
}

type ConfigurationFactory = Rc<dyn Fn() -> Configuration>;

struct Inner {
    error_handler: RefCell<Rc<dyn ErrorHandler>>,
    variable_provider: RefCell<Rc<dyn VariableProvider>>,
    view_helper_variable_container: RefCell<Rc<ViewHelperVariableContainer>>,
    view_helper_resolver: RefCell<Rc<ViewHelperResolver>>,
    argument_processor: RefCell<Rc<dyn ArgumentProcessor>>,
    template_paths: RefCell<Rc<TemplatePaths>>,
    controller_name: RefCell<String>,
    controller_action: RefCell<Option<String>>,
    original_template_path: RefCell<Option<String>>,
    template_parser: RefCell<Rc<TemplateParser>>,
    template_processors: RefCell<Vec<Rc<dyn TemplateProcessor>>>,
    expression_node_types: RefCell<Vec<Rc<dyn ExpressionNodeType>>>,
    attributes: RefCell<HashMap<TypeId, Rc<dyn Any>>>,
    configuration_factory: RefCell<ConfigurationFactory>,
}

/// `RenderingContext`: a shared handle like the PHP object; [`RenderingContext::php_clone`]
/// is PHP's `clone`, which shares variables, container, resolver and paths but not the parser.
#[derive(Clone)]
pub struct RenderingContext(Rc<Inner>);

impl Default for RenderingContext {
    fn default() -> Self {
        Self::new(ViewHelperRegistry::standalone())
    }
}

impl RenderingContext {
    /// A context like `new RenderingContext()`, resolving ViewHelpers through `registry`.
    pub fn new(registry: Rc<ViewHelperRegistry>) -> Self {
        let factory: ConfigurationFactory = Rc::new(Configuration::with_escaping);
        Self(Rc::new(Inner {
            error_handler: RefCell::new(Rc::new(StandardErrorHandler)),
            variable_provider: RefCell::new(Rc::new(StandardVariableProvider::default())),
            view_helper_variable_container: RefCell::new(Rc::new(
                ViewHelperVariableContainer::default(),
            )),
            view_helper_resolver: RefCell::new(Rc::new(ViewHelperResolver::new(registry))),
            argument_processor: RefCell::new(Rc::new(StrictArgumentProcessor)),
            template_paths: RefCell::new(Rc::new(TemplatePaths::default())),
            controller_name: RefCell::new(String::new()),
            controller_action: RefCell::new(None),
            original_template_path: RefCell::new(None),
            template_parser: RefCell::new(Rc::new(TemplateParser::new(factory()))),
            template_processors: RefCell::new(default_template_processors()),
            expression_node_types: RefCell::new(default_expression_node_types()),
            attributes: RefCell::new(HashMap::new()),
            configuration_factory: RefCell::new(factory),
        }))
    }

    /// PHP's `clone $renderingContext`.
    pub fn php_clone(&self) -> Self {
        let inner = &self.0;
        let configuration = (inner.configuration_factory.borrow())();
        Self(Rc::new(Inner {
            error_handler: RefCell::new(inner.error_handler.borrow().clone()),
            variable_provider: RefCell::new(inner.variable_provider.borrow().clone()),
            view_helper_variable_container: RefCell::new(
                inner.view_helper_variable_container.borrow().clone(),
            ),
            view_helper_resolver: RefCell::new(inner.view_helper_resolver.borrow().clone()),
            argument_processor: RefCell::new(inner.argument_processor.borrow().clone()),
            template_paths: RefCell::new(inner.template_paths.borrow().clone()),
            controller_name: RefCell::new(inner.controller_name.borrow().clone()),
            controller_action: RefCell::new(inner.controller_action.borrow().clone()),
            original_template_path: RefCell::new(inner.original_template_path.borrow().clone()),
            template_parser: RefCell::new(Rc::new(
                inner.template_parser.borrow().clone_with(configuration),
            )),
            template_processors: RefCell::new(inner.template_processors.borrow().clone()),
            expression_node_types: RefCell::new(inner.expression_node_types.borrow().clone()),
            attributes: RefCell::new(inner.attributes.borrow().clone()),
            configuration_factory: RefCell::new(inner.configuration_factory.borrow().clone()),
        }))
    }

    pub fn ptr_eq(&self, other: &RenderingContext) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }

    pub fn error_handler(&self) -> Rc<dyn ErrorHandler> {
        self.0.error_handler.borrow().clone()
    }

    pub fn set_error_handler(&self, handler: Rc<dyn ErrorHandler>) {
        *self.0.error_handler.borrow_mut() = handler;
    }

    pub fn variable_provider(&self) -> Rc<dyn VariableProvider> {
        self.0.variable_provider.borrow().clone()
    }

    pub fn set_variable_provider(&self, provider: Rc<dyn VariableProvider>) {
        *self.0.variable_provider.borrow_mut() = provider;
    }

    pub fn view_helper_variable_container(&self) -> Rc<ViewHelperVariableContainer> {
        self.0.view_helper_variable_container.borrow().clone()
    }

    pub fn set_view_helper_variable_container(&self, container: Rc<ViewHelperVariableContainer>) {
        *self.0.view_helper_variable_container.borrow_mut() = container;
    }

    pub fn view_helper_resolver(&self) -> Rc<ViewHelperResolver> {
        self.0.view_helper_resolver.borrow().clone()
    }

    pub fn set_view_helper_resolver(&self, resolver: Rc<ViewHelperResolver>) {
        *self.0.view_helper_resolver.borrow_mut() = resolver;
    }

    pub fn argument_processor(&self) -> Rc<dyn ArgumentProcessor> {
        self.0.argument_processor.borrow().clone()
    }

    pub fn set_argument_processor(&self, processor: Rc<dyn ArgumentProcessor>) {
        *self.0.argument_processor.borrow_mut() = processor;
    }

    pub fn template_paths(&self) -> Rc<TemplatePaths> {
        self.0.template_paths.borrow().clone()
    }

    pub fn set_template_paths(&self, paths: Rc<TemplatePaths>) {
        *self.0.template_paths.borrow_mut() = paths;
    }

    pub fn controller_name(&self) -> String {
        self.0.controller_name.borrow().clone()
    }

    pub fn set_controller_name(&self, name: &str) {
        *self.0.controller_name.borrow_mut() = name.to_owned();
    }

    pub fn controller_action(&self) -> Option<String> {
        self.0.controller_action.borrow().clone()
    }

    pub fn set_controller_action(&self, action: Option<&str>) {
        *self.0.controller_action.borrow_mut() = action.map(str::to_owned);
    }

    pub fn original_template_path(&self) -> Option<String> {
        self.0.original_template_path.borrow().clone()
    }

    pub fn set_original_template_path(&self, path: Option<&str>) {
        *self.0.original_template_path.borrow_mut() = path.map(str::to_owned);
    }

    pub fn template_parser(&self) -> Rc<TemplateParser> {
        self.0.template_parser.borrow().clone()
    }

    pub fn template_processors(&self) -> Vec<Rc<dyn TemplateProcessor>> {
        self.0.template_processors.borrow().clone()
    }

    pub fn set_template_processors(&self, processors: Vec<Rc<dyn TemplateProcessor>>) {
        *self.0.template_processors.borrow_mut() = processors;
    }

    pub fn expression_node_types(&self) -> Vec<Rc<dyn ExpressionNodeType>> {
        self.0.expression_node_types.borrow().clone()
    }

    pub fn set_expression_node_types(&self, types: Vec<Rc<dyn ExpressionNodeType>>) {
        *self.0.expression_node_types.borrow_mut() = types;
    }

    /// Replaces `buildParserConfiguration()`, e.g. to add interceptors, and reconfigures the
    /// parser like `setTemplateParser()` does.
    pub fn set_parser_configuration_factory(&self, factory: Rc<dyn Fn() -> Configuration>) {
        self.template_parser().set_configuration(factory());
        *self.0.configuration_factory.borrow_mut() = factory;
    }

    /// `setAttribute()`.
    pub fn set_attribute<T: Any>(&self, value: Rc<T>) {
        self.0
            .attributes
            .borrow_mut()
            .insert(TypeId::of::<T>(), value);
    }

    /// `getAttribute()`.
    pub fn attribute<T: Any>(&self) -> Option<Rc<T>> {
        let value = self
            .0
            .attributes
            .borrow()
            .get(&TypeId::of::<T>())
            .cloned()?;
        value.downcast::<T>().ok()
    }

    pub fn has_attribute<T: Any>(&self) -> bool {
        self.0.attributes.borrow().contains_key(&TypeId::of::<T>())
    }

    /// Parses a template with this context's parser (`getTemplateParser()->parse()`).
    pub fn parse(
        &self,
        source: &[u8],
        identifier: &str,
        original_path: Option<&str>,
    ) -> Result<Rc<crate::parser::ParsingState>> {
        self.template_parser()
            .parse(self, source, identifier, original_path)
    }
}
