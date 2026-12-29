//! `Symfony\Component\Yaml\Yaml::parse()` semantics on top of the YAML 1.2 parser
//! `saphyr-parser`: the parser handles the syntax, this module resolves scalars, keys,
//! duplicate keys, merge keys and tags the way Symfony YAML 7.4 does.

use std::collections::HashMap;

use saphyr_parser::{Event, Marker, Parser, ScalarStyle, Tag};
use typo3_core::php::{numeric, trim};

use crate::value::{Array, Key, Value};

/// A `Symfony\Component\Yaml\Exception\ParseException`. Messages are the parser's own
/// and differ from Symfony's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub message: String,
}

impl ParseError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

/// `Yaml::parse()`; `object_for_map` is `Yaml::PARSE_OBJECT_FOR_MAP`.
pub fn parse(source: &str, object_for_map: bool) -> Result<Value, ParseError> {
    parse_with(source, object_for_map, None)
}

/// `parse()` for a file from elsewhere: an error when collections are nested deeper than `depth`,
/// or when it has more than `nodes` values, those of repeated references included.
pub fn parse_limited(source: &str, depth: usize, nodes: usize) -> Result<Value, ParseError> {
    parse_with(source, false, Some((depth, nodes)))
}

fn count(value: &Value) -> usize {
    match value {
        Value::Array(array) | Value::Object(array) => 1 + array.values().map(count).sum::<usize>(),
        _ => 1,
    }
}

fn parse_with(
    source: &str,
    object_for_map: bool,
    limits: Option<(usize, usize)>,
) -> Result<Value, ParseError> {
    let mut found = 0;
    let mut builder = Builder {
        object_for_map,
        anchors: HashMap::new(),
        stack: Vec::new(),
        root: None,
    };
    let lines: Vec<&str> = source.lines().collect();
    let mut flow_starts = Vec::new();
    let mut documents = 0;
    for event in Parser::new_from_str(source) {
        let (event, span) = event.map_err(|error| ParseError::new(error.to_string()))?;
        let flow = span.end.index() > span.start.index();
        match &event {
            Event::Scalar(
                _,
                ScalarStyle::Plain | ScalarStyle::SingleQuoted | ScalarStyle::DoubleQuoted,
                ..,
            ) => {
                check_indentation(&lines, span.start, span.end)?;
            }
            Event::SequenceStart(..) | Event::MappingStart(..) => {
                flow_starts.push(flow.then_some(span.start))
            }
            Event::SequenceEnd | Event::MappingEnd => {
                if let Some(Some(start)) = flow_starts.pop() {
                    check_indentation(&lines, start, span.end)?;
                }
            }
            _ => {}
        }
        if let Some((depth, nodes)) = limits {
            found += match &event {
                Event::Alias(anchor) => builder.anchors.get(anchor).map_or(1, count),
                _ => 1,
            };
            if found > nodes {
                return Err(ParseError::new(format!("More than {nodes} values.")));
            }
            if builder.stack.len() > depth {
                return Err(ParseError::new(format!(
                    "Nested deeper than {depth} levels."
                )));
            }
        }
        match event {
            Event::DocumentStart(_) => {
                documents += 1;
                if documents > 1 {
                    return Err(ParseError::new("Multiple documents are not supported."));
                }
            }
            Event::Scalar(text, style, anchor, tag) => {
                let node = Node::Scalar {
                    text: text.into_owned(),
                    style,
                    tag: tag.map(|tag| tag.into_owned()),
                };
                if anchor != 0
                    && let Ok(value) = evaluate(&node)
                {
                    builder.anchors.insert(anchor, value);
                }
                builder.deliver(node)?;
            }
            Event::Alias(anchor) => {
                let value = builder
                    .anchors
                    .get(&anchor)
                    .cloned()
                    .ok_or_else(|| ParseError::new("Reference does not exist."))?;
                builder.deliver(Node::Alias(value))?;
            }
            Event::SequenceStart(anchor, tag) => {
                if tag.is_some() {
                    return Err(ParseError::new("Tags on collections are not supported."));
                }
                builder.stack.push(Frame::Sequence {
                    array: Array::new(),
                    anchor,
                });
            }
            Event::MappingStart(anchor, tag) => {
                if tag.is_some() {
                    return Err(ParseError::new("Tags on collections are not supported."));
                }
                builder.stack.push(Frame::Mapping {
                    array: Array::new(),
                    anchor,
                    flow,
                    key: None,
                    allow_overwrite: false,
                });
            }
            Event::SequenceEnd | Event::MappingEnd => {
                let node = match builder.stack.pop() {
                    Some(Frame::Sequence { array, anchor }) => {
                        let value = Value::Array(array);
                        if anchor != 0 {
                            builder.anchors.insert(anchor, value.clone());
                        }
                        Node::Sequence(value)
                    }
                    Some(Frame::Mapping { array, anchor, .. }) => {
                        let value = if object_for_map {
                            Value::Object(array)
                        } else {
                            Value::Array(array)
                        };
                        if anchor != 0 {
                            builder.anchors.insert(anchor, value.clone());
                        }
                        Node::Mapping(value)
                    }
                    None => return Err(ParseError::new("Unbalanced collection.")),
                };
                builder.deliver(node)?;
            }
            Event::StreamStart | Event::StreamEnd | Event::DocumentEnd | Event::Nothing => {}
        }
    }
    Ok(builder.root.unwrap_or(Value::Null))
}

/// Symfony collects a node that starts its line as an embedded block and rejects lines
/// indented less than its first one ("Indentation problem"), which YAML 1.2 allows for
/// multi-line scalars and flow collections.
fn check_indentation(lines: &[&str], start: Marker, end: Marker) -> Result<(), ParseError> {
    let indentation = |line: &str| line.len() - line.trim_start_matches(' ').len();
    let Some(first) = lines.get(start.line().saturating_sub(1)) else {
        return Ok(());
    };
    if indentation(first) != start.col() || start.col() == 0 {
        return Ok(());
    }
    let continuation = lines
        .get(start.line()..end.line().min(lines.len()))
        .unwrap_or_default();
    if continuation
        .iter()
        .any(|line| !line.trim().is_empty() && indentation(line) < start.col())
    {
        return Err(ParseError::new("Indentation problem."));
    }
    Ok(())
}

enum Node {
    Scalar {
        text: String,
        style: ScalarStyle,
        tag: Option<Tag>,
    },
    Alias(Value),
    Sequence(Value),
    Mapping(Value),
}

enum PendingKey {
    Key(Key),
    Merge,
}

enum Frame {
    Sequence {
        array: Array,
        anchor: usize,
    },
    Mapping {
        array: Array,
        anchor: usize,
        flow: bool,
        key: Option<PendingKey>,
        allow_overwrite: bool,
    },
}

struct Builder {
    object_for_map: bool,
    anchors: HashMap<usize, Value>,
    stack: Vec<Frame>,
    root: Option<Value>,
}

impl Builder {
    fn deliver(&mut self, node: Node) -> Result<(), ParseError> {
        let object_for_map = self.object_for_map;
        match self.stack.last_mut() {
            None => self.root = Some(evaluate(&node)?),
            Some(Frame::Sequence { array, .. }) => array.push(evaluate(&node)?),
            Some(Frame::Mapping {
                flow,
                key: pending @ None,
                ..
            }) => {
                *pending = Some(mapping_key(&node, *flow)?);
            }
            Some(Frame::Mapping {
                array,
                key: pending @ Some(_),
                allow_overwrite,
                ..
            }) => match pending.take().expect("pending key") {
                PendingKey::Merge => {
                    *allow_overwrite = true;
                    merge(array, node, object_for_map)?;
                }
                PendingKey::Key(key) => {
                    if !*allow_overwrite && array.isset(key.clone()) {
                        return Err(ParseError::new(format!(
                            "Duplicate key \"{}\" detected.",
                            key.to_php_string()
                        )));
                    }
                    array.insert(key, evaluate(&node)?);
                }
            },
        }
        Ok(())
    }
}

/// `$data += $value` for a merge key `<<`: sequences written in place merge each item.
fn merge(array: &mut Array, node: Node, object_for_map: bool) -> Result<(), ParseError> {
    let union = |array: &mut Array, value: Value| -> Result<(), ParseError> {
        let Value::Array(other) = (if object_for_map {
            value.object_to_array()
        } else {
            value
        }) else {
            return Err(ParseError::new(
                "YAML merge keys used with a scalar value instead of an array.",
            ));
        };
        for (key, value) in other {
            if !array.contains_key(key.clone()) {
                array.insert(key, value);
            }
        }
        Ok(())
    };
    match node {
        Node::Sequence(Value::Array(items)) => {
            for (_, item) in items {
                let item = if object_for_map {
                    item.object_to_array()
                } else {
                    item
                };
                if !matches!(item, Value::Array(_)) {
                    return Err(ParseError::new("Merge items must be arrays."));
                }
                union(array, item)?;
            }
            Ok(())
        }
        node => union(array, evaluate(&node)?),
    }
}

/// Block mapping keys are evaluated and must be strings or integers; flow mapping keys
/// keep their text as long as it would evaluate to a string or an integer.
fn mapping_key(node: &Node, flow: bool) -> Result<PendingKey, ParseError> {
    let Node::Scalar { text, style, tag } = node else {
        return Err(ParseError::new("Complex mappings are not supported."));
    };
    if let Some(tag) = tag {
        return if tag.is_yaml_core_schema() && tag.suffix == "str"
            || tag.handle.is_empty() && tag.suffix == "!"
        {
            Ok(PendingKey::Key(Key::from(text.as_str())))
        } else {
            Err(ParseError::new("Tagged mapping keys are not supported."))
        };
    }
    if *style != ScalarStyle::Plain {
        return Ok(PendingKey::Key(Key::from(text.as_str())));
    }
    if text == "<<" {
        return Ok(PendingKey::Merge);
    }
    let evaluated = evaluate_scalar(text)?;
    if flow {
        let compatible = match &evaluated {
            Value::Int(_) => true,
            Value::String(string) => string == text || !text.starts_with('!'),
            _ => text.is_empty(),
        };
        if !compatible {
            return Err(ParseError::new(
                "Implicit casting of incompatible mapping keys to strings is not supported. Quote your evaluable mapping keys instead.",
            ));
        }
        return Ok(PendingKey::Key(Key::from(text.as_str())));
    }
    match evaluated {
        Value::Int(int) => Ok(PendingKey::Key(Key::Int(int))),
        Value::String(string) => Ok(PendingKey::Key(Key::from(string))),
        Value::Float(_) => Err(ParseError::new(
            "Numeric keys are not supported. Quote your evaluable mapping keys instead.",
        )),
        _ => Err(ParseError::new(
            "Non-string keys are not supported. Quote your evaluable mapping keys instead.",
        )),
    }
}

fn evaluate(node: &Node) -> Result<Value, ParseError> {
    match node {
        Node::Alias(value) | Node::Sequence(value) | Node::Mapping(value) => Ok(value.clone()),
        Node::Scalar {
            text,
            style,
            tag: Some(tag),
        } => evaluate_tagged(text, *style, tag),
        Node::Scalar {
            text,
            style: ScalarStyle::Plain,
            ..
        } => evaluate_scalar(text),
        Node::Scalar { text, .. } => Ok(Value::String(text.clone())),
    }
}

fn evaluate_tagged(text: &str, style: ScalarStyle, tag: &Tag) -> Result<Value, ParseError> {
    if tag.handle.is_empty() && tag.suffix == "!" {
        return if style == ScalarStyle::Plain {
            evaluate_scalar(text)
        } else {
            Ok(Value::String(text.to_string()))
        };
    }
    if tag.is_yaml_core_schema() {
        return match tag.suffix.as_str() {
            "str" => Ok(Value::String(text.to_string())),
            "float" => Ok(Value::Float(crate::value::string_to_float(text))),
            "binary" => decode_binary(text),
            suffix => Err(ParseError::new(format!(
                "The string \"!!{suffix} {text}\" could not be parsed as it uses an unsupported built-in tag."
            ))),
        };
    }
    if tag.handle == "!" && ["php/const", "php/enum", "php/object"].contains(&tag.suffix.as_str()) {
        return Ok(Value::Null);
    }
    Err(ParseError::new(format!(
        "Tags support is not enabled. Enable the \"Yaml::PARSE_CUSTOM_TAGS\" flag to use \"{}{}\".",
        tag.handle, tag.suffix
    )))
}

/// `Inline::evaluateBinaryScalar()`.
fn decode_binary(text: &str) -> Result<Value, ParseError> {
    let data: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if !data.len().is_multiple_of(4) {
        return Err(ParseError::new(
            "The normalized base64 encoded data must have a length that is a multiple of 4.",
        ));
    }
    let valid = !data.is_empty()
        && data.trim_end_matches('=').len() + 2 >= data.len()
        && data
            .trim_end_matches('=')
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/');
    if !valid {
        return Err(ParseError::new(
            "The base64 encoded data contains invalid characters.",
        ));
    }
    let mut bytes = Vec::new();
    let mut buffer = 0u32;
    let mut bits = 0;
    for byte in data.bytes().filter(|byte| *byte != b'=') {
        let sextet = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            _ => 63,
        };
        buffer = buffer << 6 | u32::from(sextet);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            bytes.push((buffer >> bits) as u8);
        }
    }
    Ok(Value::String(String::from_utf8_lossy(&bytes).into_owned()))
}

/// `Inline::evaluateScalar()` for an untagged plain scalar.
pub(crate) fn evaluate_scalar(scalar: &str) -> Result<Value, ParseError> {
    let scalar = trim(scalar);
    let lower = scalar.to_ascii_lowercase();
    if lower == "null" || scalar.is_empty() || scalar == "~" {
        return Ok(Value::Null);
    }
    if lower == "true" {
        return Ok(Value::Bool(true));
    }
    if lower == "false" {
        return Ok(Value::Bool(false));
    }
    if let Some(value) = octal(scalar) {
        return Ok(value);
    }
    let first = scalar.as_bytes()[0];
    if !matches!(first, b'+' | b'-' | b'.') && !first.is_ascii_digit() {
        return Ok(Value::String(scalar.to_string()));
    }
    let mut scalar = scalar.to_string();
    if is_underscored_integer(&scalar) {
        scalar = scalar.replace('_', "");
        if let Some(rest) = scalar.strip_prefix('+') {
            scalar = rest.to_string();
        }
    }
    let digits = scalar.strip_prefix('-').unwrap_or(&scalar);
    if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
        return Ok(match scalar.parse::<i64>() {
            Ok(int) if int.to_string() == scalar => Value::Int(int),
            _ => Value::String(scalar),
        });
    }
    if numeric(&scalar).is_some() || is_hex(&scalar) {
        let scalar = scalar.replace('_', "");
        return Ok(if scalar.starts_with("0x") {
            hexdec(&scalar)
        } else {
            Value::Float(crate::value::string_to_float(&scalar))
        });
    }
    match scalar.to_ascii_lowercase().as_str() {
        ".inf" => return Ok(Value::Float(f64::INFINITY)),
        ".nan" => return Ok(Value::Float(f64::NAN)),
        "-.inf" => return Ok(Value::Float(f64::NEG_INFINITY)),
        _ => {}
    }
    if is_underscored_float(&scalar) {
        return Ok(Value::Float(crate::value::string_to_float(
            &scalar.replace('_', ""),
        )));
    }
    if let Some(timestamp) = timestamp(&scalar)? {
        return Ok(timestamp);
    }
    Ok(Value::String(scalar))
}

/// `/^(?:\+|-)?0o(?P<value>[0-7_]++)$/` with `octdec()`.
fn octal(scalar: &str) -> Option<Value> {
    let (negative, rest) = match scalar.as_bytes()[0] {
        b'-' => (true, &scalar[1..]),
        b'+' => (false, &scalar[1..]),
        _ => (false, scalar),
    };
    let digits = rest.strip_prefix("0o")?;
    if digits.is_empty() || !digits.bytes().all(|b| matches!(b, b'0'..=b'7' | b'_')) {
        return None;
    }
    let value = base_decode(&digits.replace('_', ""), 8);
    Some(match (negative, value) {
        (true, Value::Int(int)) => Value::Int(-int),
        (true, Value::Float(float)) => Value::Float(-float),
        (_, value) => value,
    })
}

/// `octdec()` / `hexdec()`: invalid characters are skipped, overflow gives a float.
fn base_decode(digits: &str, base: u32) -> Value {
    let mut int: i64 = 0;
    let mut float: Option<f64> = None;
    for digit in digits.chars().filter_map(|c| c.to_digit(base)) {
        match float {
            Some(value) => float = Some(value * f64::from(base) + f64::from(digit)),
            None => match int
                .checked_mul(i64::from(base))
                .and_then(|value| value.checked_add(i64::from(digit)))
            {
                Some(value) => int = value,
                None => float = Some(int as f64 * f64::from(base) + f64::from(digit)),
            },
        }
    }
    float.map_or(Value::Int(int), Value::Float)
}

fn hexdec(scalar: &str) -> Value {
    base_decode(scalar, 16)
}

/// `{^[+-]?[0-9][0-9_]*$}`.
fn is_underscored_integer(scalar: &str) -> bool {
    let rest = scalar.strip_prefix(['+', '-']).unwrap_or(scalar);
    rest.as_bytes().first().is_some_and(u8::is_ascii_digit)
        && rest.bytes().all(|b| b.is_ascii_digit() || b == b'_')
}

/// `~^0x[0-9a-fA-F_]++$~`.
fn is_hex(scalar: &str) -> bool {
    scalar.strip_prefix("0x").is_some_and(|digits| {
        !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_hexdigit() || b == b'_')
    })
}

/// `/^(-|\+)?[0-9][0-9_]*(\.[0-9_]+)?$/`.
fn is_underscored_float(scalar: &str) -> bool {
    let rest = scalar.strip_prefix(['+', '-']).unwrap_or(scalar);
    let (integer, fraction) = match rest.split_once('.') {
        Some((integer, fraction)) => (integer, Some(fraction)),
        None => (rest, None),
    };
    integer.as_bytes().first().is_some_and(u8::is_ascii_digit)
        && integer.bytes().all(|b| b.is_ascii_digit() || b == b'_')
        && fraction.is_none_or(|fraction| {
            !fraction.is_empty() && fraction.bytes().all(|b| b.is_ascii_digit() || b == b'_')
        })
}

/// `Inline::getTimestampRegex()` matches, converted like `DateTimeImmutable::getTimestamp()`.
fn timestamp(scalar: &str) -> Result<Option<Value>, ParseError> {
    let pattern = regex::Regex::new(
        r"^(?P<year>[0-9]{4})-(?P<month>[0-9]{1,2})-(?P<day>[0-9]{1,2})(?:(?:[Tt]|[ \t]+)(?P<hour>[0-9]{1,2}):(?P<minute>[0-9]{2}):(?P<second>[0-9]{2})(?:\.(?P<fraction>[0-9]*))?(?:[ \t]*(?P<tz>Z|(?P<tz_sign>[-+])(?P<tz_hour>[0-9]{1,2})(?::(?P<tz_minute>[0-9]{2}))?))?)?$",
    )
    .expect("timestamp pattern");
    let Some(captures) = pattern.captures(scalar) else {
        return Ok(None);
    };
    let number = |name: &str| -> i64 {
        captures
            .name(name)
            .map_or(0, |m| m.as_str().parse().unwrap_or(0))
    };
    let (year, month, day) = (number("year"), number("month"), number("day"));
    let (hour, minute, second) = (number("hour"), number("minute"), number("second"));
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 24
        || minute > 59
        || second > 60
    {
        return Err(ParseError::new(format!(
            "The date \"{scalar}\" could not be parsed as it is an invalid date."
        )));
    }
    let mut offset = 0;
    if captures.name("tz_sign").is_some() {
        offset = (number("tz_hour") * 60 + number("tz_minute")) * 60;
        if captures["tz_sign"].starts_with('-') {
            offset = -offset;
        }
    }
    let seconds = days_from_civil(year, month, 1) * 86_400
        + (day - 1) * 86_400
        + hour * 3600
        + minute * 60
        + second
        - offset;
    let fraction = captures.name("fraction").map_or("", |m| m.as_str());
    let micros: String = fraction
        .chars()
        .chain(std::iter::repeat('0'))
        .take(6)
        .collect();
    let micros: i64 = micros.parse().unwrap_or(0);
    Ok(Some(if micros == 0 {
        Value::Int(seconds)
    } else {
        Value::Float(seconds as f64 + micros as f64 / 1e6)
    }))
}

/// Days since 1970-01-01 of a proleptic Gregorian date.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month_index = (month + 9) % 12;
    let day_of_year = (153 * month_index + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scalar(text: &str) -> Value {
        evaluate_scalar(text).unwrap()
    }

    #[test]
    fn scalars_resolve_like_symfony() {
        assert_eq!(scalar("NULL"), Value::Null);
        assert_eq!(scalar("~"), Value::Null);
        assert_eq!(scalar("True"), Value::Bool(true));
        assert_eq!(scalar("yes"), Value::String("yes".into()));
        assert_eq!(scalar("012"), Value::String("012".into()));
        assert_eq!(scalar("+12"), Value::Int(12));
        assert_eq!(scalar("1_000"), Value::Int(1000));
        assert_eq!(scalar("-0"), Value::String("-0".into()));
        assert_eq!(scalar("0x1A"), Value::Int(26));
        assert_eq!(scalar("0X1A"), Value::String("0X1A".into()));
        assert_eq!(scalar("0o17"), Value::Int(15));
        assert_eq!(scalar("1e3"), Value::Float(1000.0));
        assert_eq!(scalar("1.5"), Value::Float(1.5));
        assert_eq!(scalar("1_000.5"), Value::Float(1000.5));
        assert_eq!(scalar("2001-12-14"), Value::Int(1_008_288_000));
        assert_eq!(
            scalar("2001-12-14t21:59:43.10-05:00"),
            Value::Float(1_008_385_183.1)
        );
        assert_eq!(
            scalar("9223372036854775808"),
            Value::String("9223372036854775808".into())
        );
    }

    #[test]
    fn mappings_follow_symfony_key_rules() {
        let parsed = parse("a: 1\n5: x\n'7': y\n0x1A: z\nf: {0x1A: 1, +5: 2}\n", false).unwrap();
        let array = parsed.as_array().unwrap();
        let keys: Vec<Key> = array.keys().cloned().collect();
        assert_eq!(
            keys,
            [
                Key::from("a"),
                Key::Int(5),
                Key::Int(7),
                Key::Int(26),
                Key::from("f")
            ]
        );
        let flow: Vec<Key> = array
            .get("f")
            .unwrap()
            .as_array()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        assert_eq!(flow, [Key::from("0x1A"), Key::from("+5")]);
        assert!(parse("1.5: x\n", false).is_err());
        assert!(parse("true: x\n", false).is_err());
        assert!(parse("a: 1\na: 2\n", false).is_err());
        assert!(parse("a: ~\na: 2\n", false).is_ok());
    }

    #[test]
    fn merge_keys_union() {
        let parsed = parse(
            "base: &b {x: 1, y: 2}\nchild:\n  y: 3\n  <<: *b\n  x: 4\n",
            false,
        )
        .unwrap();
        let child = parsed.get("child").unwrap().as_array().unwrap();
        assert_eq!(child.get("y"), Some(&Value::Int(3)));
        assert_eq!(child.get("x"), Some(&Value::Int(4)));
    }

    #[test]
    fn limits_for_files_from_elsewhere() {
        let limited = |source: &str| parse_limited(source, 10, 1000).is_ok();
        assert!(limited("a: {b: [1, 2]}\n"));
        assert!(limited(&format!("{}{}", "[".repeat(10), "]".repeat(10))));
        assert!(!limited(&format!("{}{}", "[".repeat(12), "]".repeat(12))));
        // Never the stack, whatever the depth
        assert!(!limited(&"[".repeat(1_000_000)));
        assert!(!limited(&format!("[{}]", "1,".repeat(1001))));
        // Nine levels of ten references each are a thousand million values
        let mut bomb = "a0: &a0 [x, x, x, x, x, x, x, x, x, x]\n".to_string();
        for level in 1..10 {
            let references = vec![format!("*a{}", level - 1); 10].join(", ");
            bomb += &format!("a{level}: &a{level} [{references}]\n");
        }
        assert!(!limited(&bomb));
    }
}
