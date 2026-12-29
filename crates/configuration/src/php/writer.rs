//! Writes YAML as `converter/YamlWriter.php` does: in blocks, with short references, paths and
//! conditions in one line.

use std::sync::LazyLock;

use regex::{Captures, Regex};
use typo3_site::value::float_export;
use typo3_site::yaml_dump;

use super::value::key_value;
use crate::{Array, Value};

const FLOW: [&str; 6] = ["path", "when", "$get", "isset", "isArray", "enabled"];
const WIDTH: usize = 100;

/// `has_flow` is false for files whose keys have no meaning here.
pub fn write(value: &Value, has_flow: bool) -> String {
    let yaml = match value {
        Value::Array(array) if !array.is_empty() => block(array, 0, has_flow).join("\n"),
        value => inline(value),
    };
    wrap_lines(&yaml) + "\n"
}

fn block(array: &Array, indentation: usize, has_flow: bool) -> Vec<String> {
    let mut lines = Vec::new();
    let is_list = array.is_list();
    for (key, value) in array.iter() {
        let spaces = " ".repeat(indentation);
        let prefix = match is_list {
            true => format!("{spaces}-"),
            false => format!("{spaces}{}:", inline(&key_value(key.clone()))),
        };
        let nested = match value {
            Value::Array(nested) if !nested.is_empty() => nested,
            value => {
                lines.push(format!("{prefix} {}", inline(value)));
                continue;
            }
        };
        if has_flow && key.as_str().is_some_and(|key| FLOW.contains(&key)) {
            let flow = format!("{prefix} {}", inline(value));
            if flow.len() <= WIDTH {
                lines.push(flow);
                continue;
            }
        }
        let mut rest = block(nested, indentation + 2, has_flow);
        if is_list && !nested.is_list() {
            let first = rest.remove(0);
            lines.push(format!("{prefix} {}", first.trim_start_matches(' ')));
        } else {
            lines.push(prefix);
        }
        lines.extend(rest);
    }
    lines
}

fn inline(value: &Value) -> String {
    match value {
        Value::Array(array) if array.is_list() => {
            let values: Vec<String> = array.values().map(inline).collect();
            format!("[{}]", values.join(", "))
        }
        Value::Array(array) => {
            let entries = array.iter();
            let entries: Vec<String> = entries
                .map(|(key, value)| {
                    format!("{}: {}", inline(&key_value(key.clone())), inline(value))
                })
                .collect();
            format!("{{ {} }}", entries.join(", "))
        }
        // `yaml_dump` rounds as Symfony does
        Value::Float(number) if number.is_finite() => float_export(*number),
        value => yaml_dump::dump(value, true)
            .trim_end_matches('\n')
            .to_string(),
    }
}

/// Writes a string with line breaks on several lines.
fn wrap_lines(yaml: &str) -> String {
    static TEXT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?m)^((?:- | )*)(.*?: )?"((?:[^"\\]|\\.)*)"$"#).expect("a valid expression")
    });
    static ESCAPE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\\(.)( ?)").expect("a valid expression"));
    let wrapped = TEXT.replace_all(yaml, |text: &Captures| {
        let line = " ".repeat(text[1].len() + 2);
        let wrapped = ESCAPE.replace_all(&text[3], |escape: &Captures| match &escape[1] {
            "n" if escape[2].is_empty() => format!("\\n\\\n{line}"),
            "n" => format!("\\n\\\n{line}\\ "),
            _ => escape[0].to_string(),
        });
        if wrapped == text[3] {
            return text[0].to_string();
        }
        let key = text.get(2).map_or("", |key| key.as_str());
        format!("{}{key}\"\\\n{line}{wrapped}\"", &text[1])
    });
    wrapped.into_owned()
}
