//! Compares the port with upstream PHP output recorded by `Build/Scripts/rustOracle.sh typoscript`.

use std::collections::HashMap;

use serde_json::{Value, json};
use typo3_typoscript::{ArrayValue, TypoScriptArray, parse};

fn pairs(array: &TypoScriptArray) -> Value {
    array
        .iter()
        .map(|(key, value)| match value {
            ArrayValue::Value(value) => json!([key, value]),
            ArrayValue::Array(array) => json!([key, pairs(array)]),
        })
        .collect()
}

fn truncated(value: &Value) -> String {
    let text = value.to_string();
    match text.char_indices().nth(800) {
        Some((index, _)) => format!("{}…", &text[..index]),
        None => text,
    }
}

#[test]
fn matches_upstream_php() {
    let cases: Vec<Value> = serde_json::from_str(include_str!("fixtures/oracle.json")).unwrap();
    let mut failures = Vec::new();
    for case in &cases {
        let constants: HashMap<String, String> = case["constants"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(name, value)| {
                (
                    name.clone(),
                    value
                        .as_str()
                        .map_or_else(|| value.to_string(), str::to_string),
                )
            })
            .collect();
        let actual = match parse(case["source"].as_str().unwrap(), &constants) {
            Ok(ast) => json!({ "result": pairs(&ast.to_array()) }),
            Err(error) => json!({ "error": error.code }),
        };
        let expected = match case.get("error") {
            Some(code) => json!({ "error": code }),
            None => json!({ "result": case["result"] }),
        };
        if actual != expected {
            failures.push(format!(
                "{}\n  expected: {}\n  actual:   {}",
                case["name"].as_str().unwrap(),
                truncated(&expected),
                truncated(&actual)
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} cases differ from upstream:\n\n{}",
        failures.len(),
        cases.len(),
        failures
            .iter()
            .take(10)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n\n")
    );
}
