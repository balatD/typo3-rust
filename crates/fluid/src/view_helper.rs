//! ViewHelpers: argument definitions, the `ViewHelper` trait that Rust ViewHelpers implement,
//! the invoker that evaluates and validates arguments, and the shared container.

use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use indexmap::IndexMap;
use typo3_php::{Array, Key, Value};

use crate::context::RenderingContext;
use crate::error::{
    Exception, INVALID_ARGUMENT_DEFINITION_EXCEPTION, INVALID_ARGUMENT_VALUE_EXCEPTION, Result,
    UNDECLARED_ARGUMENT_EXCEPTION, VIEW_HELPER_EXCEPTION,
};
use crate::node::{Node, NodeRef, ViewHelperNode, evaluate, evaluate_child_nodes};
use crate::parser::ParsingState;
use crate::php;

/// `ArgumentDefinition`.
#[derive(Clone, Debug)]
pub struct ArgumentDefinition {
    pub name: String,
    pub type_: String,
    pub description: String,
    pub required: bool,
    pub default: Value,
    pub escape: Option<bool>,
}

impl ArgumentDefinition {
    /// An optional argument without default value.
    pub fn new(name: &str, type_: &str, description: &str) -> Self {
        Self {
            name: name.into(),
            type_: type_.into(),
            description: description.into(),
            required: false,
            default: Value::Null,
            escape: None,
        }
    }

    pub fn required(mut self) -> Self {
        self.required = true;
        self
    }

    pub fn default(mut self, default: impl Into<Value>) -> Self {
        self.default = default.into();
        self
    }

    /// Whether Fluid escapes the argument value (`$escape` of `registerArgument()`).
    pub fn escape(mut self, escape: bool) -> Self {
        self.escape = Some(escape);
        self
    }

    /// The constructor check of `ArgumentDefinition`.
    pub fn validate(&self) -> Result<()> {
        if self.required && !self.default.is_null() {
            return Err(Exception::new(
                INVALID_ARGUMENT_DEFINITION_EXCEPTION,
                format!(
                    "ArgumentDefinition \"{}\" cannot have a default value while also being required. Either remove the default or mark it as optional.",
                    self.name
                ),
                1754235900,
            ));
        }
        Ok(())
    }

    pub fn is_boolean_type(&self) -> bool {
        self.type_ == "bool" || self.type_ == "boolean"
    }

    pub fn union_types(&self) -> Vec<&str> {
        self.type_.split('|').map(str::trim).collect()
    }
}

/// The registered arguments of a ViewHelper in registration order (`$argumentDefinitions`).
#[derive(Clone, Debug, Default)]
pub struct ArgumentDefinitions(IndexMap<Key, ArgumentDefinition>);

impl ArgumentDefinitions {
    pub fn from_map(map: IndexMap<Key, ArgumentDefinition>) -> Self {
        Self(map)
    }

    /// `registerArgument()`; re-registering a name replaces the definition in place.
    pub fn register(&mut self, definition: ArgumentDefinition) -> Result<&mut Self> {
        definition.validate()?;
        self.0
            .insert(Key::from(definition.name.as_str()), definition);
        Ok(self)
    }

    pub fn get(&self, name: &Key) -> Option<&ArgumentDefinition> {
        self.0.get(name)
    }

    pub fn contains(&self, name: &Key) -> bool {
        self.0.contains_key(name)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&Key, &ArgumentDefinition)> {
        self.0.iter()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn names(&self) -> Vec<String> {
        self.0.keys().map(key_string).collect()
    }
}

pub(crate) fn key_string(key: &Key) -> String {
    match key {
        Key::Int(i) => i.to_string(),
        Key::String(s) => String::from_utf8_lossy(s).into_owned(),
    }
}

/// The unevaluated arguments of a ViewHelper node, in PHP array order.
pub type NodeArguments = IndexMap<Key, NodeRef>;

/// A ViewHelper implemented in Rust (`ViewHelperInterface` with `AbstractViewHelper`'s
/// defaults). One instance belongs to one node and is reused for every evaluation of it.
pub trait ViewHelper: Any {
    /// `get_class($viewHelper)`.
    fn class_name(&self) -> &str;

    /// `initializeArguments()`: register the arguments.
    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        let _ = arguments;
        Ok(())
    }

    /// The arguments of the class, computed once. Classes standing in for a registered one with
    /// other arguments compute their own.
    fn argument_definitions(&self) -> Result<Rc<ArgumentDefinitions>> {
        cached_argument_definitions(self)
    }

    /// `prepareArguments()`; only components compute their arguments per node.
    fn prepare_arguments(&self, node: &ViewHelperNode) -> Result<Rc<ArgumentDefinitions>> {
        let _ = node;
        self.argument_definitions()
    }

    /// `$escapeOutput`.
    fn escape_output(&self) -> bool {
        true
    }

    /// `$escapeChildren`; `None` escapes children exactly when the output is not escaped.
    fn escape_children(&self) -> Option<bool> {
        None
    }

    /// `getContentArgumentName()`: the argument `renderChildren()` prefers over the children.
    fn content_argument_name(&self) -> Option<&str> {
        None
    }

    /// `validateAdditionalArguments()`, called at parse time with the undeclared arguments.
    fn validate_additional_arguments(
        &self,
        node: &ViewHelperNode,
        arguments: &[Key],
    ) -> Result<()> {
        default_validate_additional_arguments(
            self.class_name(),
            &node.argument_definitions(),
            arguments,
        )
    }

    /// `handleAdditionalArguments()` with the evaluated undeclared arguments.
    fn handle_additional_arguments(&self, this: &Invocation, arguments: Array) -> Result<()> {
        let _ = (this, arguments);
        Ok(())
    }

    /// `ViewHelperNodeInitializedEventInterface::nodeInitializedEvent()`.
    fn node_initialized(
        &self,
        node: &NodeRef,
        arguments: &NodeArguments,
        state: &mut ParsingState,
    ) -> Result<()> {
        let _ = (node, arguments, state);
        Ok(())
    }

    /// `initializeArgumentsAndRender()`.
    fn initialize_arguments_and_render(&self, this: &Invocation) -> Result<Value> {
        self.initialize(this)?;
        self.render(this)
    }

    /// `initialize()`.
    fn initialize(&self, this: &Invocation) -> Result<()> {
        let _ = this;
        Ok(())
    }

    /// `render()`.
    fn render(&self, this: &Invocation) -> Result<Value>;

    fn as_any(&self) -> &dyn Any;
}

/// `isOutputEscapingEnabled()`.
pub fn is_output_escaping_enabled(view_helper: &dyn ViewHelper) -> bool {
    view_helper.escape_output()
}

/// `isChildrenEscapingEnabled()`.
pub fn is_children_escaping_enabled(view_helper: &dyn ViewHelper) -> bool {
    view_helper
        .escape_children()
        .unwrap_or(!view_helper.escape_output())
}

thread_local! {
    static DEFINITIONS: RefCell<HashMap<String, Rc<ArgumentDefinitions>>> = RefCell::new(HashMap::new());
}

/// `AbstractViewHelper::prepareArguments()`: definitions are computed once per class.
pub fn cached_argument_definitions<V: ViewHelper + ?Sized>(
    view_helper: &V,
) -> Result<Rc<ArgumentDefinitions>> {
    let class = view_helper.class_name().to_owned();
    if let Some(cached) = DEFINITIONS.with(|d| d.borrow().get(&class).cloned()) {
        return Ok(cached);
    }
    let mut definitions = ArgumentDefinitions::default();
    view_helper.initialize_arguments(&mut definitions)?;
    let definitions = Rc::new(definitions);
    DEFINITIONS.with(|d| d.borrow_mut().insert(class, definitions.clone()));
    Ok(definitions)
}

/// `AbstractViewHelper::validateAdditionalArguments()`.
pub fn default_validate_additional_arguments(
    class: &str,
    definitions: &ArgumentDefinitions,
    arguments: &[Key],
) -> Result<()> {
    if arguments.is_empty() {
        return Ok(());
    }
    let given = arguments
        .iter()
        .map(key_string)
        .collect::<Vec<_>>()
        .join(", ");
    if definitions.is_empty() {
        return Err(Exception::new(
            UNDECLARED_ARGUMENT_EXCEPTION,
            format!(
                "Undeclared arguments passed to ViewHelper {class}: {given}. No arguments are allowed."
            ),
            1773227090,
        ));
    }
    Err(Exception::new(
        UNDECLARED_ARGUMENT_EXCEPTION,
        format!(
            "Undeclared arguments passed to ViewHelper {class}: {given}. Valid arguments are: {}",
            definitions.names().join(", ")
        ),
        1773227091,
    ))
}

/// A `renderChildren()` replacement, as compiled templates pass it to the invoker.
pub type RenderChildrenClosure = Rc<dyn Fn() -> Result<Value>>;

/// The properties `AbstractViewHelper` keeps between calls of one ViewHelper instance.
#[derive(Default)]
pub struct ViewHelperState {
    arguments: RefCell<Array>,
    rendering_context: RefCell<Option<RenderingContext>>,
    rendering_context_stack: RefCell<Vec<RenderingContext>>,
    render_children_closure: RefCell<Option<RenderChildrenClosure>>,
}

/// `$this` of a ViewHelper during rendering: its arguments, rendering context and node.
pub struct Invocation<'a> {
    pub(crate) view_helper: &'a dyn ViewHelper,
    pub(crate) node: Option<&'a NodeRef>,
    pub(crate) state: &'a ViewHelperState,
}

impl Invocation<'_> {
    /// `$this->arguments`.
    pub fn arguments(&self) -> Array {
        self.state.arguments.borrow().clone()
    }

    /// `$this->arguments[$name]` (null when unset).
    pub fn argument(&self, name: &str) -> Value {
        self.state
            .arguments
            .borrow()
            .get(&Key::from(name))
            .cloned()
            .unwrap_or(Value::Null)
    }

    /// `$this->hasArgument($name)` (`isset()`).
    pub fn has_argument(&self, name: &str) -> bool {
        !self.argument(name).is_null()
    }

    /// `$this->arguments[$name] = $value`.
    pub fn set_argument(&self, name: &str, value: Value) {
        self.state.arguments.borrow_mut().insert(name, value);
    }

    /// `$this->renderingContext`.
    pub fn rendering_context(&self) -> RenderingContext {
        self.state
            .rendering_context
            .borrow()
            .clone()
            .expect("the invoker sets the rendering context before rendering")
    }

    /// `$this->setRenderingContext()`.
    pub fn set_rendering_context(&self, context: RenderingContext) {
        *self.state.rendering_context.borrow_mut() = Some(context);
    }

    /// `$this->viewHelperNode`.
    pub fn node(&self) -> Option<&ViewHelperNode> {
        match self.node.map(|n| &**n) {
            Some(Node::ViewHelper(node)) => Some(node),
            _ => None,
        }
    }

    pub fn node_ref(&self) -> Option<&NodeRef> {
        self.node
    }

    pub fn view_helper(&self) -> &dyn ViewHelper {
        self.view_helper
    }

    /// `renderChildren()`: the content argument if set, else the closure, else the children.
    pub fn render_children(&self) -> Result<Value> {
        if let Some(name) = self.view_helper.content_argument_name() {
            let value = self.argument(name);
            if !value.is_null() {
                return Ok(value);
            }
        }
        let closure = self.state.render_children_closure.borrow().clone();
        if let Some(closure) = closure {
            return closure();
        }
        let context = self.rendering_context();
        self.state
            .rendering_context_stack
            .borrow_mut()
            .push(context.clone());
        let children = self.node().map(|n| n.children()).unwrap_or_default();
        let result = evaluate_child_nodes(&children, &context)?;
        let previous = self.state.rendering_context_stack.borrow_mut().pop();
        if let Some(previous) = previous {
            self.set_rendering_context(previous);
        }
        Ok(result)
    }
}

/// `ViewHelperInvoker::invoke()`: evaluates, converts and validates the arguments and renders.
pub fn invoke(
    view_helper: &Rc<dyn ViewHelper>,
    state: &ViewHelperState,
    node: Option<&NodeRef>,
    arguments: &NodeArguments,
    context: &RenderingContext,
    render_children: Option<RenderChildrenClosure>,
) -> Result<Value> {
    let definitions = match node.map(|n| &**n) {
        Some(Node::ViewHelper(vh_node)) => view_helper.prepare_arguments(vh_node)?,
        _ => view_helper.argument_definitions()?,
    };
    // The node keeps its state, and with it the template that has the node: what a call
    // leaves there would keep the context, and everything it refers to, alive for good. PHP
    // collects such circles; here the state of the call before comes back.
    let before = (
        state.rendering_context.borrow().clone(),
        state.render_children_closure.borrow().clone(),
        state.arguments.borrow().clone(),
    );
    let result = (|| -> Result<Value> {
        let mut evaluated: IndexMap<Key, Value> = IndexMap::new();
        for (name, argument) in arguments {
            evaluated.insert(name.clone(), evaluate(argument, context)?);
        }
        let processor = context.argument_processor();
        let mut registered = Array::new();
        for (name, definition) in definitions.iter() {
            match evaluated.get(name) {
                Some(value) if !value.is_null() => {
                    let value = processor.process(value.clone(), definition)?;
                    if !processor.is_valid(&value, definition) {
                        return Err(Exception::new(
                            INVALID_ARGUMENT_VALUE_EXCEPTION,
                            format!(
                                "The argument \"{}\" was registered with type \"{}\", but is of type \"{}\" in view helper \"{}\".",
                                key_string(name),
                                definition.type_,
                                php::type_or_class(&value),
                                view_helper.class_name()
                            ),
                            1256475113,
                        ));
                    }
                    registered.insert(name.clone(), value);
                }
                _ => registered.insert(name.clone(), definition.default.clone()),
            }
            evaluated.shift_remove(name);
        }
        if let Some(closure) = render_children.clone() {
            *state.render_children_closure.borrow_mut() = Some(closure);
        }
        *state.rendering_context.borrow_mut() = Some(context.clone());
        *state.arguments.borrow_mut() = registered;
        let this = Invocation {
            view_helper: &**view_helper,
            node,
            state,
        };
        let additional: Array = evaluated.into_iter().collect();
        view_helper.handle_additional_arguments(&this, additional)?;
        view_helper.initialize_arguments_and_render(&this)
    })();
    *state.rendering_context.borrow_mut() = before.0;
    *state.render_children_closure.borrow_mut() = before.1;
    *state.arguments.borrow_mut() = before.2;
    match result {
        Err(error) if error.is_a(VIEW_HELPER_EXCEPTION) => {
            let path = context.original_template_path();
            Ok(Value::String(
                context
                    .error_handler()
                    .handle_view_helper_error(error, path.as_deref())?,
            ))
        }
        other => other,
    }
}

/// `ArgumentProcessorInterface`: converts and validates evaluated arguments.
pub trait ArgumentProcessor {
    fn process(&self, value: Value, definition: &ArgumentDefinition) -> Result<Value>;
    fn is_valid(&self, value: &Value, definition: &ArgumentDefinition) -> bool;
}

fn is_array_like(value: &Value) -> bool {
    match value {
        Value::Array(_) => true,
        Value::Object(o) => o.is_array_access() || o.iterate().is_some(),
        _ => false,
    }
}

fn first_element(value: &Value) -> Value {
    match value {
        Value::Array(a) => a.values().next().cloned().unwrap_or(Value::Null),
        Value::Object(o) => o
            .iterate()
            .and_then(|items| items.into_iter().next())
            .map(|(_, v)| v)
            .unwrap_or(Value::Null),
        _ => Value::Null,
    }
}

fn is_instance(value: &Value, class: &str) -> bool {
    matches!(value, Value::Object(o) if o.instance_of(class.trim_start_matches('\\')))
}

/// `StrictArgumentProcessor`, the default.
pub struct StrictArgumentProcessor;

impl StrictArgumentProcessor {
    fn is_valid_type(type_: &str, value: &Value, allow_stringable_as_string: bool) -> bool {
        match type_ {
            "object" => matches!(value, Value::Object(_)),
            "string" => {
                matches!(value, Value::String(_))
                    || (allow_stringable_as_string && php::is_stringable(value))
            }
            "int" | "integer" => matches!(value, Value::Int(_)),
            "float" | "double" => matches!(value, Value::Float(_)),
            "bool" | "boolean" => matches!(value, Value::Bool(_)),
            "iterable" => php::is_iterable(value),
            "countable" => php::count(value).is_some(),
            "callable" => false,
            _ if type_ == "array" || type_.ends_with("[]") => {
                if !is_array_like(value) {
                    return false;
                }
                if let Some(element_type) = type_.strip_suffix("[]") {
                    let first = first_element(value);
                    if first.is_null() {
                        return true;
                    }
                    return Self::is_valid_type(element_type, &first, true);
                }
                true
            }
            _ => is_instance(value, type_),
        }
    }
}

impl ArgumentProcessor for StrictArgumentProcessor {
    fn process(&self, value: Value, definition: &ArgumentDefinition) -> Result<Value> {
        if !definition.required && typo3_php::compare::identical(&value, &definition.default) {
            return Ok(value);
        }
        Ok(match definition.type_.as_str() {
            "string" if php::is_scalar(&value) || php::is_stringable(&value) => {
                Value::String(php::to_string(&value)?)
            }
            "int" | "integer" if php::is_scalar(&value) => Value::Int(php::to_int(&value)),
            "float" | "double" if php::is_scalar(&value) => Value::Float(php::to_float(&value)),
            "bool" | "boolean" if php::is_scalar(&value) => Value::Bool(value.to_bool()),
            _ => value,
        })
    }

    fn is_valid(&self, value: &Value, definition: &ArgumentDefinition) -> bool {
        if definition.type_ == "mixed" {
            return true;
        }
        if !definition.required
            && (value.is_null() || typo3_php::compare::identical(value, &definition.default))
        {
            return true;
        }
        definition
            .union_types()
            .into_iter()
            .any(|type_| Self::is_valid_type(type_, value, false))
    }
}

/// `LenientArgumentProcessor` (deprecated upstream); `class_exists()` knows the classes of
/// the PHP core that argument types name.
pub struct LenientArgumentProcessor;

const KNOWN_CLASSES: &[&str] = &[
    "stdclass",
    "datetime",
    "datetimeimmutable",
    "dateinterval",
    "arrayobject",
    "arrayiterator",
    "splobjectstorage",
    "closure",
    "exception",
];

impl LenientArgumentProcessor {
    fn is_valid_type(type_: &str, value: &Value) -> bool {
        if type_ == "object" {
            return matches!(value, Value::Object(_));
        }
        if type_ == "array" || type_.ends_with("[]") {
            if !is_array_like(value) && value.to_bool() {
                return false;
            }
            if let Some(element_type) = type_.strip_suffix("[]") {
                let first = match value {
                    Value::Array(a) if !a.is_empty() => first_element(value),
                    Value::Object(_) => first_element(value),
                    _ => Value::Null,
                };
                if first.is_null() {
                    return true;
                }
                return Self::is_valid_type(element_type, &first);
            }
            return true;
        }
        if type_ == "string" {
            return !matches!(value, Value::Object(o) if o.to_php_string().is_none());
        }
        if type_ == "boolean" {
            return matches!(value, Value::Bool(_));
        }
        let class = type_.trim_start_matches('\\');
        if KNOWN_CLASSES.contains(&class.to_ascii_lowercase().as_str()) {
            return value.is_null() || is_instance(value, class);
        }
        if let Value::Object(o) = value {
            return o.instance_of(class);
        }
        true
    }
}

impl ArgumentProcessor for LenientArgumentProcessor {
    fn process(&self, value: Value, _definition: &ArgumentDefinition) -> Result<Value> {
        Ok(value)
    }

    fn is_valid(&self, value: &Value, definition: &ArgumentDefinition) -> bool {
        if definition.type_ == "mixed" {
            return true;
        }
        if !definition.required && typo3_php::compare::identical(value, &definition.default) {
            return true;
        }
        Self::is_valid_type(&definition.type_, value)
    }
}

/// A value in the [`ViewHelperVariableContainer`]: a PHP value or a Rust object such as a
/// slot closure.
#[derive(Clone)]
pub enum ContainerValue {
    Value(Value),
    Any(Rc<dyn Any>),
}

impl ContainerValue {
    pub fn value(&self) -> Value {
        match self {
            ContainerValue::Value(v) => v.clone(),
            ContainerValue::Any(_) => Value::Null,
        }
    }
}

/// The template renderer `f:render` calls (`ViewInterface` of the container).
pub trait ViewRenderer {
    fn render_section(
        &self,
        section: &[u8],
        variables: Array,
        ignore_unknown: bool,
    ) -> Result<Value>;

    fn render_partial(
        &self,
        partial: &[u8],
        section: Option<&[u8]>,
        variables: Array,
        ignore_unknown: bool,
    ) -> Result<Value>;
}

/// `ViewHelperVariableContainer`: state that ViewHelpers share during one rendering.
#[derive(Default)]
pub struct ViewHelperVariableContainer {
    objects: RefCell<IndexMap<String, IndexMap<Key, ContainerValue>>>,
    view: RefCell<Option<Weak<dyn ViewRenderer>>>,
}

impl ViewHelperVariableContainer {
    pub fn add(&self, view_helper: &str, key: &str, value: Value) {
        self.add_or_update(view_helper, key, value);
    }

    pub fn add_or_update(&self, view_helper: &str, key: &str, value: Value) {
        self.set(view_helper, Key::from(key), ContainerValue::Value(value));
    }

    pub fn set(&self, view_helper: &str, key: Key, value: ContainerValue) {
        self.objects
            .borrow_mut()
            .entry(view_helper.to_owned())
            .or_default()
            .insert(key, value);
    }

    /// `addAll()` (an `array_replace_recursive()` of flat entries).
    pub fn add_all(&self, view_helper: &str, values: Vec<(Key, ContainerValue)>) {
        let mut objects = self.objects.borrow_mut();
        let entries = objects.entry(view_helper.to_owned()).or_default();
        for (key, value) in values {
            entries.insert(key, value);
        }
    }

    pub fn get_entry(&self, view_helper: &str, key: &str) -> Option<ContainerValue> {
        self.objects
            .borrow()
            .get(view_helper)
            .and_then(|entries| entries.get(&Key::from(key)).cloned())
    }

    /// `get()` with a null default.
    pub fn get(&self, view_helper: &str, key: &str) -> Value {
        self.get_entry(view_helper, key)
            .map(|v| v.value())
            .unwrap_or(Value::Null)
    }

    pub fn exists(&self, view_helper: &str, key: &str) -> bool {
        self.get_entry(view_helper, key).is_some()
    }

    pub fn remove(&self, view_helper: &str, key: &str) {
        if let Some(entries) = self.objects.borrow_mut().get_mut(view_helper) {
            entries.shift_remove(&Key::from(key));
        }
    }

    pub fn set_view(&self, view: Weak<dyn ViewRenderer>) {
        *self.view.borrow_mut() = Some(view);
    }

    pub fn view(&self) -> Option<Rc<dyn ViewRenderer>> {
        self.view.borrow().as_ref().and_then(Weak::upgrade)
    }
}

/// `AbstractConditionViewHelper::render()` with a computed verdict.
pub fn render_condition(this: &Invocation, verdict: bool) -> Result<Value> {
    if verdict {
        render_then_child(this)
    } else {
        render_else_child(this)
    }
}

fn ends_with(node: &NodeRef, suffix: &str) -> bool {
    matches!(&**node, Node::ViewHelper(vh) if vh.view_helper_class_name().ends_with(suffix))
}

/// `AbstractConditionViewHelper::renderThenChild()`.
pub fn render_then_child(this: &Invocation) -> Result<Value> {
    let Some(node) = this.node() else {
        return Ok(Value::Null);
    };
    let node_arguments = node.arguments();
    if node_arguments.contains_key(&Key::from("then")) {
        return Ok(this.argument("then"));
    }
    let mut else_encountered = false;
    let children = node.children();
    for child in &children {
        if ends_with(child, "ThenViewHelper") {
            return evaluate(child, &this.rendering_context());
        }
        if ends_with(child, "ElseViewHelper") {
            else_encountered = true;
        }
    }
    if else_encountered {
        return Ok(Value::Null);
    }
    if !children.is_empty() {
        return this.render_children();
    }
    Ok(if node_arguments.contains_key(&Key::from("else")) {
        Value::Null
    } else {
        Value::Bool(true)
    })
}

/// `AbstractConditionViewHelper::renderElseChild()`.
pub fn render_else_child(this: &Invocation) -> Result<Value> {
    let Some(node) = this.node() else {
        return Ok(Value::Null);
    };
    let mut else_node = None;
    let children = node.children();
    for child in &children {
        if !ends_with(child, "ElseViewHelper") {
            continue;
        }
        let Node::ViewHelper(else_view_helper) = &**child else {
            continue;
        };
        let arguments = else_view_helper.arguments();
        let condition = arguments.get(&Key::from("if")).cloned();
        let context = this.rendering_context();
        match condition {
            Some(condition) if !matches!(&*condition, Node::Literal(Value::Null)) => {
                if evaluate(&condition, &context)?.to_bool() {
                    return evaluate(child, &context);
                }
            }
            _ => {
                if else_node.is_none() {
                    else_node = Some(child.clone());
                }
            }
        }
    }
    let node_arguments = node.arguments();
    if node_arguments.contains_key(&Key::from("else")) {
        return Ok(this.argument("else"));
    }
    if let Some(else_node) = else_node {
        return evaluate(&else_node, &this.rendering_context());
    }
    if !node_arguments.contains_key(&Key::from("then")) && children.is_empty() {
        return Ok(Value::Bool(false));
    }
    Ok(Value::Null)
}
