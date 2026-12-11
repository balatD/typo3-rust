//! `TYPO3\HtmlSanitizer\Behavior` and `Behavior\*`: the declaration of allowed nodes, tags,
//! attributes and values.

use std::rc::Rc;

use indexmap::IndexMap;

use crate::Error;
use crate::dom::{Document, NodeId};
use crate::sanitizer::Context;

/// `Behavior\AttrValueInterface`.
pub trait AttrValue {
    fn matches(&self, value: &[u8]) -> Result<bool, Error>;
}

/// `Behavior\RegExpAttrValue`: a PHP regular expression with delimiters.
pub struct RegExpAttrValue {
    pattern: Vec<u8>,
}

impl RegExpAttrValue {
    pub fn new(pattern: impl Into<Vec<u8>>) -> Self {
        Self {
            pattern: pattern.into(),
        }
    }
}

impl AttrValue for RegExpAttrValue {
    fn matches(&self, value: &[u8]) -> Result<bool, Error> {
        match typo3_php::pcre::preg_match(&self.pattern, value) {
            Ok(found) => Ok(found.is_some()),
            Err(error) => {
                // preg_last_error(): PREG_INTERNAL_ERROR after a compilation warning
                let code = match error {
                    typo3_php::pcre::PregError::Execution(code) => code,
                    typo3_php::pcre::PregError::Warning(_) => 1,
                };
                Err(Error::logic(1624915659, format!("RegExp error {code}")))
            }
        }
    }
}

/// `Behavior\DatasetAttrValue`.
pub struct DatasetAttrValue {
    dataset: Vec<Vec<u8>>,
}

impl DatasetAttrValue {
    pub fn new<S: AsRef<[u8]>>(dataset: impl IntoIterator<Item = S>) -> Self {
        Self {
            dataset: dataset.into_iter().map(|s| s.as_ref().to_vec()).collect(),
        }
    }
}

impl AttrValue for DatasetAttrValue {
    fn matches(&self, value: &[u8]) -> Result<bool, Error> {
        Ok(self.dataset.iter().any(|item| item == value))
    }
}

/// `Behavior\EmptyAttrValue`.
pub struct EmptyAttrValue;

impl AttrValue for EmptyAttrValue {
    fn matches(&self, value: &[u8]) -> Result<bool, Error> {
        Ok(value.is_empty())
    }
}

/// `Behavior\MultiTokenAttrValue`: every non-empty token of the value must be allowed.
pub struct MultiTokenAttrValue {
    delimiter: Vec<u8>,
    tokens: Vec<Vec<u8>>,
}

impl MultiTokenAttrValue {
    pub fn new<S: AsRef<[u8]>>(
        delimiter: &str,
        tokens: impl IntoIterator<Item = S>,
    ) -> Result<Self, Error> {
        if delimiter.is_empty() {
            return Err(Error::logic(1642111976, "Delimiter cannot be empty"));
        }
        let tokens: Vec<Vec<u8>> = tokens
            .into_iter()
            .map(|token| token.as_ref().to_vec())
            .filter(|token| !token.is_empty())
            .collect();
        if tokens.is_empty() {
            return Err(Error::logic(
                1642111637,
                "Tokens cannot be empty or only empty strings",
            ));
        }
        Ok(Self {
            delimiter: delimiter.as_bytes().to_vec(),
            tokens,
        })
    }
}

impl AttrValue for MultiTokenAttrValue {
    fn matches(&self, value: &[u8]) -> Result<bool, Error> {
        let tokens: Vec<Vec<u8>> = typo3_php::string::explode(&self.delimiter, value, i64::MAX)
            .unwrap_or_default()
            .into_iter()
            .filter(|token| !token.is_empty())
            .collect();
        if tokens.is_empty() {
            return Ok(false);
        }
        Ok(tokens.iter().all(|token| self.tokens.contains(token)))
    }
}

type ValueClosure = dyn Fn(&[u8]) -> Result<bool, Error>;

/// `Behavior\ClosureAttrValue`.
pub struct ClosureAttrValue {
    closure: Box<ValueClosure>,
}

impl ClosureAttrValue {
    pub fn new(closure: impl Fn(&[u8]) -> Result<bool, Error> + 'static) -> Self {
        Self {
            closure: Box::new(closure),
        }
    }
}

impl AttrValue for ClosureAttrValue {
    fn matches(&self, value: &[u8]) -> Result<bool, Error> {
        (self.closure)(value)
    }
}

/// `Behavior\Attr`.
#[derive(Clone)]
pub struct Attr {
    name: String,
    flags: i32,
    values: Vec<Rc<dyn AttrValue>>,
}

impl Attr {
    pub const BLUNT: i32 = 0;
    pub const NAME_PREFIX: i32 = 1;
    pub const MATCH_FIRST_VALUE: i32 = 2;
    pub const MATCH_ALL_VALUES: i32 = 4;
    pub const MANDATORY: i32 = 8;

    pub fn new(name: &str) -> Self {
        Self::with_flags_new(name, 0)
    }

    pub fn with_flags_new(name: &str, flags: i32) -> Self {
        Self {
            name: name.to_string(),
            flags,
            values: Vec::new(),
        }
    }

    pub fn with_flags(&self, flags: i32) -> Self {
        let mut target = self.clone();
        target.flags = flags;
        target
    }

    /// `addValues()` on this instance.
    pub fn add_values(mut self, values: impl IntoIterator<Item = Rc<dyn AttrValue>>) -> Self {
        self.values.extend(values);
        self
    }

    pub fn add_values_mut(&mut self, values: impl IntoIterator<Item = Rc<dyn AttrValue>>) {
        self.values.extend(values);
    }

    /// `withValues()`: a copy with the values, unless all of them are there already.
    pub fn with_values(&self, values: Vec<Rc<dyn AttrValue>>) -> Self {
        let all_known = values
            .iter()
            .all(|value| self.values.iter().any(|known| Rc::ptr_eq(known, value)));
        if all_known && !values.is_empty() {
            return self.clone();
        }
        let mut target = self.clone();
        target.values.extend(values);
        target
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn flags(&self) -> i32 {
        self.flags
    }

    pub fn values(&self) -> &[Rc<dyn AttrValue>] {
        &self.values
    }

    pub fn is_prefix(&self) -> bool {
        self.flags & Self::NAME_PREFIX == Self::NAME_PREFIX
    }

    pub fn shall_match_all_values(&self) -> bool {
        self.flags & Self::MATCH_ALL_VALUES == Self::MATCH_ALL_VALUES
    }

    pub fn is_mandatory(&self) -> bool {
        self.flags & Self::MANDATORY == Self::MANDATORY
    }

    /// `matchesName()`: the declared name is compared as is, the given one in lowercase.
    pub fn matches_name(&self, given: &[u8]) -> bool {
        let given = given.to_ascii_lowercase();
        given == self.name.as_bytes()
            || (self.is_prefix() && given.starts_with(self.name.as_bytes()))
    }

    /// `matchesValue()`: the first matching value decides, all must match with
    /// `MATCH_ALL_VALUES`; no values allow everything.
    pub fn matches_value(&self, given: &[u8]) -> Result<bool, Error> {
        if self.values.is_empty() {
            return Ok(true);
        }
        let match_all = self.shall_match_all_values();
        for value in &self.values {
            if value.matches(given)? != match_all {
                return Ok(!match_all);
            }
        }
        Ok(match_all)
    }
}

/// `array_diff_assoc($names, array_unique($names))`: the repeated names.
fn ambiguous(names: &[String]) -> Vec<String> {
    let mut seen: Vec<&String> = Vec::new();
    let mut repeated = Vec::new();
    for name in names {
        if seen.contains(&name) {
            repeated.push(name.clone());
        } else {
            seen.push(name);
        }
    }
    repeated
}

/// `Behavior\Tag`.
#[derive(Clone)]
pub struct Tag {
    name: String,
    flags: i32,
    attrs: IndexMap<String, Attr>,
}

impl Tag {
    pub const BLUNT: i32 = 0;
    pub const PURGE_WITHOUT_ATTRS: i32 = 1;
    pub const PURGE_WITHOUT_CHILDREN: i32 = 2;
    pub const ALLOW_CHILDREN: i32 = 8;
    pub const ALLOW_INSECURE_RAW_TEXT: i32 = 16;

    pub fn new(name: &str, flags: i32) -> Result<Self, Error> {
        let tag = Self {
            name: name.to_string(),
            flags,
            attrs: IndexMap::new(),
        };
        if tag.shall_purge_without_children() && !tag.shall_allow_children() {
            return Err(Error::logic(
                1625397681,
                format!("Tag {name} does not allow children, but shall be purged without them"),
            ));
        }
        Ok(tag)
    }

    /// `addAttrs()`.
    pub fn add_attrs(mut self, attrs: impl IntoIterator<Item = Attr>) -> Result<Self, Error> {
        let attrs: Vec<Attr> = attrs.into_iter().collect();
        let names: Vec<String> = attrs
            .iter()
            .map(|attr| attr.name().to_ascii_lowercase())
            .collect();
        let repeated = ambiguous(&names);
        if !repeated.is_empty() {
            return Err(Error::logic(
                1625590355,
                format!("Ambiguous attr names {}.", repeated.join(", ")),
            ));
        }
        let mut existing = Vec::new();
        for attr in &attrs {
            // exact matches, or a new prefix matching an existing attribute
            if self.get_attr(attr.name().as_bytes()).is_some()
                || (attr.is_prefix()
                    && self
                        .attrs
                        .keys()
                        .any(|current| attr.matches_name(current.as_bytes())))
            {
                existing.push(attr.name().to_string());
            }
        }
        existing.retain(|name| !name.is_empty() && name != "0");
        if !existing.is_empty() {
            return Err(Error::logic(
                1625394715,
                format!("Cannot redeclare attr names {}.", existing.join(", ")),
            ));
        }
        for (name, attr) in names.into_iter().zip(attrs) {
            self.attrs.insert(name, attr);
        }
        Ok(self)
    }

    pub fn attrs(&self) -> impl Iterator<Item = &Attr> {
        self.attrs.values()
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn flags(&self) -> i32 {
        self.flags
    }

    pub fn shall_purge_without_attrs(&self) -> bool {
        self.flags & Self::PURGE_WITHOUT_ATTRS == Self::PURGE_WITHOUT_ATTRS
    }

    pub fn shall_purge_without_children(&self) -> bool {
        self.flags & Self::PURGE_WITHOUT_CHILDREN == Self::PURGE_WITHOUT_CHILDREN
    }

    pub fn shall_allow_children(&self) -> bool {
        self.flags & Self::ALLOW_CHILDREN == Self::ALLOW_CHILDREN
    }

    pub fn shall_allow_insecure_raw_text(&self) -> bool {
        self.flags & Self::ALLOW_INSECURE_RAW_TEXT == Self::ALLOW_INSECURE_RAW_TEXT
    }

    /// `getAttr()`: by name, then the first attribute whose name or prefix matches.
    pub fn get_attr(&self, name: &[u8]) -> Option<&Attr> {
        let name = name.to_ascii_lowercase();
        if let Some(attr) = std::str::from_utf8(&name)
            .ok()
            .and_then(|name| self.attrs.get(name))
        {
            return Some(attr);
        }
        self.attrs.values().find(|attr| attr.matches_name(&name))
    }
}

/// `Behavior\HandlerInterface`: may replace the DOM node (`None` removes it).
pub trait Handler {
    fn handle(
        &self,
        node: &NodeBehavior,
        dom_node: Option<NodeId>,
        doc: &mut Document,
        context: &Context,
        behavior: &Behavior,
    ) -> Result<Option<NodeId>, Error>;
}

/// `Behavior\Comment`: secure comments are rebuilt with `htmlspecialchars()` content.
#[derive(Clone, Copy)]
pub struct Comment {
    pub secure: bool,
}

impl Handler for Comment {
    fn handle(
        &self,
        _node: &NodeBehavior,
        dom_node: Option<NodeId>,
        doc: &mut Document,
        _context: &Context,
        _behavior: &Behavior,
    ) -> Result<Option<NodeId>, Error> {
        let Some(dom_node) = dom_node.filter(|_| self.secure) else {
            return Ok(dom_node);
        };
        let mut warnings = Vec::new();
        let data = typo3_php::string::htmlspecialchars(
            &doc.text_content(dom_node),
            typo3_php::string::ENT_QUOTES,
            b"UTF-8",
            false,
            &mut typo3_php::Warnings(&mut warnings),
        );
        Ok(Some(doc.create_comment(&data)))
    }
}

/// `Behavior\CdataSection`: secure CDATA sections become trimmed text.
#[derive(Clone, Copy)]
pub struct CdataSection {
    pub secure: bool,
}

impl Handler for CdataSection {
    fn handle(
        &self,
        _node: &NodeBehavior,
        dom_node: Option<NodeId>,
        doc: &mut Document,
        _context: &Context,
        _behavior: &Behavior,
    ) -> Result<Option<NodeId>, Error> {
        let Some(dom_node) = dom_node.filter(|_| self.secure) else {
            return Ok(dom_node);
        };
        let data = typo3_php::string::trim(doc.data(dom_node)).to_vec();
        Ok(Some(doc.create_text(&data)))
    }
}

/// `Behavior\Handler\AsTextHandler`: the node serialized as text.
pub struct AsTextHandler;

impl Handler for AsTextHandler {
    fn handle(
        &self,
        _node: &NodeBehavior,
        dom_node: Option<NodeId>,
        doc: &mut Document,
        _context: &Context,
        _behavior: &Behavior,
    ) -> Result<Option<NodeId>, Error> {
        let Some(dom_node) = dom_node else {
            return Ok(None);
        };
        let html = crate::html5::save_html(doc, dom_node);
        Ok(Some(doc.create_text(&html)))
    }
}

type HandlerClosure = dyn Fn(
    &NodeBehavior,
    Option<NodeId>,
    &mut Document,
    &Context,
    &Behavior,
) -> Result<Option<NodeId>, Error>;

/// `Behavior\Handler\ClosureHandler`.
pub struct ClosureHandler {
    closure: Box<HandlerClosure>,
}

impl ClosureHandler {
    pub fn new(
        closure: impl Fn(
            &NodeBehavior,
            Option<NodeId>,
            &mut Document,
            &Context,
            &Behavior,
        ) -> Result<Option<NodeId>, Error>
        + 'static,
    ) -> Self {
        Self {
            closure: Box::new(closure),
        }
    }
}

impl Handler for ClosureHandler {
    fn handle(
        &self,
        node: &NodeBehavior,
        dom_node: Option<NodeId>,
        doc: &mut Document,
        context: &Context,
        behavior: &Behavior,
    ) -> Result<Option<NodeId>, Error> {
        (self.closure)(node, dom_node, doc, context, behavior)
    }
}

/// `Behavior\NodeHandler`: a node with a handler, applied before or after the default
/// processing.
pub struct NodeHandler {
    pub node: NodeBehavior,
    pub handler: Rc<dyn Handler>,
    pub flags: i32,
}

impl NodeHandler {
    pub const PROCESS_DEFAULTS: i32 = 1;
    pub const HANDLE_FIRST: i32 = 2;

    pub fn new(node: NodeBehavior, handler: Rc<dyn Handler>, flags: i32) -> Self {
        Self {
            node,
            handler,
            flags,
        }
    }

    pub fn shall_process_defaults(&self) -> bool {
        self.flags & Self::PROCESS_DEFAULTS == Self::PROCESS_DEFAULTS
    }

    pub fn shall_handle_first(&self) -> bool {
        self.flags & Self::HANDLE_FIRST == Self::HANDLE_FIRST
    }
}

/// `Behavior\NodeInterface` implementations.
#[derive(Clone)]
pub enum NodeBehavior {
    Tag(Rc<Tag>),
    Comment(Comment),
    CdataSection(CdataSection),
    Handler(Rc<NodeHandler>),
}

impl NodeBehavior {
    pub fn name(&self) -> String {
        match self {
            Self::Tag(tag) => tag.name().to_string(),
            Self::Comment(_) => "#comment".into(),
            Self::CdataSection(_) => "#cdata-section".into(),
            Self::Handler(handler) => handler.node.name(),
        }
    }

    pub fn as_tag(&self) -> Option<&Tag> {
        match self {
            Self::Tag(tag) => Some(tag),
            _ => None,
        }
    }

    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Tag(a), Self::Tag(b)) => Rc::ptr_eq(a, b),
            (Self::Handler(a), Self::Handler(b)) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }
}

impl From<Tag> for NodeBehavior {
    fn from(tag: Tag) -> Self {
        Self::Tag(Rc::new(tag))
    }
}

impl From<NodeHandler> for NodeBehavior {
    fn from(handler: NodeHandler) -> Self {
        Self::Handler(Rc::new(handler))
    }
}

/// `TYPO3\HtmlSanitizer\Behavior`.
#[derive(Clone)]
pub struct Behavior {
    flags: i32,
    name: String,
    nodes: IndexMap<String, NodeBehavior>,
}

impl Default for Behavior {
    fn default() -> Self {
        Self::new()
    }
}

impl Behavior {
    pub const BLUNT: i32 = 0;
    pub const ENCODE_INVALID_TAG: i32 = 1;
    pub const ENCODE_INVALID_ATTR: i32 = 2;
    pub const REMOVE_UNEXPECTED_CHILDREN: i32 = 4;
    pub const ALLOW_CUSTOM_ELEMENTS: i32 = 8;
    pub const ENCODE_INVALID_COMMENT: i32 = 16;
    pub const ENCODE_INVALID_CDATA_SECTION: i32 = 32;
    pub const ENCODE_INVALID_PROCESSING_INSTRUCTION: i32 = 64;

    pub fn new() -> Self {
        let mut nodes = IndexMap::new();
        nodes.insert(
            "#comment".to_string(),
            NodeBehavior::Comment(Comment { secure: true }),
        );
        nodes.insert(
            "#cdata-section".to_string(),
            NodeBehavior::CdataSection(CdataSection { secure: true }),
        );
        Self {
            flags: 0,
            name: "undefined".into(),
            nodes,
        }
    }

    pub fn with_flags(&self, flags: i32) -> Self {
        let mut target = self.clone();
        target.flags = flags;
        target
    }

    pub fn with_name(&self, name: &str) -> Self {
        let mut target = self.clone();
        target.name = name.to_string();
        target
    }

    pub fn with_tags(&self, tags: impl IntoIterator<Item = Tag>) -> Result<Self, Error> {
        self.with_nodes(tags.into_iter().map(NodeBehavior::from))
    }

    /// `withNodes()`: nodes by lowercase name, later declarations replace earlier ones.
    pub fn with_nodes(&self, nodes: impl IntoIterator<Item = NodeBehavior>) -> Result<Self, Error> {
        let nodes: Vec<NodeBehavior> = nodes.into_iter().collect();
        let names: Vec<String> = nodes
            .iter()
            .map(|node| node.name().to_ascii_lowercase())
            .collect();
        let repeated = ambiguous(&names);
        if !repeated.is_empty() {
            return Err(Error::logic(
                1625591503,
                format!("Ambiguous tag names {}.", repeated.join(", ")),
            ));
        }
        let mut target = self.clone();
        for (name, node) in names.into_iter().zip(nodes) {
            target.nodes.insert(name, node);
        }
        Ok(target)
    }

    /// `withoutNodes()`: without the nodes of these names or these instances.
    pub fn without_nodes(&self, nodes: &[NodeBehavior]) -> Self {
        let names: Vec<String> = nodes
            .iter()
            .map(|node| node.name().to_ascii_lowercase())
            .collect();
        let mut target = self.clone();
        target.nodes.retain(|name, node| {
            !names.contains(name) && !nodes.iter().any(|candidate| candidate.same(node))
        });
        target
    }

    pub fn flags(&self) -> i32 {
        self.flags
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn nodes(&self) -> impl Iterator<Item = (&String, &NodeBehavior)> {
        self.nodes.iter()
    }

    pub fn get_tag(&self, name: &[u8]) -> Option<&Tag> {
        self.get_node(name).and_then(NodeBehavior::as_tag)
    }

    pub fn get_node(&self, name: &[u8]) -> Option<&NodeBehavior> {
        let name = name.to_ascii_lowercase();
        std::str::from_utf8(&name)
            .ok()
            .and_then(|name| self.nodes.get(name))
    }

    pub fn has_node(&self, name: &str) -> bool {
        self.nodes.contains_key(name)
    }

    fn has_flag(&self, flag: i32) -> bool {
        self.flags & flag == flag
    }

    pub fn shall_encode_invalid_tag(&self) -> bool {
        self.has_flag(Self::ENCODE_INVALID_TAG)
    }

    pub fn shall_encode_invalid_attr(&self) -> bool {
        self.has_flag(Self::ENCODE_INVALID_ATTR)
    }

    pub fn shall_encode_invalid_comment(&self) -> bool {
        self.has_flag(Self::ENCODE_INVALID_COMMENT)
    }

    pub fn shall_encode_invalid_cdata_section(&self) -> bool {
        self.has_flag(Self::ENCODE_INVALID_CDATA_SECTION)
    }

    pub fn shall_encode_invalid_processing_instruction(&self) -> bool {
        self.has_flag(Self::ENCODE_INVALID_PROCESSING_INSTRUCTION)
    }

    pub fn shall_remove_unexpected_children(&self) -> bool {
        self.has_flag(Self::REMOVE_UNEXPECTED_CHILDREN)
    }

    pub fn shall_allow_custom_elements(&self) -> bool {
        self.has_flag(Self::ALLOW_CUSTOM_ELEMENTS)
    }
}
