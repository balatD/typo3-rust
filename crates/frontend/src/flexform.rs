//! `FlexFormTools::convertFlexFormContentToArray()` on top of `GeneralUtility::xml2array()`,
//! with a small XML reader that produces what PHP's `xml_parse_into_struct()` does for
//! the open, close and complete events `xml2array()` reads.

use crate::utility;
use crate::{Array, Error, Value};

#[derive(Debug)]
enum Event {
    Open {
        tag: String,
        index: Option<String>,
    },
    Close {
        tag: String,
    },
    Complete {
        tag: String,
        attributes: Attributes,
        value: String,
    },
}

struct Element {
    tag: String,
    attributes: Attributes,
    text: String,
    opened: bool,
}

/// Parses well-formed XML into events; `None` where expat reports an error.
fn parse_into_struct(xml: &str) -> Option<Vec<Event>> {
    let xml = xml.replace("\r\n", "\n").replace('\r', "\n");
    let b = xml.as_bytes();
    let mut events = Vec::new();
    let mut stack: Vec<Element> = Vec::new();
    let mut root_done = false;
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'<' {
            if xml[i..].starts_with("<?") {
                i += xml[i..].find("?>")? + 2;
            } else if xml[i..].starts_with("<!--") {
                i += xml[i..].find("-->")? + 3;
            } else if xml[i..].starts_with("<![CDATA[") {
                let end = xml[i..].find("]]>")?;
                stack.last_mut()?.text.push_str(&xml[i + 9..i + end]);
                i += end + 3;
            } else if xml[i..].starts_with("<!DOCTYPE") {
                if !stack.is_empty()
                    || root_done
                    || xml[i..]
                        .find('[')
                        .is_some_and(|p| p < xml[i..].find('>').unwrap_or(0))
                {
                    return None;
                }
                i += xml[i..].find('>')? + 1;
            } else if xml[i..].starts_with("</") {
                let end = i + xml[i..].find('>')?;
                let tag = xml[i + 2..end].trim_end();
                let element = stack.pop()?;
                if element.tag != tag {
                    return None;
                }
                if element.opened {
                    events.push(Event::Close { tag: element.tag });
                } else {
                    events.push(Event::Complete {
                        tag: element.tag,
                        attributes: element.attributes,
                        value: element.text,
                    });
                }
                if stack.is_empty() {
                    root_done = true;
                }
                i = end + 1;
            } else {
                if root_done {
                    return None;
                }
                let (tag, attributes, self_closing, end) = parse_tag(&xml, i)?;
                if let Some(parent) = stack.last_mut()
                    && !parent.opened
                {
                    parent.opened = true;
                    let index = parent
                        .attributes
                        .iter()
                        .find(|(name, _)| name == "index")
                        .map(|(_, value)| value.clone());
                    events.push(Event::Open {
                        tag: parent.tag.clone(),
                        index,
                    });
                }
                if self_closing {
                    events.push(Event::Complete {
                        tag,
                        attributes,
                        value: String::new(),
                    });
                    if stack.is_empty() {
                        root_done = true;
                    }
                } else {
                    stack.push(Element {
                        tag,
                        attributes,
                        text: String::new(),
                        opened: false,
                    });
                }
                i = end;
            }
        } else {
            let end = xml[i..].find('<').map_or(b.len(), |p| i + p);
            let text = decode_entities(&xml[i..end])?;
            match stack.last_mut() {
                Some(element) if !element.opened => element.text.push_str(&text),
                Some(_) => {}
                None if text.trim().is_empty() => {}
                None => return None,
            }
            i = end;
        }
    }
    (stack.is_empty() && root_done).then_some(events)
}

fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | ':') || !c.is_ascii()
}

/// Element attributes in document order.
type Attributes = Vec<(String, String)>;

/// A start tag at `start`: name, attributes, whether it is self-closing, end offset.
fn parse_tag(xml: &str, start: usize) -> Option<(String, Attributes, bool, usize)> {
    let rest = &xml[start + 1..];
    let name_length = rest.find(|c: char| !is_name_char(c)).unwrap_or(rest.len());
    if name_length == 0 || rest.starts_with(|c: char| c.is_ascii_digit() || c == '-' || c == '.') {
        return None;
    }
    let tag = rest[..name_length].to_string();
    let mut position = start + 1 + name_length;
    let mut attributes: Attributes = Vec::new();
    loop {
        let after_space = xml[position..].trim_start_matches([' ', '\t', '\n']);
        let had_space = after_space.len() != xml.len() - position;
        position = xml.len() - after_space.len();
        if after_space.starts_with("/>") {
            return Some((tag, attributes, true, position + 2));
        }
        if after_space.starts_with('>') {
            return Some((tag, attributes, false, position + 1));
        }
        if !had_space {
            return None;
        }
        let name_length = after_space
            .find(|c: char| !is_name_char(c))
            .unwrap_or(after_space.len());
        if name_length == 0 {
            return None;
        }
        let name = after_space[..name_length].to_string();
        let after_name = after_space[name_length..].trim_start_matches([' ', '\t', '\n']);
        let after_equals = after_name
            .strip_prefix('=')?
            .trim_start_matches([' ', '\t', '\n']);
        let quote = after_equals
            .chars()
            .next()
            .filter(|c| *c == '"' || *c == '\'')?;
        let value_end = after_equals[1..].find(quote)?;
        let raw = &after_equals[1..1 + value_end];
        if raw.contains('<') || attributes.iter().any(|(existing, _)| *existing == name) {
            return None;
        }
        let value = decode_entities(&raw.replace(['\t', '\n'], " "))?;
        attributes.push((name, value));
        position = xml.len() - after_equals.len() + 1 + value_end + 1;
    }
}

/// Replaces the predefined and numeric entities; unknown entities are an error in expat.
fn decode_entities(s: &str) -> Option<String> {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(position) = rest.find('&') {
        out.push_str(&rest[..position]);
        let end = rest[position..].find(';')? + position;
        let name = &rest[position + 1..end];
        out.push(match name {
            "lt" => '<',
            "gt" => '>',
            "amp" => '&',
            "quot" => '"',
            "apos" => '\'',
            _ => {
                let code = if let Some(hex) = name.strip_prefix("#x") {
                    u32::from_str_radix(hex, 16).ok()?
                } else {
                    name.strip_prefix('#')?.parse().ok()?
                };
                char::from_u32(code).filter(|c| *c != '\0')?
            }
        });
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    Some(out)
}

/// `GeneralUtility::xml2array($xml)`: the document's content as array, or an error string.
pub fn xml2array(xml: &str) -> Result<Value, Error> {
    let Some(events) = parse_into_struct(typo3_core::php::trim(xml)) else {
        return Ok(Value::String("Line 1: XML parse error".to_string()));
    };
    let mut stack: Vec<Array> = Vec::new();
    let mut current = Array::new();
    let mut tag_name = String::new();
    for event in events {
        let (tag, index) = match &event {
            Event::Open { tag, index } => (tag.clone(), index.clone()),
            Event::Close { tag } => (tag.clone(), None),
            Event::Complete {
                tag, attributes, ..
            } => (
                tag.clone(),
                attributes
                    .iter()
                    .find(|(name, _)| name == "index")
                    .map(|(_, value)| value.clone()),
            ),
        };
        tag_name = match tag.strip_prefix('n') {
            Some(number) if utility::str_is_integer(number) => number.to_string(),
            _ => tag,
        };
        if let Some(index) = index.filter(|index| !index.is_empty()) {
            tag_name = index;
        }
        match event {
            Event::Open { .. } => {
                current.insert(tag_name.clone(), Value::Array(Array::new()));
                stack.push(std::mem::take(&mut current));
            }
            Event::Close { .. } => {
                let closed = std::mem::take(&mut current);
                current = stack.pop().unwrap_or_default();
                if let Some((_, slot)) = current.last_mut() {
                    *slot = Value::Array(closed);
                }
            }
            Event::Complete {
                attributes, value, ..
            } => {
                let attribute = |name: &str| {
                    attributes
                        .iter()
                        .find(|(n, _)| n == name)
                        .map(|(_, v)| v.as_str())
                };
                let value = if attribute("base64").is_some_and(|b| Value::from(b).truthy()) {
                    return Err(Error::unsupported("base64 encoded FlexForm values"));
                } else {
                    match attribute("type").unwrap_or("") {
                        "integer" => Value::Int(crate::php::string_to_int(&value)),
                        "double" => Value::Float(crate::php::string_to_float(&value)),
                        "boolean" => Value::Bool(Value::from(value).truthy()),
                        "NULL" => Value::Null,
                        "array" => Value::Array(Array::new()),
                        _ => Value::String(value),
                    }
                };
                current.insert(tag_name.clone(), value);
            }
        }
    }
    Ok(current.get(&tag_name).cloned().unwrap_or(Value::Null))
}

/// `FlexFormTools::convertFlexFormContentToArray()`.
pub fn convert_flex_form_content_to_array(content: &str) -> Result<Array, Error> {
    let mut settings = Array::new();
    let data = match xml2array(content)? {
        Value::Array(document) => document
            .get("data")
            .cloned()
            .unwrap_or(Value::Array(Array::new())),
        _ => Value::Array(Array::new()),
    };
    let Value::Array(sheets) = data else {
        return Ok(settings);
    };
    for sheet in sheets.values() {
        let Some(Value::Array(values)) =
            sheet.as_array().and_then(|languages| languages.get("lDEF"))
        else {
            continue;
        };
        for (key, definition) in values {
            // FlexFormTools uses strict types: str_contains() rejects integer keys.
            if typo3_core::php::is_int_key(key) {
                return Err(Error::type_error(
                    "str_contains(): Argument #1 ($haystack) must be of type string, int given",
                ));
            }
            if !key.contains('.') {
                settings.insert(key.clone(), walk(definition)?);
                continue;
            }
            let parts: Vec<String> = key.split('.').map(str::to_string).collect();
            let node = path_entry(&mut settings, &parts)?;
            *node = match definition {
                Value::Array(definition) => match definition.get("vDEF") {
                    Some(value) => value.clone(),
                    None => walk(&Value::Array(definition.clone()))?,
                },
                other => other.clone(),
            };
        }
    }
    Ok(settings)
}

/// `$node = &$array[$a][$b]...`: creates missing levels like PHP references do.
fn path_entry<'a>(array: &'a mut Array, parts: &[String]) -> Result<&'a mut Value, Error> {
    let (first, rest) = parts.split_first().expect("at least one part");
    let entry = array.entry(first.clone()).or_insert(Value::Null);
    if rest.is_empty() {
        return Ok(entry);
    }
    if entry.is_null() {
        *entry = Value::Array(Array::new());
    }
    match entry {
        Value::Array(nested) => path_entry(nested, rest),
        _ => Err(Error::type_error("Cannot use a scalar value as an array")),
    }
}

/// `FlexFormTools::walkFlexFormNode()`.
fn walk(node: &Value) -> Result<Value, Error> {
    let Value::Array(node) = node else {
        return Ok(node.clone());
    };
    let mut result = Array::new();
    for (key, value) in node {
        if key == "vDEF" {
            return Ok(value.clone());
        }
        if key == "el" || key == "_arrayContainer" {
            return Ok(if value.as_array().is_some() {
                walk(value)?
            } else {
                Value::Array(Array::new())
            });
        }
        if key.starts_with('_') {
            continue;
        }
        if key.find('.').is_some_and(|position| position > 0) {
            let parts: Vec<String> = key.split('.').map(str::to_string).collect();
            // `next()` on the exploded parts yields the second part, not the last one.
            let mut new_node = Array::new();
            new_node.insert(parts[1].clone(), value.clone());
            let Value::Array(walked) = walk(&Value::Array(new_node))? else {
                return Err(Error::type_error(
                    "key(): Argument #1 ($array) must be of type array",
                ));
            };
            let target = path_entry(&mut result, &parts[..parts.len() - 1])?;
            if target.is_null() {
                *target = Value::Array(Array::new());
            }
            let Value::Array(target) = target else {
                return Err(Error::type_error("Cannot use a scalar value as an array"));
            };
            if let Some((walked_key, walked_value)) = walked.into_iter().next() {
                target.insert(walked_key, walked_value);
            }
        } else if let Value::Array(nested) = value {
            let walked = match nested.get("vDEF") {
                Some(value) => value.clone(),
                None => walk(value)?,
            };
            result.insert(key.clone(), walked);
        } else {
            result.insert(key.clone(), value.clone());
        }
    }
    Ok(Value::Array(result))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_flexforms() {
        let xml = r#"<?xml version="1.0" encoding="utf-8" standalone="yes" ?>
<T3FlexForms>
    <data>
        <sheet index="sDEF">
            <language index="lDEF">
                <field index="settings.title"><value index="vDEF">Hello &amp; welcome</value></field>
                <field index="settings.count"><value index="vDEF">3</value></field>
                <field index="plain"><value index="vDEF"><![CDATA[<b>raw</b>]]></value></field>
            </language>
        </sheet>
    </data>
</T3FlexForms>"#;
        let settings = convert_flex_form_content_to_array(xml).unwrap();
        let nested = settings["settings"].as_array().unwrap();
        assert_eq!(nested["title"], Value::from("Hello & welcome"));
        assert_eq!(nested["count"], Value::from("3"));
        assert_eq!(settings["plain"], Value::from("<b>raw</b>"));
        assert!(
            convert_flex_form_content_to_array("<broken")
                .unwrap()
                .is_empty()
        );
    }
}
