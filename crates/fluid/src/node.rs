//! The syntax tree and its evaluation (`Core\Parser\SyntaxTree`).

use std::cell::RefCell;
use std::rc::Rc;

use typo3_php::string::{ENT_QUOTES, htmlspecialchars};
use typo3_php::{Array, Key, Value};

use crate::boolean_parser::BooleanParser;
use crate::context::RenderingContext;
use crate::error::{
    EXPRESSION_EXCEPTION, Exception, INVALID_VARIABLE_IDENTIFIER_EXCEPTION, Result,
};
use crate::expression::ExpressionNodeType;
use crate::parser::unquote_string;
use crate::php;
use crate::resolver::ResolverDelegate;
use crate::view_helper::{ArgumentDefinitions, NodeArguments, ViewHelper, ViewHelperState, invoke};

/// The class all HTML-safe values implement (`UnsafeHTML`).
pub const UNSAFE_HTML: &str = "TYPO3Fluid\\Fluid\\Core\\Parser\\UnsafeHTML";

pub type NodeRef = Rc<Node>;

/// A syntax tree node.
pub enum Node {
    /// `RootNode`.
    Root(RefCell<Vec<NodeRef>>),
    /// `TextNode`.
    Text(Vec<u8>),
    /// `NumericNode`.
    Numeric(Value),
    /// `ObjectAccessorNode`.
    ObjectAccessor(Vec<u8>),
    /// `ArrayNode`.
    Array(Vec<(Key, NodeRef)>),
    /// `EscapingNode`.
    Escaping(RefCell<NodeRef>),
    /// `ViewHelperNode`.
    ViewHelper(Box<ViewHelperNode>),
    /// `BooleanNode` with its expression stack.
    Boolean(Vec<NodeRef>),
    /// An expression node (casting, math, ternary or a custom type).
    Expression(ExpressionNode),
    /// A plain value where upstream stores one instead of a node (numbers in arrays).
    Literal(Value),
}

impl Node {
    pub fn root() -> NodeRef {
        Rc::new(Node::Root(RefCell::new(Vec::new())))
    }

    pub fn text(text: impl Into<Vec<u8>>) -> NodeRef {
        Rc::new(Node::Text(text.into()))
    }

    /// `new ObjectAccessorNode($path)`.
    pub fn object_accessor(path: &[u8]) -> Result<NodeRef> {
        if path.starts_with(b"_") && path != b"_all" {
            return Err(Exception::new(
                INVALID_VARIABLE_IDENTIFIER_EXCEPTION,
                format!(
                    "Variable identifiers cannot start with a \"_\": {}",
                    String::from_utf8_lossy(path)
                ),
                1765900762,
            ));
        }
        Ok(Rc::new(Node::ObjectAccessor(path.to_vec())))
    }

    /// `new NumericNode($numericString)`.
    pub fn numeric(text: &[u8]) -> NodeRef {
        let number = typo3_php::php::is_numeric(text)
            .map(|n| n.into_value())
            .unwrap_or(Value::Int(0));
        Rc::new(Node::Numeric(number))
    }

    /// `new BooleanNode($input)`.
    pub fn boolean(input: &NodeRef) -> NodeRef {
        let stack = match &**input {
            Node::Root(children) => children.borrow().clone(),
            _ => vec![input.clone()],
        };
        Rc::new(Node::Boolean(stack))
    }

    /// `getChildNodes()` of nodes that hold children.
    pub fn children(&self) -> Vec<NodeRef> {
        match self {
            Node::Root(children) => children.borrow().clone(),
            Node::ViewHelper(node) => node.children(),
            _ => Vec::new(),
        }
    }

    /// `addChildNode()`.
    pub fn add_child(&self, child: NodeRef) -> Result<()> {
        match self {
            Node::Root(children) => children.borrow_mut().push(child),
            Node::ViewHelper(node) => node.children.borrow_mut().push(child),
            Node::Escaping(node) => *node.borrow_mut() = child,
            Node::Numeric(_) => {
                return Err(Exception::parser(
                    "Numeric nodes may not contain child nodes, tried to add \"TYPO3Fluid\\Fluid\\Core\\Parser\\SyntaxTree\\TextNode\".",
                    0,
                ));
            }
            _ => {}
        }
        Ok(())
    }

    /// The text of a `TextNode`.
    pub fn as_text(&self) -> Option<&[u8]> {
        match self {
            Node::Text(text) => Some(text),
            _ => None,
        }
    }

    pub fn as_view_helper(&self) -> Option<&ViewHelperNode> {
        match self {
            Node::ViewHelper(node) => Some(node),
            _ => None,
        }
    }
}

/// `ViewHelperNode`: a ViewHelper instance with its unevaluated arguments and children.
pub struct ViewHelperNode {
    namespace: Vec<u8>,
    name: Vec<u8>,
    class_name: String,
    view_helper: Rc<dyn ViewHelper>,
    resolver_delegate: Option<Rc<dyn ResolverDelegate>>,
    argument_definitions: RefCell<Rc<ArgumentDefinitions>>,
    arguments: RefCell<NodeArguments>,
    pub(crate) children: RefCell<Vec<NodeRef>>,
    state: ViewHelperState,
}

impl ViewHelperNode {
    /// `new ViewHelperNode($renderingContext, $namespace, $identifier)`.
    pub fn create(context: &RenderingContext, namespace: &[u8], name: &[u8]) -> Result<NodeRef> {
        let resolver = context.view_helper_resolver();
        let class_name = resolver.resolve_view_helper_class_name(namespace, name)?;
        let view_helper = resolver.create_view_helper_instance_from_class_name(&class_name)?;
        let resolver_delegate = resolver.get_responsible_delegate(namespace, name);
        let node = ViewHelperNode {
            namespace: namespace.to_vec(),
            name: name.to_vec(),
            class_name,
            view_helper: view_helper.clone(),
            resolver_delegate,
            argument_definitions: RefCell::new(Rc::new(ArgumentDefinitions::default())),
            arguments: RefCell::new(NodeArguments::new()),
            children: RefCell::new(Vec::new()),
            state: ViewHelperState::default(),
        };
        let definitions = view_helper.prepare_arguments(&node)?;
        *node.argument_definitions.borrow_mut() = definitions;
        Ok(Rc::new(Node::ViewHelper(Box::new(node))))
    }

    pub fn namespace(&self) -> &[u8] {
        &self.namespace
    }

    pub fn name(&self) -> &[u8] {
        &self.name
    }

    /// The resolved class name as spelled in the template (resolution is case-insensitive).
    pub fn view_helper_class_name(&self) -> &str {
        &self.class_name
    }

    /// `getUninitializedViewHelper()`.
    pub fn view_helper(&self) -> &Rc<dyn ViewHelper> {
        &self.view_helper
    }

    pub fn resolver_delegate(&self) -> Option<&Rc<dyn ResolverDelegate>> {
        self.resolver_delegate.as_ref()
    }

    pub fn argument_definitions(&self) -> Rc<ArgumentDefinitions> {
        self.argument_definitions.borrow().clone()
    }

    pub fn arguments(&self) -> NodeArguments {
        self.arguments.borrow().clone()
    }

    pub fn set_arguments(&self, arguments: NodeArguments) {
        *self.arguments.borrow_mut() = arguments;
    }

    pub fn children(&self) -> Vec<NodeRef> {
        self.children.borrow().clone()
    }
}

/// An expression node: the type that detected it, the trimmed expression and its match.
pub struct ExpressionNode {
    pub node_type: Rc<dyn ExpressionNodeType>,
    pub expression: Vec<u8>,
    pub matches: Vec<Vec<u8>>,
}

/// `NodeInterface::evaluate()`.
pub fn evaluate(node: &NodeRef, context: &RenderingContext) -> Result<Value> {
    match &**node {
        Node::Root(children) => {
            let children = children.borrow().clone();
            evaluate_child_nodes(&children, context)
        }
        Node::Text(text) => Ok(Value::String(text.clone())),
        Node::Numeric(value) | Node::Literal(value) => Ok(value.clone()),
        Node::ObjectAccessor(path) => {
            let provider = context.variable_provider();
            match path.to_ascii_lowercase().as_slice() {
                b"_all" => Ok(provider.get_all()),
                b"true" => Ok(Value::Bool(true)),
                b"false" => Ok(Value::Bool(false)),
                b"null" => Ok(Value::Null),
                _ => provider.get_by_path(path),
            }
        }
        Node::Array(items) => {
            let mut array = Array::new();
            for (key, item) in items {
                array.insert(key.clone(), evaluate(item, context)?);
            }
            Ok(Value::Array(array))
        }
        Node::Escaping(inner) => {
            let inner = inner.borrow().clone();
            let evaluated = evaluate(&inner, context)?;
            escape(evaluated)
        }
        Node::ViewHelper(vh) => invoke(
            &vh.view_helper,
            &vh.state,
            Some(node),
            &vh.arguments(),
            context,
            None,
        ),
        Node::Boolean(stack) => Ok(Value::Bool(evaluate_stack(context, stack)?)),
        Node::Expression(expression) => {
            match expression.node_type.evaluate_expression(
                context,
                &expression.expression,
                &expression.matches,
            ) {
                Err(error) if error.is_a(EXPRESSION_EXCEPTION) => Ok(Value::String(
                    context.error_handler().handle_expression_error(error)?,
                )),
                other => other,
            }
        }
    }
}

/// What `EscapingNode` does with the evaluated value.
fn escape(value: Value) -> Result<Value> {
    if let Value::Object(object) = &value {
        if object.instance_of(UNSAFE_HTML) {
            return Ok(Value::String(php::to_string(&value)?));
        }
        if let Some(string) = object.to_php_string() {
            return Ok(Value::String(php::with(|w| {
                htmlspecialchars(&string, ENT_QUOTES, b"", true, w)
            })));
        }
        return Ok(value);
    }
    if let Value::String(string) = &value {
        return Ok(Value::String(php::with(|w| {
            htmlspecialchars(string, ENT_QUOTES, b"", true, w)
        })));
    }
    Ok(value)
}

/// `AbstractNode::evaluateChildNodes()`: one child keeps its type, several are concatenated.
pub fn evaluate_child_nodes(children: &[NodeRef], context: &RenderingContext) -> Result<Value> {
    let mut evaluated = Vec::with_capacity(children.len());
    for child in children {
        evaluated.push(evaluate(child, context)?);
    }
    match evaluated.len() {
        0 => Ok(Value::Null),
        1 => Ok(evaluated.pop().unwrap_or(Value::Null)),
        _ => {
            let mut output = Vec::new();
            for value in &evaluated {
                output.extend_from_slice(&cast_to_string(value)?);
            }
            Ok(Value::String(output))
        }
    }
}

/// `AbstractNode::castToString()`.
pub fn cast_to_string(value: &Value) -> Result<Vec<u8>> {
    match value {
        Value::Object(object) if object.to_php_string().is_none() => Err(Exception::parser(
            format!(
                "Cannot cast object of type \"{}\" to string.",
                object.class_name()
            ),
            1273753083,
        )),
        Value::Array(_) => Err(Exception::parser(
            "Cannot cast an array to string.",
            1698750868,
        )),
        _ => php::to_string(value),
    }
}

/// `BooleanNode::reconcatenateExpression()`.
pub fn reconcatenate_expression(stack: &[NodeRef]) -> Vec<u8> {
    let mut merged = Vec::new();
    for (index, part) in stack.iter().enumerate() {
        match part.as_text() {
            Some(text) => merged.extend_from_slice(text),
            None => merged.extend_from_slice(format!("{{node{index}}}").as_bytes()),
        }
    }
    merged
}

/// `BooleanNode::gatherContext()`.
pub fn gather_context(context: &RenderingContext, stack: &[NodeRef]) -> Result<Array> {
    let mut gathered = Array::new();
    for (index, part) in stack.iter().enumerate() {
        gathered.insert(format!("node{index}"), evaluate(part, context)?);
    }
    Ok(gathered)
}

/// `BooleanNode::evaluateStack()`.
pub fn evaluate_stack(context: &RenderingContext, stack: &[NodeRef]) -> Result<bool> {
    let expression = reconcatenate_expression(stack);
    let gathered = gather_context(context, stack)?;
    let result = BooleanParser::new().evaluate(&expression, &gathered)?;
    convert_to_boolean(&result)
}

/// `BooleanNode::convertToBoolean()`.
pub fn convert_to_boolean(value: &Value) -> Result<bool> {
    let value = match value {
        Value::Bool(b) => return Ok(*b),
        Value::Int(i) => return Ok(*i != 0),
        Value::Float(f) => return Ok(*f != 0.0),
        Value::String(s) if typo3_php::php::is_numeric(s).is_some() => {
            return Ok(php::to_float(value) != 0.0);
        }
        Value::Object(o) if o.instance_of(UNSAFE_HTML) => Value::String(php::to_string(value)?),
        other => other.clone(),
    };
    match &value {
        Value::String(s) => {
            if s.is_empty() {
                return Ok(false);
            }
            let unquoted = unquote_string(s);
            Ok(!unquoted.eq_ignore_ascii_case(b"false") && Value::String(unquoted).to_bool())
        }
        Value::Array(a) => Ok(!a.is_empty()),
        Value::Object(o) => Ok(o.count().is_none_or(|count| count > 0)),
        _ => Ok(false),
    }
}

/// An error that a template expression raises (`ExpressionException`, code 0).
pub fn expression_exception(message: impl Into<String>) -> Exception {
    Exception::new(EXPRESSION_EXCEPTION, message, 0)
}
