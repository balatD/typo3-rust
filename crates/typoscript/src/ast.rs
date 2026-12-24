//! Port of `TYPO3\CMS\Core\TypoScript\AST\AstBuilder` and the node classes.
//!
//! Nodes live in an arena and refer to each other by index. This keeps PHP's object
//! semantics: a node removed from the tree stays addressable from an open block, and
//! `=<` hands the very same children to the new reference node.

use std::collections::HashMap;

use indexmap::IndexMap;

use crate::Error;
use crate::modifier;
use crate::tokenizer::{Identifier, Line, SourceLine, Token, ValueToken};
use typo3_core::php::{is_int_key, truthy};

pub type NodeId = usize;

#[derive(Debug, Clone)]
struct Node {
    name: String,
    value: Option<String>,
    /// Set for `ReferenceChildNode`s created by `=<`.
    reference: Option<Identifier>,
    children: IndexMap<String, NodeId>,
    previous_value: Option<String>,
    /// The value as it was written, if it had constants.
    original_value: Option<Vec<ValueToken>>,
    /// The comments of the lines before, only with the lossless tokenizer.
    comments: Vec<Vec<Token>>,
}

impl Node {
    fn new(name: String, reference: Option<Identifier>) -> Self {
        Self {
            name,
            value: None,
            reference,
            children: IndexMap::new(),
            previous_value: None,
            original_value: None,
            comments: Vec::new(),
        }
    }
}

/// A TypoScript tree. Several roots may share one arena, as PHP shares node objects
/// between the setup, page and config trees.
#[derive(Debug, Clone)]
pub struct Ast {
    nodes: Vec<Node>,
    root: NodeId,
}

impl Default for Ast {
    fn default() -> Self {
        Self {
            nodes: vec![Node::new(String::new(), None)],
            root: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArrayValue {
    Value(String),
    Array(TypoScriptArray),
}

/// The classic TypoScript array (`foo` => value, `foo.` => children) in source order.
pub type TypoScriptArray = IndexMap<String, ArrayValue>;

pub(crate) fn build(
    lines: &[SourceLine],
    constants: &HashMap<String, String>,
) -> Result<Ast, Error> {
    let mut ast = Ast::default();
    ast.build_into(lines, constants)?;
    Ok(ast)
}

impl Ast {
    /// `AstBuilder::build()` on an existing tree, as the include tree builds it file by file;
    /// with lossless lines also `CommentAwareAstBuilder::build()`.
    pub(crate) fn build_into(
        &mut self,
        lines: &[SourceLine],
        constants: &HashMap<String, String>,
    ) -> Result<(), Error> {
        let ast = self;
        let mut blocks = vec![ast.root];
        let mut comments: Vec<Vec<Token>> = Vec::new();
        for (index, source) in lines.iter().enumerate() {
            let current = *blocks.last().expect("the root block is never popped");
            let node = match &source.line {
                Line::Assignment { identifier, value } => {
                    let node = ast.get_or_add(current, identifier);
                    ast.keep_original_value(node, value);
                    let previous = ast.nodes[node].value.replace(render(value, constants));
                    ast.nodes[node].previous_value = previous;
                    Some(node)
                }
                Line::BlockOpen(identifier) => {
                    blocks.push(ast.get_or_add(current, identifier));
                    blocks.last().copied()
                }
                Line::BlockClose => {
                    if blocks.len() > 1 {
                        blocks.pop();
                    }
                    None
                }
                Line::Unset(identifier) => {
                    ast.unset(current, identifier);
                    None
                }
                Line::Copy { identifier, source } => ast.copy(current, identifier, source),
                Line::Function {
                    identifier,
                    name,
                    argument,
                } => {
                    let node = ast.get_or_add(current, identifier);
                    let original = ast.nodes[node].value.as_deref();
                    ast.nodes[node].value =
                        modifier::evaluate(name, &render(argument, constants), original)?;
                    if ast.nodes[node].value.is_some() {
                        ast.keep_original_value(node, argument);
                    }
                    Some(node)
                }
                Line::Reference { identifier, source } => {
                    Some(ast.reference(current, identifier, source))
                }
                Line::Comment => {
                    match lines.get(index + 1).map(|next| &next.line) {
                        None | Some(Line::Empty) if current == ast.root => {
                            comments.push(source.tokens.clone());
                            ast.nodes[current].comments.append(&mut comments);
                        }
                        Some(
                            Line::Comment
                            | Line::Assignment { .. }
                            | Line::BlockOpen(_)
                            | Line::Copy { .. }
                            | Line::Function { .. }
                            | Line::Reference { .. },
                        ) => comments.push(source.tokens.clone()),
                        _ => {}
                    }
                    None
                }
                Line::Condition(_)
                | Line::ConditionElse
                | Line::ConditionStop
                | Line::Import(_)
                | Line::Empty
                | Line::Invalid => None,
            };
            if let Some(node) = node {
                ast.nodes[node].comments.append(&mut comments);
            }
        }
        Ok(())
    }

    fn keep_original_value(&mut self, node: NodeId, value: &[ValueToken]) {
        if value
            .iter()
            .any(|token| matches!(token, ValueToken::Constant(_)))
        {
            self.nodes[node].original_value = Some(value.to_vec());
        }
    }
}

/// `(string)` of a value token stream, resolving `{$constants}` that exist.
fn render(tokens: &[ValueToken], constants: &HashMap<String, String>) -> String {
    tokens
        .iter()
        .map(|token| match token {
            ValueToken::Value(value) => value.clone(),
            ValueToken::Newline => "\n".to_string(),
            ValueToken::Constant(expression) => {
                constant_value(expression, constants).unwrap_or_else(|| expression.clone())
            }
        })
        .collect()
}

/// `{$a ?? $b}`: the first existing constant.
fn constant_value(expression: &str, constants: &HashMap<String, String>) -> Option<String> {
    let inner = expression.trim_end_matches('}').trim_start_matches('{');
    let names = typo3_core::php::trim_explode(" ?? ", inner, true);
    if names.is_empty() || !names.iter().all(|name| name.starts_with('$')) {
        return None;
    }
    names
        .iter()
        .find_map(|name| constants.get(&name[1..]).cloned())
}

impl Ast {
    pub fn to_array(&self) -> TypoScriptArray {
        self.array(self.root)
    }

    /// `RootNode::flatten()`: "a.b" => value; dots inside names are escaped with a backslash.
    pub fn flatten(&self) -> IndexMap<String, String> {
        let mut flat = IndexMap::new();
        let mut next_int_key = 0;
        for &child in self.nodes[self.root].children.values() {
            let mut child_flat = IndexMap::new();
            self.flatten_into(child, "", &mut child_flat);
            // array_merge() renumbers integer keys, which only top-level names can be.
            for (key, value) in child_flat {
                if is_int_key(&key) {
                    flat.insert(next_int_key.to_string(), value);
                    next_int_key += 1;
                } else {
                    flat.insert(key, value);
                }
            }
        }
        flat
    }

    fn flatten_into(&self, id: NodeId, prefix: &str, flat: &mut IndexMap<String, String>) {
        let node = &self.nodes[id];
        let name = format!("{prefix}{}", node.name.replace('.', "\\."));
        if let Some(value) = &node.value {
            flat.insert(name.clone(), value.clone());
        }
        for &child in node.children.values() {
            self.flatten_into(child, &format!("{name}."), flat);
        }
    }

    pub fn root(&self) -> NodeId {
        self.root
    }

    pub fn name(&self, id: NodeId) -> &str {
        &self.nodes[id].name
    }

    pub fn value(&self, id: NodeId) -> Option<&str> {
        self.nodes[id].value.as_deref()
    }

    /// The value before the last assignment.
    pub fn previous_value(&self, id: NodeId) -> Option<&str> {
        self.nodes[id].previous_value.as_deref()
    }

    /// The value with the names of its constants, `None` if it has none.
    pub fn original_value(&self, id: NodeId) -> Option<String> {
        let tokens = self.nodes[id].original_value.as_ref()?;
        Some(render(tokens, &HashMap::new()))
    }

    /// The source of `=<`.
    pub fn reference_source(&self, id: NodeId) -> Option<String> {
        self.nodes[id].reference.as_ref().map(Identifier::to_path)
    }

    pub fn comments(&self, id: NodeId) -> &[Vec<Token>] {
        &self.nodes[id].comments
    }

    /// `setIdentifier()`: the identifiers of the tree by node.
    pub fn identifiers(&self, identifier: &str) -> HashMap<NodeId, String> {
        let mut identifiers = HashMap::new();
        self.add_identifiers(self.root, identifier, &mut identifiers);
        identifiers
    }

    fn add_identifiers(&self, id: NodeId, name: &str, identifiers: &mut HashMap<NodeId, String>) {
        let identifier = crate::xxh3(name);
        for (index, &child) in self.nodes[id].children.values().enumerate() {
            self.add_identifiers(child, &format!("{identifier}{index}"), identifiers);
        }
        identifiers.insert(id, identifier);
    }

    /// `AstSortChildrenVisitor`: `ksort()` with `SORT_FLAG_CASE | SORT_STRING` in all nodes.
    pub fn sort_children(&mut self) {
        for node in &mut self.nodes {
            node.children
                .sort_by(|a, _, b, _| a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase()));
        }
    }

    pub fn children(&self, id: NodeId) -> Vec<NodeId> {
        self.nodes[id].children.values().copied().collect()
    }

    pub(crate) fn child_by_name(&self, parent: NodeId, name: &str) -> Option<NodeId> {
        self.child(parent, name)
    }

    /// A new root in the same arena, holding the given nodes themselves (not copies).
    pub(crate) fn new_root(&mut self, children: &[NodeId]) -> NodeId {
        self.nodes.push(Node::new(String::new(), None));
        let root = self.nodes.len() - 1;
        for &child in children {
            self.add_child(root, child);
        }
        root
    }

    /// `SetupConfigMerger::merge()`: page `config.` over global `config.`. Like upstream it
    /// writes into the shared global config nodes.
    pub(crate) fn merge_config(
        &mut self,
        config: Option<NodeId>,
        page_config: Option<NodeId>,
    ) -> NodeId {
        let children = config
            .map(|config| self.children(config))
            .unwrap_or_default();
        let result = self.new_root(&children);
        if let Some(page_config) = page_config {
            self.merge_recursive(page_config, result);
        }
        result
    }

    fn merge_recursive(&mut self, from: NodeId, to: NodeId) {
        for from_child in self.children(from) {
            let name = self.nodes[from_child].name.clone();
            let Some(to_child) = self.child(to, &name) else {
                self.add_child(to, from_child);
                continue;
            };
            if let Some(value) = self.nodes[from_child].value.clone() {
                self.nodes[to_child].value = Some(value);
            }
            self.merge_recursive(from_child, to_child);
        }
    }

    pub(crate) fn add_value_child(&mut self, parent: NodeId, name: &str, value: &str) {
        let id = self.add_new(parent, name, None);
        self.nodes[id].value = Some(value.to_string());
    }

    pub(crate) fn array_of(&self, id: NodeId) -> TypoScriptArray {
        self.array(id)
    }

    pub(crate) fn remove_child_by_name(&mut self, parent: NodeId, name: &str) {
        self.remove_child(parent, name);
    }

    fn array(&self, id: NodeId) -> TypoScriptArray {
        let mut result = IndexMap::new();
        for &child_id in self.nodes[id].children.values() {
            let child = &self.nodes[child_id];
            // b/w compat of `=<`: ContentObjectRenderer resolves "< path" values lazily.
            let value = match &child.reference {
                Some(source) => Some(format!("< {}", source.to_path())),
                None => child.value.clone(),
            };
            if let Some(value) = value {
                result.insert(child.name.clone(), ArrayValue::Value(value));
            }
            if !child.children.is_empty() {
                result.insert(
                    format!("{}.", child.name),
                    ArrayValue::Array(self.array(child_id)),
                );
            }
        }
        result
    }

    fn child(&self, parent: NodeId, name: &str) -> Option<NodeId> {
        self.nodes[parent].children.get(name).copied()
    }

    fn add_child(&mut self, parent: NodeId, child: NodeId) {
        let name = self.nodes[child].name.clone();
        self.nodes[parent].children.insert(name, child);
    }

    fn add_new(&mut self, parent: NodeId, name: &str, reference: Option<Identifier>) -> NodeId {
        self.nodes.push(Node::new(name.to_string(), reference));
        let id = self.nodes.len() - 1;
        self.add_child(parent, id);
        id
    }

    fn remove_child(&mut self, parent: NodeId, name: &str) {
        self.nodes[parent].children.shift_remove(name);
    }

    fn deep_clone(&mut self, id: NodeId) -> NodeId {
        let mut node = self.nodes[id].clone();
        for (name, child) in self.nodes[id].children.clone() {
            node.children.insert(name, self.deep_clone(child));
        }
        self.nodes.push(node);
        self.nodes.len() - 1
    }

    fn get_or_add(&mut self, current: NodeId, identifier: &Identifier) -> NodeId {
        identifier.parts.iter().fold(current, |node, part| {
            self.child(node, part)
                .unwrap_or_else(|| self.add_new(node, part, None))
        })
    }

    fn unset(&mut self, current: NodeId, identifier: &Identifier) {
        let mut node = current;
        for (index, part) in identifier.parts.iter().enumerate() {
            let Some(found) = self.child(node, part) else {
                return;
            };
            if index + 1 < identifier.parts.len() {
                node = found;
            } else {
                self.remove_child(node, part);
            }
        }
    }

    fn copy(
        &mut self,
        current: NodeId,
        target: &Identifier,
        source: &Identifier,
    ) -> Option<NodeId> {
        let mut source_node = if source.relative { current } else { self.root };
        for part in &source.parts {
            match self.child(source_node, part) {
                Some(found) => source_node = found,
                None => return None,
            }
        }
        let is_source_value_null = self.nodes[source_node].value.is_none();

        let (name, path) = target
            .parts
            .split_last()
            .expect("the tokenizer rejects empty targets");
        let parent = path.iter().fold(current, |node, part| {
            self.child(node, part)
                .unwrap_or_else(|| self.add_new(node, part, None))
        });

        let mut existing = None;
        let mut existing_value = None;
        if is_source_value_null {
            existing = self.child(parent, name);
            existing_value = existing.and_then(|id| self.nodes[id].value.clone());
        } else {
            self.remove_child(parent, name);
        }

        let target_node = match existing.filter(|&id| self.nodes[id].reference.is_some()) {
            Some(reference) => {
                let children: Vec<NodeId> =
                    self.nodes[source_node].children.values().copied().collect();
                for child in children {
                    let clone = self.deep_clone(child);
                    self.add_child(reference, clone);
                }
                reference
            }
            None => {
                let clone = self.deep_clone(source_node);
                self.nodes[clone].name = name.clone();
                self.add_child(parent, clone);
                clone
            }
        };
        if is_source_value_null && truthy(existing_value.as_deref()) {
            self.nodes[target_node].value = existing_value;
        }
        Some(target_node)
    }

    fn reference(&mut self, current: NodeId, target: &Identifier, source: &Identifier) -> NodeId {
        let mut node = current;
        for (index, part) in target.parts.iter().enumerate() {
            let is_last = index + 1 == target.parts.len();
            node = match (self.child(node, part), is_last) {
                (Some(existing), false) => existing,
                (None, false) => self.add_new(node, part, None),
                (None, true) => self.add_new(node, part, Some(source.clone())),
                (Some(existing), true) => {
                    let children = self.nodes[existing].children.clone();
                    self.remove_child(node, part);
                    let reference = self.add_new(node, part, Some(source.clone()));
                    self.nodes[reference].children = children;
                    reference
                }
            };
        }
        node
    }
}
