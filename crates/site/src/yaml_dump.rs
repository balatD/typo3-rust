//! `Yaml::dump()` of symfony/yaml (`Dumper`, `Inline::dump()`, `Escaper`) for values of any
//! depth in block style, as upstream writes site configurations and settings.

use std::sync::LazyLock;

use regex::Regex;

use crate::value::{Array, Key, Value, float_to_string};

const INDENTATION: usize = 2;

/// `Yaml::dump($value, 99, 2)`; `sequences` adds `DUMP_EMPTY_ARRAY_AS_SEQUENCE |
/// DUMP_OBJECT_AS_MAP`.
pub fn dump(value: &Value, sequences: bool) -> String {
    block(value, 0, sequences)
}

/// The entries of an array or (as map) an object that are written as a block.
fn block_entries(value: &Value, sequences: bool) -> Option<(&Array, bool)> {
    match value {
        Value::Array(array) if !array.is_empty() => Some((array, !array.is_list())),
        Value::Object(object) if sequences && !object.is_empty() => Some((object, true)),
        _ => None,
    }
}

fn block(value: &Value, indent: usize, sequences: bool) -> String {
    let prefix = " ".repeat(indent);
    let Some((entries, is_map)) = block_entries(value, sequences) else {
        return format!("{prefix}{}", inline(value, sequences));
    };
    let mut output = String::new();
    for (key, value) in entries.iter() {
        let key = if is_map {
            format!("{}:", inline_key(key))
        } else {
            "-".to_string()
        };
        if block_entries(value, sequences).is_some() {
            let nested = block(value, indent + INDENTATION, sequences);
            output.push_str(&format!("{prefix}{key}\n{nested}"));
        } else {
            output.push_str(&format!("{prefix}{key} {}\n", inline(value, sequences)));
        }
    }
    output
}

fn inline_key(key: &Key) -> String {
    match key {
        Key::Int(int) => int.to_string(),
        Key::String(string) => scalar(string),
    }
}

/// `Inline::dump()`; arrays and objects that get here are empty or cannot be written.
fn inline(value: &Value, sequences: bool) -> String {
    match value {
        Value::Null => "null".to_string(),
        Value::Bool(bool) => bool.to_string(),
        Value::Int(int) => int.to_string(),
        Value::Float(float) => dump_float(*float),
        Value::String(string) => scalar(string),
        Value::Array(_) if sequences => "[]".to_string(),
        Value::Object(_) if !sequences => "null".to_string(),
        Value::Array(_) | Value::Object(_) => "{  }".to_string(),
    }
}

fn dump_float(float: f64) -> String {
    if float.is_nan() {
        return ".NaN".to_string();
    }
    if float.is_infinite() {
        return if float > 0.0 { ".Inf" } else { "-.Inf" }.to_string();
    }
    let text = float_to_string(float);
    if float.floor() == float && text.parse() == Ok(float) && !text.contains('E') {
        return format!("{text}.0");
    }
    text
}

static NEEDS_QUOTES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"[\s\x{180E}'":{}\[\],&*#?]|\A[-?|<>=!%@`\p{Zs}\x{FEFF}]"#)
        .expect("quoting pattern")
});

/// Integers, octal and hexadecimal numbers with separators, and timestamps.
static LOOKS_TYPED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?x)^(?:
            [+-]?[0-9][0-9_]*(?:\.[0-9_]+)?
            |[+-]?0o[0-7_]+
            |0x[0-9a-fA-F_]+
            |[0-9]{4}-[0-9]{1,2}-[0-9]{1,2}
            (?:(?:[Tt]|[\ \t]+)[0-9]{1,2}:[0-9]{2}:[0-9]{2}(?:\.[0-9]*)?
            (?:[\ \t]*(?:Z|[-+][0-9]{1,2}(?::[0-9]{2})?))?)?
        )$",
    )
    .expect("typed pattern")
});

fn scalar(string: &str) -> String {
    if string.is_empty() {
        return "''".to_string();
    }
    if typo3_core::php::numeric(string).is_some()
        && !string.contains(['\u{c}', '\n', '\r', '\t', '\u{b}'])
    {
        return format!("'{string}'");
    }
    if string
        .bytes()
        .any(|byte| matches!(byte, 0x01..=0x06 | 0x0e..=0x1a | 0x1c..=0x1f))
    {
        return format!("!!binary {}", base64(string.as_bytes()));
    }
    let escaped = string.chars().any(|c| {
        matches!(
            c,
            '\0'..='\x1f' | '\x7f' | '\u{85}' | '\u{a0}' | '\u{2028}' | '\u{2029}'
        )
    });
    if escaped {
        return double_quoted(string);
    }
    let reserved = matches!(
        string.to_ascii_lowercase().as_str(),
        "null"
            | "~"
            | "true"
            | "false"
            | "y"
            | "n"
            | "yes"
            | "no"
            | "on"
            | "off"
            | ".inf"
            | ".nan"
            | "..."
    );
    if reserved || NEEDS_QUOTES.is_match(string) {
        let single = format!("'{}'", string.replace('\'', "''"));
        if string.contains('\'') {
            let double = double_quoted(string);
            if double.len() < single.len() {
                return double;
            }
        }
        return single;
    }
    if LOOKS_TYPED.is_match(string) {
        return format!("'{string}'");
    }
    string.to_string()
}

fn double_quoted(string: &str) -> String {
    let mut output = String::from("\"");
    for c in string.chars() {
        match c {
            '\\' => output.push_str("\\\\"),
            '"' => output.push_str("\\\""),
            '\0' => output.push_str("\\0"),
            '\x07' => output.push_str("\\a"),
            '\x08' => output.push_str("\\b"),
            '\t' => output.push_str("\\t"),
            '\n' => output.push_str("\\n"),
            '\x0b' => output.push_str("\\v"),
            '\x0c' => output.push_str("\\f"),
            '\r' => output.push_str("\\r"),
            '\x1b' => output.push_str("\\e"),
            '\x7f' => output.push_str("\\x7f"),
            '\u{85}' => output.push_str("\\N"),
            '\u{a0}' => output.push_str("\\_"),
            '\u{2028}' => output.push_str("\\L"),
            '\u{2029}' => output.push_str("\\P"),
            c => output.push(c),
        }
    }
    output.push('"');
    output
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut output = String::new();
    for chunk in bytes.chunks(3) {
        let bits = chunk.iter().enumerate().fold(0_u32, |bits, (index, byte)| {
            bits | u32::from(*byte) << (16 - index * 8)
        });
        for index in 0..4 {
            if index <= chunk.len() {
                output.push(ALPHABET[(bits >> (18 - index * 6) & 63) as usize] as char);
            } else {
                output.push('=');
            }
        }
    }
    output
}
