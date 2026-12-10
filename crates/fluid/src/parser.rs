//! `TemplateParser` with `ParsingState`, the escaping interceptor and the template processors.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use indexmap::IndexMap;
use typo3_php::pcre::{self, Captures, SPLIT_DELIM_CAPTURE, SPLIT_NO_EMPTY};
use typo3_php::{Key, Value, string};

use crate::context::RenderingContext;
use crate::error::{
    EXPRESSION_EXCEPTION, Exception, PARSER_EXCEPTION, PASSTHROUGH_SOURCE_EXCEPTION, Result,
    UNKNOWN_NAMESPACE_EXCEPTION, VIEW_HELPER_EXCEPTION,
};
use crate::node::{ExpressionNode, Node, NodeRef, ViewHelperNode, evaluate};
use crate::patterns::*;
use crate::view_helper::{
    ArgumentDefinition, NodeArguments, ViewHelper, is_children_escaping_enabled,
    is_output_escaping_enabled,
};

/// The layout a template declares: a literal name or a node evaluated at render time.
#[derive(Clone)]
pub enum LayoutName {
    Name(String),
    Node(NodeRef),
}

/// `ParsingState`, which is also the parsed template.
pub struct ParsingState {
    pub identifier: String,
    pub original_template_path: Option<String>,
    pub layout_name: Option<LayoutName>,
    pub argument_definitions: IndexMap<Key, ArgumentDefinition>,
    pub available_slots: Vec<String>,
    pub root_node: NodeRef,
    node_stack: Vec<NodeRef>,
    /// The sections (`1457379500_sections` of the upstream variable container).
    pub sections: IndexMap<Key, NodeRef>,
}

impl ParsingState {
    pub fn new(identifier: &str, original_template_path: Option<&str>) -> Self {
        let root = Node::root();
        Self {
            identifier: identifier.to_owned(),
            original_template_path: original_template_path.map(str::to_owned),
            layout_name: None,
            argument_definitions: IndexMap::new(),
            available_slots: Vec::new(),
            root_node: root.clone(),
            node_stack: vec![root],
            sections: IndexMap::new(),
        }
    }

    pub fn push_node_to_stack(&mut self, node: NodeRef) {
        self.node_stack.push(node);
    }

    /// `getNodeFromStack()`.
    pub fn node_from_stack(&self) -> Result<NodeRef> {
        self.node_stack.last().cloned().ok_or_else(|| {
            Exception::new(
                "Error",
                "Call to a member function addChildNode() on null",
                0,
            )
        })
    }

    pub fn pop_node_from_stack(&mut self) -> Option<NodeRef> {
        self.node_stack.pop()
    }

    pub fn count_node_stack(&self) -> usize {
        self.node_stack.len()
    }

    /// `hasNodeTypeInStack(ViewHelperNode::class)`.
    pub fn has_view_helper_node_in_stack(&self) -> bool {
        self.node_stack
            .iter()
            .any(|n| matches!(&**n, Node::ViewHelper(_)))
    }

    pub fn has_layout(&self) -> bool {
        self.layout_name.is_some()
    }

    /// `getLayoutName()`.
    pub fn layout_name(&self, context: &RenderingContext) -> Result<Value> {
        match &self.layout_name {
            None => Ok(Value::Null),
            Some(LayoutName::Name(name)) => Ok(Value::from(name.as_str())),
            Some(LayoutName::Node(node)) => evaluate(node, context),
        }
    }

    /// `render()`.
    pub fn render(&self, context: &RenderingContext) -> Result<Value> {
        evaluate(&self.root_node, context)
    }
}

/// The `InterceptorInterface::INTERCEPT_*` points.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InterceptionPoint {
    OpeningViewHelper,
    ClosingViewHelper,
    Text,
    ObjectAccessor,
    Expression,
}

/// `InterceptorInterface`.
pub trait Interceptor {
    fn process(&self, node: NodeRef, point: InterceptionPoint, state: &mut ParsingState)
    -> NodeRef;
    fn interception_points(&self) -> Vec<InterceptionPoint>;
}

/// The parser `Configuration`.
pub struct Configuration {
    pub view_helper_argument_escaping_enabled: bool,
    interceptors: HashMap<InterceptionPoint, Vec<Rc<dyn Interceptor>>>,
    escaping_interceptors: HashMap<InterceptionPoint, Vec<Rc<dyn Interceptor>>>,
}

impl Default for Configuration {
    fn default() -> Self {
        Self {
            view_helper_argument_escaping_enabled: true,
            interceptors: HashMap::new(),
            escaping_interceptors: HashMap::new(),
        }
    }
}

impl Configuration {
    /// The default configuration of `RenderingContext::buildParserConfiguration()`.
    pub fn with_escaping() -> Self {
        let mut configuration = Self::default();
        configuration.add_escaping_interceptor(Rc::new(Escape::default()));
        configuration
    }

    pub fn add_interceptor(&mut self, interceptor: Rc<dyn Interceptor>) {
        for point in interceptor.interception_points() {
            self.interceptors
                .entry(point)
                .or_default()
                .push(interceptor.clone());
        }
    }

    pub fn add_escaping_interceptor(&mut self, interceptor: Rc<dyn Interceptor>) {
        for point in interceptor.interception_points() {
            self.escaping_interceptors
                .entry(point)
                .or_default()
                .push(interceptor.clone());
        }
    }
}

/// The `Escape` interceptor: wraps output of accessors, expressions and ViewHelpers in
/// `EscapingNode`s unless an enclosing ViewHelper disables escaping of its children.
pub struct Escape {
    children_escaping_enabled: Cell<bool>,
    disabling_nodes: RefCell<Vec<NodeRef>>,
}

impl Default for Escape {
    fn default() -> Self {
        Self {
            children_escaping_enabled: Cell::new(true),
            disabling_nodes: RefCell::new(Vec::new()),
        }
    }
}

impl Interceptor for Escape {
    fn process(
        &self,
        node: NodeRef,
        point: InterceptionPoint,
        _state: &mut ParsingState,
    ) -> NodeRef {
        match point {
            InterceptionPoint::OpeningViewHelper => {
                if let Node::ViewHelper(vh) = &*node
                    && !is_children_escaping_enabled(&**vh.view_helper())
                {
                    self.children_escaping_enabled.set(false);
                    self.disabling_nodes.borrow_mut().push(node.clone());
                }
                node
            }
            InterceptionPoint::ClosingViewHelper => {
                let is_last = self
                    .disabling_nodes
                    .borrow()
                    .last()
                    .is_some_and(|last| Rc::ptr_eq(last, &node));
                if is_last {
                    let mut nodes = self.disabling_nodes.borrow_mut();
                    nodes.pop();
                    if nodes.is_empty() {
                        self.children_escaping_enabled.set(true);
                    }
                }
                if let Node::ViewHelper(vh) = &*node
                    && self.children_escaping_enabled.get()
                    && is_output_escaping_enabled(&**vh.view_helper())
                {
                    return Rc::new(Node::Escaping(RefCell::new(node)));
                }
                node
            }
            _ => {
                if self.children_escaping_enabled.get()
                    && matches!(&*node, Node::ObjectAccessor(_) | Node::Expression(_))
                {
                    return Rc::new(Node::Escaping(RefCell::new(node)));
                }
                node
            }
        }
    }

    fn interception_points(&self) -> Vec<InterceptionPoint> {
        vec![
            InterceptionPoint::OpeningViewHelper,
            InterceptionPoint::ClosingViewHelper,
            InterceptionPoint::ObjectAccessor,
            InterceptionPoint::Expression,
        ]
    }
}

/// `TemplateProcessorInterface`.
pub trait TemplateProcessor {
    fn pre_process_source(&self, context: &RenderingContext, source: Vec<u8>) -> Result<Vec<u8>>;
}

/// The default processors in upstream order.
pub fn default_template_processors() -> Vec<Rc<dyn TemplateProcessor>> {
    vec![
        Rc::new(EscapingModifierTemplateProcessor),
        Rc::new(PassthroughSourceModifierTemplateProcessor),
        Rc::new(NamespaceDetectionTemplateProcessor),
        Rc::new(RemoveCommentsTemplateProcessor),
    ]
}

/// `{escaping off}` / `{escapingEnabled=false}`.
pub struct EscapingModifierTemplateProcessor;

impl TemplateProcessor for EscapingModifierTemplateProcessor {
    fn pre_process_source(&self, context: &RenderingContext, source: Vec<u8>) -> Result<Vec<u8>> {
        if string::find(&source, b"{escaping", 0).is_none() {
            return Ok(source);
        }
        let matches = pcre::preg_match_all(ESCAPING_MODIFIER, &source).unwrap_or_default();
        if matches.len() > 1 {
            return Err(Exception::parser(
                "There is more than one escaping modifier defined. There can only be one {escapingEnabled=...} per template.",
                1407331080,
            ));
        }
        let Some(found) = matches.first() else {
            return Ok(source);
        };
        let value = found.get(2).unwrap_or_default().to_ascii_lowercase();
        if value == b"false" || value == b"off" {
            context.template_parser().set_escaping_enabled(false);
        }
        Ok(string::replace_all(
            &source,
            found.get(0).unwrap_or_default(),
            b"",
        ))
    }
}

/// `{parsing off}` / `{parsing on}`.
pub struct PassthroughSourceModifierTemplateProcessor;

impl TemplateProcessor for PassthroughSourceModifierTemplateProcessor {
    fn pre_process_source(&self, _context: &RenderingContext, source: Vec<u8>) -> Result<Vec<u8>> {
        if string::find(&source, b"{parsing off}", 0).is_some() {
            let source = string::replace_all(&source, b"{parsing off}", b"");
            return Err(Exception::new(PASSTHROUGH_SOURCE_EXCEPTION, "", 0).with_source(source));
        }
        Ok(string::replace_all(&source, b"{parsing on}", b""))
    }
}

/// `xmlns:` attributes and `{namespace x=...}` declarations.
pub struct NamespaceDetectionTemplateProcessor;

impl TemplateProcessor for NamespaceDetectionTemplateProcessor {
    fn pre_process_source(&self, context: &RenderingContext, source: Vec<u8>) -> Result<Vec<u8>> {
        let resolver = context.view_helper_resolver();
        let mut source = source;
        let namespace_pattern = r#"xmlns:([a-zA-Z0-9\.]+)=("[^"]+"|'[^']+')+"#;
        let tag_pattern = format!(r"/<([a-z0-9]+)(?:[^>]*?)\s+{namespace_pattern}[^>]*>/");
        if let Ok(Some(tag)) = pcre::preg_match(tag_pattern.as_bytes(), &source) {
            let whole = tag.get(0).unwrap_or_default().to_vec();
            let declarations =
                pcre::preg_match_all(format!("/{namespace_pattern}/").as_bytes(), &whole)
                    .unwrap_or_default();
            for set in &declarations {
                let url = crate::boolean_parser::trim_chars(set.get(2).unwrap_or_default(), b"\"'");
                let url = String::from_utf8_lossy(&url).into_owned();
                if url.starts_with("https://typo3.org/ns/") {
                    return Err(Exception::parser(
                        format!(
                            "Invalid Fluid namespace definition detected: {url}. Namespaces must always start with http://typo3.org/ns/."
                        ),
                        1721467847,
                    ));
                }
                if url.contains('\\') {
                    return Err(Exception::parser(
                        format!(
                            "Invalid Fluid namespace definition detected: {url}. Fluid namespaces cannot be defined as PHP namespaces in xmlns syntax. Use http://typo3.org/ns/ instead."
                        ),
                        1754999599,
                    ));
                }
                let php_namespace = url
                    .strip_prefix("http://typo3.org/ns/")
                    .map(|uri| uri.replace('/', "\\"));
                let identifier =
                    String::from_utf8_lossy(set.get(1).unwrap_or_default()).into_owned();
                resolver.add_local_namespace(&identifier, php_namespace.as_deref());
            }
            if string::find(&whole, br#"data-namespace-typo3-fluid="true""#, 0)
                .is_some_and(|p| p > 0)
            {
                let newlines = string::substr_count(&whole, b"\n");
                source = string::replace_all(&source, &whole, &b"\n".repeat(newlines));
                let closing = [b"</".as_slice(), tag.get(1).unwrap_or_default(), b">"].concat();
                if string::find(&source, &closing, 0).is_some_and(|p| p > 0)
                    && let Some(position) = string::rfind(&source, &closing)
                {
                    source = [&source[..position], &source[position + closing.len()..]].concat();
                }
            } else {
                let mut remove = Vec::new();
                for set in &declarations {
                    let identifier = set.get(1).unwrap_or_default();
                    if !resolver.is_namespace_ignored(identifier) {
                        let mut attribute = pcre::preg_quote(identifier, Some(b'/'));
                        attribute.extend_from_slice(b"=\"");
                        attribute.extend_from_slice(&pcre::preg_quote(
                            set.get(2).unwrap_or_default(),
                            Some(b'/'),
                        ));
                        attribute.push(b'"');
                        remove.push(attribute);
                    }
                }
                if !remove.is_empty() {
                    let mut pattern = br"/(?:\s*+xmlns:(?:".to_vec();
                    pattern.extend_from_slice(&remove.join(&b'|'));
                    pattern.extend_from_slice(br")\s*+)++/");
                    let replaced =
                        pcre::preg_replace(&pattern, b" ", &whole, -1).unwrap_or_default();
                    source = string::replace_all(&source, &whole, &replaced);
                }
            }
        }
        let declarations = pcre::preg_match_all(NAMESPACE_DECLARATION, &source).unwrap_or_default();
        if !declarations.is_empty() {
            for set in &declarations {
                let identifier =
                    String::from_utf8_lossy(set.name_or_empty("identifier")).into_owned();
                let namespace = set.name_or_empty("phpNamespace");
                let namespace = (!namespace.is_empty())
                    .then(|| String::from_utf8_lossy(namespace).into_owned());
                resolver.add_local_namespace(&identifier, namespace.as_deref());
            }
            for set in &declarations {
                source = string::replace_all(&source, set.get(0).unwrap_or_default(), b"");
            }
        }
        Ok(source)
    }
}

/// Replaces `<f:comment>` contents by their newlines.
pub struct RemoveCommentsTemplateProcessor;

impl TemplateProcessor for RemoveCommentsTemplateProcessor {
    fn pre_process_source(&self, _context: &RenderingContext, source: Vec<u8>) -> Result<Vec<u8>> {
        let mut parts = pcre::preg_split(b"#(</?f:comment>)#", &source, -1, SPLIT_DELIM_CAPTURE)
            .unwrap_or_else(|_| vec![source.clone()]);
        let mut balance = 0i64;
        for part in &mut parts {
            let original = part.clone();
            if original == b"<f:comment>" {
                balance += 1;
            }
            if balance > 0 {
                let newlines = string::substr_count(&original, b"\n");
                *part = [
                    b"<f:comment>".as_slice(),
                    &b"\n".repeat(newlines),
                    b"</f:comment>",
                ]
                .concat();
            }
            if original == b"</f:comment>" {
                balance -= 1;
            }
        }
        Ok(parts.concat())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ParseContext {
    InsideViewHelperArguments,
    OutsideViewHelperArguments,
    InsideCdata,
}

/// `TemplateParser`. A parser belongs to one rendering context; cloning the context clones it.
pub struct TemplateParser {
    escaping_enabled: Cell<bool>,
    configuration: RefCell<Rc<Configuration>>,
    pointer_line_number: Cell<usize>,
    pointer_line_character: Cell<usize>,
    pointer_template_code: RefCell<Option<Vec<u8>>>,
    parsed_templates: RefCell<HashMap<String, Rc<ParsingState>>>,
}

/// `TemplateParser::unquoteString()`.
pub fn unquote_string(quoted: &[u8]) -> Vec<u8> {
    let value = match quoted.first() {
        None => return Vec::new(),
        Some(b'"') => string::replace_all(
            &pcre::preg_replace(br#"/(^"|"$)/"#, b"", quoted, -1).unwrap_or_default(),
            b"\\\"",
            b"\"",
        ),
        Some(b'\'') => string::replace_all(
            &pcre::preg_replace(br"/(^'|'$)/", b"", quoted, -1).unwrap_or_default(),
            b"\\'",
            b"'",
        ),
        Some(_) => quoted.to_vec(),
    };
    string::replace_all(&value, b"\\\\", b"\\")
}

impl TemplateParser {
    pub fn new(configuration: Configuration) -> Self {
        Self {
            escaping_enabled: Cell::new(true),
            configuration: RefCell::new(Rc::new(configuration)),
            pointer_line_number: Cell::new(1),
            pointer_line_character: Cell::new(1),
            pointer_template_code: RefCell::new(None),
            parsed_templates: RefCell::new(HashMap::new()),
        }
    }

    /// `clone $parser` followed by `setRenderingContext()` with a new configuration.
    pub(crate) fn clone_with(&self, configuration: Configuration) -> Self {
        Self {
            escaping_enabled: Cell::new(self.escaping_enabled.get()),
            configuration: RefCell::new(Rc::new(configuration)),
            pointer_line_number: Cell::new(self.pointer_line_number.get()),
            pointer_line_character: Cell::new(self.pointer_line_character.get()),
            pointer_template_code: RefCell::new(self.pointer_template_code.borrow().clone()),
            parsed_templates: RefCell::new(self.parsed_templates.borrow().clone()),
        }
    }

    pub(crate) fn set_configuration(&self, configuration: Configuration) {
        *self.configuration.borrow_mut() = Rc::new(configuration);
    }

    pub fn is_escaping_enabled(&self) -> bool {
        self.escaping_enabled.get()
    }

    pub fn set_escaping_enabled(&self, enabled: bool) {
        self.escaping_enabled.set(enabled);
    }

    /// `getCurrentParsingPointers()`.
    pub fn current_parsing_pointers(&self) -> (usize, usize, Option<Vec<u8>>) {
        (
            self.pointer_line_number.get(),
            self.pointer_line_character.get(),
            self.pointer_template_code.borrow().clone(),
        )
    }

    /// `parse()`: parses a template string into a parsed template.
    pub fn parse(
        &self,
        context: &RenderingContext,
        template: &[u8],
        identifier: &str,
        original_template_path: Option<&str>,
    ) -> Result<Rc<ParsingState>> {
        let result = (|| -> Result<ParsingState> {
            self.reset();
            let source = self.pre_process_template_source(context, template.to_vec())?;
            let split = self.split_template_at_dynamic_tags(&source);
            let mut state = ParsingState::new(identifier, original_template_path);
            self.build_object_tree(
                context,
                &mut state,
                &split,
                ParseContext::OutsideViewHelperArguments,
            )?;
            Ok(state)
        })();
        match result {
            Ok(state) => {
                let state = Rc::new(state);
                self.parsed_templates
                    .borrow_mut()
                    .insert(identifier.to_owned(), state.clone());
                Ok(state)
            }
            Err(error) if error.is_a(PARSER_EXCEPTION) => Err(self
                .create_parsing_related_exception_with_context(
                    error,
                    original_template_path.unwrap_or(identifier),
                )),
            Err(error) => Err(error),
        }
    }

    /// `createParsingRelatedExceptionWithContext()`.
    pub fn create_parsing_related_exception_with_context(
        &self,
        error: Exception,
        path: &str,
    ) -> Exception {
        let (line, character, code) = self.current_parsing_pointers();
        let message = format!(
            "Fluid parse error in template {path}, line {line} at character {character}. Error: {} (error code {}). Template source chunk: {}",
            error.message,
            error.code,
            String::from_utf8_lossy(&code.unwrap_or_default())
        );
        error.with_message(message)
    }

    /// `getOrParseAndStoreTemplate()`: parsed templates are cached per parser and identifier.
    pub fn get_or_parse_and_store_template(
        &self,
        context: &RenderingContext,
        identifier: &str,
        source: impl FnOnce() -> Result<Vec<u8>>,
        original_template_path: Option<&str>,
    ) -> Result<Rc<ParsingState>> {
        if let Some(parsed) = self.parsed_templates.borrow().get(identifier) {
            return Ok(parsed.clone());
        }
        let template = source()?;
        self.parse(context, &template, identifier, original_template_path)
    }

    fn pre_process_template_source(
        &self,
        context: &RenderingContext,
        source: Vec<u8>,
    ) -> Result<Vec<u8>> {
        let mut source = source;
        for processor in context.template_processors() {
            source = processor.pre_process_source(context, source)?;
        }
        Ok(source)
    }

    fn reset(&self) {
        self.escaping_enabled.set(true);
        self.pointer_line_number.set(1);
        self.pointer_line_character.set(1);
    }

    fn split_template_at_dynamic_tags(&self, template: &[u8]) -> Vec<Vec<u8>> {
        pcre::preg_split(
            SPLIT_PATTERN_TEMPLATE_DYNAMICTAGS,
            template,
            -1,
            SPLIT_DELIM_CAPTURE | SPLIT_NO_EMPTY,
        )
        .unwrap_or_default()
    }

    fn build_object_tree(
        &self,
        context: &RenderingContext,
        state: &mut ParsingState,
        split: &[Vec<u8>],
        parse_context: ParseContext,
    ) -> Result<()> {
        let mut previous: &[u8] = b"";
        for element in split {
            if parse_context == ParseContext::OutsideViewHelperArguments {
                *self.pointer_template_code.borrow_mut() = Some(element.clone());
            }
            self.pointer_line_number
                .set(self.pointer_line_number.get() + string::substr_count(element, b"\n"));
            let tail = match string::rfind(previous, b"\n") {
                Some(p) => previous.len() - p,
                None => previous.len(),
            };
            self.pointer_line_character.set(tail + 1);
            previous = element;
            if let Ok(Some(tag)) = pcre::preg_match(SCAN_PATTERN_TEMPLATE_VIEWHELPERTAG, element) {
                let result = self.opening_view_helper_tag_handler(
                    context,
                    state,
                    tag.name_or_empty("NamespaceIdentifier"),
                    tag.name_or_empty("MethodIdentifier"),
                    tag.name_or_empty("Attributes"),
                    !tag.name_or_empty("Selfclosing").is_empty(),
                );
                match result {
                    Ok(Some(_)) => continue,
                    Ok(None) => {}
                    Err(error) => self.handle_parse_time_error(context, state, error)?,
                }
            } else if let Ok(Some(tag)) =
                pcre::preg_match(SCAN_PATTERN_TEMPLATE_CLOSINGVIEWHELPERTAG, element)
            {
                if self.closing_view_helper_tag_handler(
                    context,
                    state,
                    tag.name_or_empty("NamespaceIdentifier"),
                    tag.name_or_empty("MethodIdentifier"),
                )? {
                    continue;
                }
            } else if let Ok(Some(cdata)) = pcre::preg_match(SCAN_PATTERN_CDATA, element) {
                self.text_and_shorthand_syntax_handler(
                    context,
                    state,
                    cdata.name_or_empty("CDataContent"),
                    ParseContext::InsideCdata,
                )?;
                continue;
            }
            self.text_and_shorthand_syntax_handler(context, state, element, parse_context)?;
        }
        if state.count_node_stack() != 1 {
            return Err(Exception::parser("Not all tags were closed!", 1238169398));
        }
        Ok(())
    }

    /// The `catch` blocks around handlers: ViewHelper and parser exceptions go to the error
    /// handler and whatever it returns becomes a text node; other errors propagate.
    fn handle_parse_time_error(
        &self,
        context: &RenderingContext,
        state: &mut ParsingState,
        error: Exception,
    ) -> Result<()> {
        let handler = context.error_handler();
        let text = if error.is_a(VIEW_HELPER_EXCEPTION) {
            handler.handle_view_helper_error(error, state.original_template_path.as_deref())?
        } else if error.is_a(PARSER_EXCEPTION) {
            handler.handle_parser_error(error)?
        } else {
            return Err(error);
        };
        self.text_handler(state, text)
    }

    fn opening_view_helper_tag_handler(
        &self,
        context: &RenderingContext,
        state: &mut ParsingState,
        namespace: &[u8],
        name: &[u8],
        arguments: &[u8],
        self_closing: bool,
    ) -> Result<Option<NodeRef>> {
        let resolver = context.view_helper_resolver();
        if resolver.is_namespace_ignored(namespace) {
            return Ok(None);
        }
        if !resolver.is_namespace_valid(namespace) {
            return Err(unknown_namespace(namespace));
        }
        let node = self.initialize_view_helper_and_add_it_to_stack(
            context,
            state,
            namespace,
            name,
            |parser, state, node| parser.parse_arguments(context, state, arguments, node),
        )?;
        if let Some(node) = &node
            && self_closing
        {
            state.pop_node_from_stack();
            let node =
                self.call_interceptor(node.clone(), InterceptionPoint::ClosingViewHelper, state);
            state.node_from_stack()?.add_child(node.clone())?;
            return Ok(Some(node));
        }
        Ok(node)
    }

    fn initialize_view_helper_and_add_it_to_stack(
        &self,
        context: &RenderingContext,
        state: &mut ParsingState,
        namespace: &[u8],
        name: &[u8],
        arguments: impl FnOnce(&Self, &mut ParsingState, &NodeRef) -> Result<NodeArguments>,
    ) -> Result<Option<NodeRef>> {
        let resolver = context.view_helper_resolver();
        if resolver.is_namespace_ignored(namespace) {
            return Ok(None);
        }
        if !resolver.is_namespace_valid(namespace) {
            return Err(unknown_namespace(namespace));
        }
        let result = (|| -> Result<NodeRef> {
            let node = ViewHelperNode::create(context, namespace, name)?;
            let parsed_arguments = arguments(self, state, &node)?;
            if let Node::ViewHelper(vh) = &*node {
                vh.set_arguments(parsed_arguments);
            }
            let node = self.call_interceptor(node, InterceptionPoint::OpeningViewHelper, state);
            if let Node::ViewHelper(vh) = &*node {
                let view_helper = vh.view_helper().clone();
                view_helper.node_initialized(&node, &vh.arguments(), state)?;
            }
            state.push_node_to_stack(node.clone());
            Ok(node)
        })();
        match result {
            Ok(node) => Ok(Some(node)),
            Err(error) => {
                self.handle_parse_time_error(context, state, error)?;
                Ok(None)
            }
        }
    }

    fn closing_view_helper_tag_handler(
        &self,
        context: &RenderingContext,
        state: &mut ParsingState,
        namespace: &[u8],
        name: &[u8],
    ) -> Result<bool> {
        let resolver = context.view_helper_resolver();
        if resolver.is_namespace_ignored(namespace) {
            return Ok(false);
        }
        if !resolver.is_namespace_valid(namespace) {
            return Err(unknown_namespace(namespace));
        }
        let last = state.pop_node_from_stack();
        let Some(last) = last.filter(|n| matches!(&**n, Node::ViewHelper(_))) else {
            return Err(Exception::parser(
                "You closed a templating tag which you never opened!",
                1224485838,
            ));
        };
        let actual = resolver.resolve_view_helper_class_name(namespace, name)?;
        let expected = last
            .as_view_helper()
            .map(|vh| vh.view_helper_class_name().to_owned())
            .unwrap_or_default();
        if actual != expected {
            return Err(Exception::parser(
                format!(
                    "Templating tags not properly nested. Expected: {expected}; Actual: {actual}"
                ),
                1224485398,
            ));
        }
        let last = self.call_interceptor(last, InterceptionPoint::ClosingViewHelper, state);
        state.node_from_stack()?.add_child(last)?;
        Ok(true)
    }

    fn object_accessor_handler(
        &self,
        context: &RenderingContext,
        state: &mut ParsingState,
        object: &[u8],
        delimiter: &[u8],
        view_helper: &[u8],
        additional: &[u8],
    ) -> Result<bool> {
        let mut object = object.to_vec();
        let mut view_helpers = [view_helper, additional].concat();
        let mut count = 0;
        if delimiter.is_empty() && !view_helpers.is_empty() {
            view_helpers = [object.as_slice(), &view_helpers].concat();
            object.clear();
        }
        if !view_helpers.is_empty() {
            let mut matches =
                pcre::preg_match_all(SPLIT_PATTERN_SHORTHANDSYNTAX_VIEWHELPER, &view_helpers)
                    .unwrap_or_default();
            if !matches.is_empty() {
                matches.reverse();
                let resolver = context.view_helper_resolver();
                let mut ignored = false;
                for single in &matches {
                    let namespace = single.name_or_empty("NamespaceIdentifier");
                    if resolver.is_namespace_ignored(namespace) {
                        ignored = true;
                        continue;
                    }
                    if !resolver.is_namespace_valid(namespace) {
                        return Err(unknown_namespace(namespace));
                    }
                }
                if ignored {
                    return Ok(false);
                }
                for single in &matches {
                    let arguments = single.name_or_empty("ViewHelperArguments").to_vec();
                    let node = self.initialize_view_helper_and_add_it_to_stack(
                        context,
                        state,
                        single.name_or_empty("NamespaceIdentifier"),
                        single.name_or_empty("MethodIdentifier"),
                        |parser, state, node| {
                            if arguments.is_empty() {
                                Ok(NodeArguments::new())
                            } else {
                                parser.recursive_array_handler(
                                    context,
                                    state,
                                    &arguments,
                                    Some(node),
                                )
                            }
                        },
                    )?;
                    if node.is_some() {
                        count += 1;
                    }
                }
            }
        }
        if !object.is_empty() {
            let node = Node::object_accessor(&object)?;
            let node = self.call_interceptor(node, InterceptionPoint::ObjectAccessor, state);
            state.node_from_stack()?.add_child(node)?;
        }
        for _ in 0..count {
            let Some(node) = state.pop_node_from_stack() else {
                break;
            };
            let node = self.call_interceptor(node, InterceptionPoint::ClosingViewHelper, state);
            state.node_from_stack()?.add_child(node)?;
        }
        Ok(true)
    }

    fn call_interceptor(
        &self,
        node: NodeRef,
        point: InterceptionPoint,
        state: &mut ParsingState,
    ) -> NodeRef {
        let configuration = self.configuration.borrow().clone();
        let mut node = node;
        if self.escaping_enabled.get() {
            for interceptor in configuration
                .escaping_interceptors
                .get(&point)
                .into_iter()
                .flatten()
            {
                node = interceptor.process(node, point, state);
            }
        }
        for interceptor in configuration.interceptors.get(&point).into_iter().flatten() {
            node = interceptor.process(node, point, state);
        }
        node
    }

    fn parse_arguments(
        &self,
        context: &RenderingContext,
        state: &mut ParsingState,
        arguments: &[u8],
        node: &NodeRef,
    ) -> Result<NodeArguments> {
        let Node::ViewHelper(vh) = &**node else {
            return Ok(NodeArguments::new());
        };
        let definitions = vh.argument_definitions();
        let mut tree = NodeArguments::new();
        let mut undeclared = NodeArguments::new();
        for single in
            pcre::preg_match_all(SPLIT_PATTERN_TAGARGUMENTS, arguments).unwrap_or_default()
        {
            let name = Key::from_bytes(single.name_or_empty("Argument"));
            let value = unquote_string(single.name_or_empty("ValueQuoted"));
            let backup = self.escaping_enabled.get();
            if let Some(definition) = definitions.get(&name) {
                self.escaping_enabled
                    .set(backup && self.is_argument_escaped(&**vh.view_helper(), Some(definition)));
                let mut argument = self.build_argument_object_tree(context, state, &value)?;
                if definition.is_boolean_type() {
                    argument = Node::boolean(&argument);
                }
                tree.insert(name, argument);
            } else {
                self.escaping_enabled.set(false);
                let argument = self.build_argument_object_tree(context, state, &value)?;
                undeclared.insert(name, argument);
            }
            self.escaping_enabled.set(backup);
        }
        abort_if_required_arguments_are_missing(&definitions, &tree)?;
        let undeclared_names: Vec<Key> = undeclared.keys().cloned().collect();
        vh.view_helper()
            .validate_additional_arguments(vh, &undeclared_names)?;
        for (name, argument) in undeclared {
            tree.entry(name).or_insert(argument);
        }
        Ok(tree)
    }

    fn is_argument_escaped(
        &self,
        view_helper: &dyn ViewHelper,
        definition: Option<&ArgumentDefinition>,
    ) -> bool {
        let is_boolean = definition.is_some_and(ArgumentDefinition::is_boolean_type);
        let escaping_enabled = self
            .configuration
            .borrow()
            .view_helper_argument_escaping_enabled;
        let is_escaped = definition.is_some_and(|d| d.escape == Some(true));
        let is_content = definition
            .is_some_and(|d| Some(d.name.as_str()) == view_helper.content_argument_name());
        if is_content {
            return !is_boolean && (is_children_escaping_enabled(view_helper) || is_escaped);
        }
        !is_boolean && escaping_enabled && is_escaped
    }

    fn build_argument_object_tree(
        &self,
        context: &RenderingContext,
        state: &mut ParsingState,
        argument: &[u8],
    ) -> Result<NodeRef> {
        if !argument.contains(&b'{') && !argument.contains(&b'<') {
            if typo3_php::php::is_numeric(argument).is_some() {
                return Ok(Node::numeric(argument));
            }
            return Ok(Node::text(argument));
        }
        let split = self.split_template_at_dynamic_tags(argument);
        let mut inner = ParsingState::new("", state.original_template_path.as_deref());
        self.build_object_tree(
            context,
            &mut inner,
            &split,
            ParseContext::InsideViewHelperArguments,
        )?;
        for slot in inner.available_slots {
            if !state.available_slots.contains(&slot) {
                state.available_slots.push(slot);
            }
        }
        Ok(inner.root_node)
    }

    fn text_and_shorthand_syntax_handler(
        &self,
        context: &RenderingContext,
        state: &mut ParsingState,
        text: &[u8],
        parse_context: ParseContext,
    ) -> Result<()> {
        let pattern = if parse_context == ParseContext::InsideCdata {
            SPLIT_PATTERN_SHORTHANDSYNTAX_IN_CDATA
        } else {
            SPLIT_PATTERN_SHORTHANDSYNTAX
        };
        let Ok(sections) =
            pcre::preg_split(pattern, text, -1, SPLIT_DELIM_CAPTURE | SPLIT_NO_EMPTY)
        else {
            return self.text_handler(state, text.to_vec());
        };
        for section in &sections {
            let normalized = if parse_context == ParseContext::InsideCdata {
                match pcre::preg_match(SCAN_PATTERN_SHORTHANDSYNTAX_IN_CDATA, section) {
                    Ok(Some(found)) => found.name_or_empty("ExpressionVariable").to_vec(),
                    _ => {
                        self.text_handler(state, section.clone())?;
                        continue;
                    }
                }
            } else {
                section.clone()
            };
            if let Ok(Some(found)) =
                pcre::preg_match(SCAN_PATTERN_SHORTHANDSYNTAX_OBJECTACCESSORS, &normalized)
            {
                let result = self.object_accessor_handler(
                    context,
                    state,
                    found.name_or_empty("Object"),
                    found.name_or_empty("Delimiter"),
                    found.name_or_empty("ViewHelper"),
                    found.name_or_empty("AdditionalViewHelpers"),
                );
                match result {
                    Ok(true) => {}
                    Ok(false) => self.text_handler(state, section.clone())?,
                    Err(error) => self.handle_parse_time_error(context, state, error)?,
                }
                continue;
            }
            if parse_context == ParseContext::InsideViewHelperArguments
                && let Ok(Some(found)) =
                    pcre::preg_match(SCAN_PATTERN_SHORTHANDSYNTAX_ARRAYS, &normalized)
            {
                let items = self.recursive_array_handler(
                    context,
                    state,
                    found.name_or_empty("Array"),
                    None,
                )?;
                let node = Rc::new(Node::Array(items.into_iter().collect()));
                state.node_from_stack()?.add_child(node)?;
                continue;
            }
            let mut expression_found = false;
            for node_type in context.expression_node_types() {
                let matches = pcre::preg_match_all(node_type.detection_expression(), &normalized)
                    .unwrap_or_default();
                for set in matches {
                    let whole = set.get(0).unwrap_or_default().to_vec();
                    let start = string::find(&normalized, &whole, 0).unwrap_or(0);
                    let node = Rc::new(Node::Expression(ExpressionNode {
                        node_type: node_type.clone(),
                        expression: crate::boolean_parser::trim_chars(&whole, b" \t\n\r\0\x0b"),
                        matches: capture_list(&set),
                    }));
                    expression_found = true;
                    let result = (|| -> Result<bool> {
                        if start > 0 {
                            state
                                .node_from_stack()?
                                .add_child(Node::text(&normalized[..start]))?;
                        }
                        let node =
                            self.call_interceptor(node, InterceptionPoint::Expression, state);
                        state.node_from_stack()?.add_child(node)?;
                        let end = start + whole.len();
                        if end < normalized.len() {
                            self.text_and_shorthand_syntax_handler(
                                context,
                                state,
                                &normalized[end..],
                                parse_context,
                            )?;
                            return Ok(true);
                        }
                        Ok(false)
                    })();
                    match result {
                        Ok(true) => break,
                        Ok(false) => {}
                        Err(error) if error.is_a(EXPRESSION_EXCEPTION) => {
                            let text = context.error_handler().handle_expression_error(error)?;
                            self.text_handler(state, text)?;
                        }
                        Err(error) => return Err(error),
                    }
                }
            }
            if !expression_found {
                self.text_handler(state, section.clone())?;
            }
        }
        Ok(())
    }

    fn recursive_array_handler(
        &self,
        context: &RenderingContext,
        state: &mut ParsingState,
        text: &[u8],
        view_helper_node: Option<&NodeRef>,
    ) -> Result<NodeArguments> {
        let vh = view_helper_node.and_then(|n| n.as_view_helper());
        let definitions = vh.map(|vh| vh.argument_definitions()).unwrap_or_default();
        let mut array = NodeArguments::new();
        let mut undeclared = NodeArguments::new();
        for single in pcre::preg_match_all(SPLIT_PATTERN_SHORTHANDSYNTAX_ARRAY_PARTS, text)
            .unwrap_or_default()
        {
            let key = Key::from_bytes(&unquote_string(single.name_or_empty("Key")));
            let definition = definitions.get(&key).cloned();
            let is_boolean = definition
                .as_ref()
                .is_some_and(ArgumentDefinition::is_boolean_type);
            let backup = self.escaping_enabled.get();
            self.escaping_enabled.set(
                backup
                    && vh.is_some_and(|vh| {
                        self.is_argument_escaped(&**vh.view_helper(), definition.as_ref())
                    }),
            );
            let subarray = single.name("Subarray").unwrap_or_default();
            let variable = single.name("VariableIdentifier").unwrap_or_default();
            let number = single.name("Number");
            let quoted = single.name("QuotedString").unwrap_or_default();
            let mut value: Option<NodeRef> = None;
            if !subarray.is_empty() && subarray != b"0" {
                let items = self.recursive_array_handler(context, state, subarray, None)?;
                value = Some(Rc::new(Node::Array(items.into_iter().collect())));
            } else if !variable.is_empty() && variable != b"0" {
                let mut node = Node::object_accessor(variable)?;
                if vh.is_some() && !is_boolean {
                    node = self.call_interceptor(node, InterceptionPoint::ObjectAccessor, state);
                }
                value = Some(node);
            } else if let Some(number) = number.filter(|n| !n.is_empty()) {
                let number = typo3_php::php::numeric(number, true)
                    .map(|n| n.number.into_value())
                    .unwrap_or(Value::Int(0));
                value = Some(Rc::new(Node::Literal(number)));
            } else if !quoted.is_empty() && quoted != b"0" {
                let argument = unquote_string(quoted);
                value = Some(self.build_argument_object_tree(context, state, &argument)?);
            }
            let target = if definition.is_some() {
                &mut array
            } else {
                &mut undeclared
            };
            if is_boolean {
                let input = value
                    .clone()
                    .unwrap_or_else(|| Rc::new(Node::Literal(Value::Null)));
                value = Some(Node::boolean(&input));
            }
            if let Some(value) = value {
                target.insert(key, value);
            }
            self.escaping_enabled.set(backup);
        }
        if let Some(vh) = vh {
            abort_if_required_arguments_are_missing(&definitions, &array)?;
            let names: Vec<Key> = undeclared.keys().cloned().collect();
            vh.view_helper().validate_additional_arguments(vh, &names)?;
        }
        for (key, value) in undeclared {
            array.entry(key).or_insert(value);
        }
        Ok(array)
    }

    fn text_handler(&self, state: &mut ParsingState, text: Vec<u8>) -> Result<()> {
        let node = self.call_interceptor(Node::text(text), InterceptionPoint::Text, state);
        state.node_from_stack()?.add_child(node)
    }
}

fn capture_list(captures: &Captures) -> Vec<Vec<u8>> {
    (0..captures.len())
        .map(|i| captures.get(i).unwrap_or_default().to_vec())
        .collect()
}

fn unknown_namespace(namespace: &[u8]) -> Exception {
    Exception::new(
        UNKNOWN_NAMESPACE_EXCEPTION,
        format!("Unknown Namespace: {}", String::from_utf8_lossy(namespace)),
        0,
    )
}

fn abort_if_required_arguments_are_missing(
    definitions: &crate::view_helper::ArgumentDefinitions,
    actual: &NodeArguments,
) -> Result<()> {
    for (name, definition) in definitions.iter() {
        if definition.required && !actual.contains_key(name) {
            return Err(Exception::parser(
                format!(
                    "Required argument \"{}\" was not supplied.",
                    definition.name
                ),
                1237823699,
            ));
        }
    }
    Ok(())
}
