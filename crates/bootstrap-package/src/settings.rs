//! `TypoScriptUtility`: the constants of the TypoScript.

use typo3_php::{Array, Key, Value};

/// `getConstants()`: by their full names, from the tree with dotted keys.
pub fn flatten(tree: &Array) -> Vec<(String, Value)> {
    let mut constants = Vec::new();
    collect(tree, "", &mut constants);
    constants
}

fn collect(tree: &Array, prefix: &str, constants: &mut Vec<(String, Value)>) {
    for (name, value) in tree.iter() {
        let name = format!("{prefix}{}", typo3_frontend::extension::key_string(name));
        match value {
            Value::Array(nested) => collect(nested, &name, constants),
            value => constants.push((name, value.clone())),
        }
    }
}

/// `getConstantsByPrefix()` and `unflatten()`: a constant below another one replaces its value.
pub fn constants_below(tree: &Array, prefix: &str) -> Array {
    let prefix = format!("{prefix}.");
    let mut output = Array::new();
    for (name, value) in flatten(tree) {
        if let Some(name) = name.strip_prefix(&prefix) {
            insert(&mut output, name, value);
        }
    }
    output
}

fn insert(output: &mut Array, name: &str, value: Value) {
    let Some((first, rest)) = name.split_once('.') else {
        output.insert(name, value);
        return;
    };
    let mut nested = match output.get(&Key::from(first)) {
        Some(Value::Array(nested)) => nested.clone(),
        _ => Array::new(),
    };
    insert(&mut nested, rest, value);
    output.insert(first, nested);
}
