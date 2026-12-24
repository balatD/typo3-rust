//! The include and TypoScript trees as the Fluid templates read them.

use std::collections::HashMap;
use std::rc::Rc;

use typo3_backend_utility::diff::{Granularity, diff};
use typo3_fluid::view_helper::ArgumentDefinitions;
use typo3_fluid::{ArgumentDefinition, Invocation, ViewHelper, ViewHelperRegistry};
use typo3_php::{Array, Object, Value};
use typo3_typoscript::include_tree::{IncludeId, IncludeKind, IncludeTree, SyntaxError};
use typo3_typoscript::tokenizer::{source_of, source_of_lines};
use typo3_typoscript::{Ast, NodeId};

use super::Condition;

/// A stream of tokens or lines: an object, so an empty one is still true in conditions.
struct Stream(String);

impl Object for Stream {
    fn class_name(&self) -> &str {
        "TYPO3\\CMS\\Core\\TypoScript\\Tokenizer\\Token\\TokenStream"
    }

    fn to_php_string(&self) -> Option<Vec<u8>> {
        Some(self.0.clone().into_bytes())
    }
}

fn stream(source: Option<String>) -> Value {
    source.map_or(Value::Null, |source| Value::object(Stream(source)))
}

/// An include with what it includes.
pub(super) fn include(tree: &IncludeTree, identifiers: &[String], id: IncludeId) -> Value {
    let include_node = &tree.nodes[id];
    let children: Array = include_node
        .children
        .iter()
        .map(|&child| include(tree, identifiers, child))
        .collect();
    let is_record = include_node.kind == IncludeKind::SysTemplate;
    let entries = [
        ("identifier", Value::from(identifiers[id].as_str())),
        ("type", Value::from(include_node.kind.name())),
        ("name", Value::from(include_node.name.as_str())),
        (
            "lineStream",
            stream(include_node.lines.as_deref().map(source_of_lines)),
        ),
        ("sysTemplateRecord", Value::Bool(is_record)),
        ("root", Value::Bool(include_node.root)),
        ("clear", Value::Bool(include_node.clear)),
        ("pid", Value::from(include_node.pid)),
        ("children", Value::Bool(!children.is_empty())),
        ("nextChild", Value::Array(children)),
    ];
    Value::Array(entries.into_iter().collect())
}

pub(super) fn errors(tree: &IncludeTree, identifiers: &[String], errors: &[SyntaxError]) -> Value {
    let error = |error: &SyntaxError| {
        let include: Array = [
            ("name", tree.nodes[error.include].name.as_str()),
            ("identifier", identifiers[error.include].as_str()),
        ]
        .into_iter()
        .collect();
        let entries = [
            ("type", Value::from(error.kind)),
            ("include", Value::Array(include)),
            ("lineNumber", Value::Int(error.line as i64)),
        ];
        Value::Array(entries.into_iter().collect())
    };
    Value::Array(errors.iter().map(error).collect())
}

/// A TypoScript object with its children.
pub(super) fn node(ast: &Ast, identifiers: &HashMap<NodeId, String>, id: NodeId) -> Value {
    let children: Array = ast
        .children(id)
        .into_iter()
        .map(|child| node(ast, identifiers, child))
        .collect();
    let comments: Array = ast
        .comments(id)
        .iter()
        .map(|comment| stream(Some(source_of(comment))))
        .collect();
    let entries = [
        ("identifier", Value::from(identifiers[&id].as_str())),
        ("name", Value::from(ast.name(id))),
        ("value", Value::from(ast.value(id))),
        ("valueNull", Value::Bool(ast.value(id).is_none())),
        ("originalValueTokenStream", stream(ast.original_value(id))),
        ("referenceSourceStream", stream(ast.reference_source(id))),
        ("comments", Value::Array(comments)),
        ("children", Value::Bool(!children.is_empty())),
        ("nextChild", Value::Array(children)),
    ];
    Value::Array(entries.into_iter().collect())
}

/// The conditions and the number of active ones.
pub(super) fn conditions(conditions: &[Condition]) -> (Value, Value) {
    let count = conditions.iter().filter(|c| c.active).count();
    let condition = |condition: &Condition| {
        let entries = [
            ("value", Value::from(condition.value.as_str())),
            ("originalValue", Value::from(condition.original.as_deref())),
            ("hash", Value::from(condition.hash.as_str())),
            ("active", Value::Bool(condition.active)),
        ];
        Value::Array(entries.into_iter().collect())
    };
    let list: Array = conditions.iter().map(condition).collect();
    (Value::Array(list), Value::Int(count as i64))
}

/// `backend:typoScript.fineDiff`.
struct FineDiff;

const FINE_DIFF: &str = "TYPO3\\CMS\\Backend\\ViewHelpers\\TypoScript\\FineDiffViewHelper";

impl ViewHelper for FineDiff {
    fn class_name(&self) -> &str {
        FINE_DIFF
    }

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> typo3_fluid::Result<()> {
        for (name, description) in [("from", "Source string"), ("to", "Target string")] {
            arguments.register(ArgumentDefinition::new(name, "string", description).required())?;
        }
        Ok(())
    }

    fn render(&self, this: &Invocation) -> typo3_fluid::Result<Value> {
        let argument = |name: &str| crate::php::to_string(&this.argument(name));
        let html = diff(&argument("from"), &argument("to"), Granularity::Word);
        Ok(Value::from(html))
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

pub(crate) fn register(registry: &ViewHelperRegistry) {
    registry.register(FINE_DIFF, || Rc::new(FineDiff) as Rc<dyn ViewHelper>);
}
