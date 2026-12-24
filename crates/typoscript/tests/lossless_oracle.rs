//! Compares `LosslessTokenizer` and `CommentAwareAstBuilder` with upstream PHP output recorded by
//! `Build/Scripts/rustOracle.sh typoscript lossless`.

use std::collections::HashMap;
use std::path::Path;

use serde_json::{Value, json};
use sha1::{Digest, Sha1};
use typo3_typoscript::include_tree::{IncludeKind, IncludeTree, Visitors};
use typo3_typoscript::tokenizer::{Line, source_of, source_of_lines};
use typo3_typoscript::{Ast, Error, NodeId, lossless};

fn line_name(line: &Line) -> &'static str {
    match line {
        Line::Assignment { .. } => "IdentifierAssignment",
        Line::BlockOpen(_) => "IdentifierBlockOpen",
        Line::BlockClose => "BlockClose",
        Line::Unset(_) => "IdentifierUnset",
        Line::Copy { .. } => "IdentifierCopy",
        Line::Reference { .. } => "IdentifierReference",
        Line::Function { .. } => "IdentifierFunction",
        Line::Condition(_) => "Condition",
        Line::ConditionElse => "ConditionElse",
        Line::ConditionStop => "ConditionStop",
        Line::Import(_) => "Import",
        Line::Empty => "Empty",
        Line::Comment => "Comment",
        Line::Invalid => "Invalid",
    }
}

fn dump(ast: &Ast, id: NodeId, identifiers: &HashMap<NodeId, String>) -> Value {
    json!([
        identifiers[&id],
        ast.name(id),
        ast.value(id),
        ast.previous_value(id),
        ast.original_value(id),
        ast.reference_source(id),
        ast.comments(id)
            .iter()
            .map(|comment| source_of(comment))
            .collect::<Vec<_>>(),
        ast.children(id)
            .into_iter()
            .map(|child| dump(ast, child, identifiers))
            .collect::<Vec<_>>(),
    ])
}

fn result(source: &str, constants: HashMap<String, String>) -> Result<Value, Error> {
    let lines = lossless::tokenize(source)?;
    let mut tree = IncludeTree::of_source(IncludeKind::Site, "", Some(source))?;
    let mut visitors = Visitors {
        ast: Some(Ast::default()),
        ast_constants: constants,
        ..Default::default()
    };
    tree.traverse(false, &mut visitors)?;
    let mut ast = visitors.ast.take().unwrap();
    let identifiers = ast.identifiers("oracle");
    let mut result = json!({
        "lines": lines
            .iter()
            .map(|line| {
                let tokens: Vec<Value> = line
                    .tokens
                    .iter()
                    .map(|token| json!([token.kind as i64, token.value, token.line, token.column]))
                    .collect();
                json!([line_name(&line.line), tokens])
            })
            .collect::<Vec<_>>(),
        "source": source_of_lines(&lines),
        "ast": dump(&ast, ast.root(), &identifiers),
    });
    ast.sort_children();
    result["sorted"] = dump(&ast, ast.root(), &identifiers);
    let flat: Vec<Value> = ast
        .flatten()
        .into_iter()
        .map(|(name, value)| json!([name, value]))
        .collect();
    if !flat.is_empty() {
        result["flat"] = flat.into();
    }
    Ok(result)
}

#[test]
fn matches_upstream_php() {
    let cases: Vec<Value> = serde_json::from_str(include_str!("fixtures/lossless.json")).unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut failures = Vec::new();
    for case in &cases {
        let name = case["name"].as_str().unwrap();
        let constants = case["constants"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(name, value)| {
                let text = value
                    .as_str()
                    .map_or_else(|| value.to_string(), str::to_string);
                (name.clone(), text)
            })
            .collect();
        let source = match case["source"].as_str() {
            Some(source) => source.to_string(),
            None => std::fs::read_to_string(root.join(name)).unwrap(),
        };
        let actual =
            result(&source, constants).unwrap_or_else(|error| json!({ "error": error.code }));
        if let Some(hash) = case["hash"].as_str() {
            let digest = Sha1::digest(actual.to_string());
            let actual: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
            if actual != hash {
                failures.push(format!("{name}: other hash"));
            }
        } else if actual != case["result"] {
            failures.push(format!(
                "{name}\n  source:   {source:?}\n  expected: {}\n  actual:   {actual}",
                case["result"]
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} cases differ from upstream:\n\n{}",
        failures.len(),
        cases.len(),
        failures[..failures.len().min(8)].join("\n\n")
    );
}
