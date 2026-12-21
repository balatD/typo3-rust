//! The flex form XML of the driver configuration of storages: `FlexFormTools::flexArray2Xml()`
//! as `StorageRepository::createLocalStorage()` writes it and
//! `FlexFormTools::convertFlexFormContentToArray()` as storages read it.

use typo3_php::{Array, Value};

use crate::Error;

fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#039;")
}

/// The XML `createLocalStorage()` writes (`flexArray2Xml()` with four spaces of indentation and
/// no type attributes).
pub fn local_driver_configuration_xml(
    base_path: &str,
    path_type: &str,
    case_sensitive: bool,
) -> String {
    let fields = [
        ("basePath", escape(base_path)),
        ("pathType", escape(path_type)),
        (
            "caseSensitive",
            if case_sensitive {
                "1".into()
            } else {
                String::new()
            },
        ),
    ];
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"utf-8\" standalone=\"yes\" ?>\n<T3FlexForms>\n",
    );
    xml.push_str(
        "    <data>\n        <sheet index=\"sDEF\">\n            <language index=\"lDEF\">\n",
    );
    for (name, value) in fields {
        xml.push_str(&format!(
            "                <field index=\"{name}\">\n                    <value index=\"vDEF\">{value}</value>\n                </field>\n"
        ));
    }
    xml.push_str("            </language>\n        </sheet>\n    </data>\n</T3FlexForms>");
    xml
}

/// An element of the parsed XML.
#[derive(Debug)]
struct Element {
    name: String,
    attributes: Vec<(String, String)>,
    children: Vec<Element>,
    text: String,
}

struct Parser<'s> {
    input: &'s str,
    position: usize,
}

fn unsupported() -> Error {
    Error::unsupported(
        "flex form XML beyond the driver configuration of storages (GeneralUtility::xml2array())",
    )
}

impl Parser<'_> {
    fn rest(&self) -> &str {
        &self.input[self.position..]
    }

    fn skip_whitespace(&mut self) {
        let trimmed = self.rest().trim_start();
        self.position = self.input.len() - trimmed.len();
    }

    fn skip_misc(&mut self) -> Result<(), Error> {
        loop {
            self.skip_whitespace();
            if self.rest().starts_with("<?") {
                let end = self.rest().find("?>").ok_or_else(unsupported)?;
                self.position += end + 2;
            } else if self.rest().starts_with("<!--") {
                let end = self.rest().find("-->").ok_or_else(unsupported)?;
                self.position += end + 3;
            } else {
                return Ok(());
            }
        }
    }

    fn element(&mut self) -> Result<Element, Error> {
        if !self.rest().starts_with('<') {
            return Err(unsupported());
        }
        self.position += 1;
        let name_end = self
            .rest()
            .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
            .ok_or_else(unsupported)?;
        let name = self.rest()[..name_end].to_string();
        self.position += name_end;
        let mut attributes = Vec::new();
        loop {
            self.skip_whitespace();
            if self.rest().starts_with("/>") {
                self.position += 2;
                return Ok(Element {
                    name,
                    attributes,
                    children: Vec::new(),
                    text: String::new(),
                });
            }
            if self.rest().starts_with('>') {
                self.position += 1;
                break;
            }
            let equals = self.rest().find('=').ok_or_else(unsupported)?;
            let attribute = self.rest()[..equals].trim().to_string();
            self.position += equals + 1;
            self.skip_whitespace();
            let quote = self.rest().chars().next().ok_or_else(unsupported)?;
            if quote != '"' && quote != '\'' {
                return Err(unsupported());
            }
            self.position += 1;
            let end = self.rest().find(quote).ok_or_else(unsupported)?;
            let value = decode(&self.rest()[..end])?;
            self.position += end + 1;
            attributes.push((attribute, value));
        }
        let mut children = Vec::new();
        let mut text = String::new();
        loop {
            if self.rest().starts_with("</") {
                let end = self.rest().find('>').ok_or_else(unsupported)?;
                if self.rest()[2..end].trim() != name {
                    return Err(unsupported());
                }
                self.position += end + 1;
                return Ok(Element {
                    name,
                    attributes,
                    children,
                    text,
                });
            }
            if self.rest().starts_with("<![CDATA[") {
                let end = self.rest().find("]]>").ok_or_else(unsupported)?;
                text.push_str(&self.rest()[9..end]);
                self.position += end + 3;
            } else if self.rest().starts_with("<!--") {
                let end = self.rest().find("-->").ok_or_else(unsupported)?;
                self.position += end + 3;
            } else if self.rest().starts_with('<') {
                children.push(self.element()?);
            } else {
                let end = self.rest().find('<').ok_or_else(unsupported)?;
                text.push_str(&decode(&self.rest()[..end])?);
                self.position += end;
            }
        }
    }
}

fn decode(text: &str) -> Result<String, Error> {
    let mut out = String::new();
    let mut rest = text;
    while let Some(position) = rest.find('&') {
        out.push_str(&rest[..position]);
        let end = rest[position..].find(';').ok_or_else(unsupported)? + position;
        let entity = &rest[position + 1..end];
        let decoded = match entity {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            _ if entity.starts_with("#x") => u32::from_str_radix(&entity[2..], 16)
                .ok()
                .and_then(char::from_u32)
                .ok_or_else(unsupported)?,
            _ if entity.starts_with('#') => entity[1..]
                .parse()
                .ok()
                .and_then(char::from_u32)
                .ok_or_else(unsupported)?,
            _ => return Err(unsupported()),
        };
        out.push(decoded);
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// `xml2array()` of an element: children by their `index` attribute (or tag name), text values.
fn to_value(element: &Element) -> Result<Value, Error> {
    if element
        .attributes
        .iter()
        .any(|(name, _)| name == "base64" || name == "type")
    {
        return Err(unsupported());
    }
    if element.children.is_empty() {
        return Ok(Value::from(element.text.as_str()));
    }
    let mut array = Array::new();
    for child in &element.children {
        let key = child
            .attributes
            .iter()
            .find(|(name, _)| name == "index")
            .map_or_else(|| child.name.clone(), |(_, value)| value.clone());
        array.insert(key.as_str(), to_value(child)?);
    }
    Ok(Value::Array(array))
}

/// `FlexFormTools::convertFlexFormContentToArray()` for flex forms without sections and dotted
/// field names.
pub fn convert_flex_form_content_to_array(xml: &str) -> Result<Array, Error> {
    let mut parser = Parser {
        input: xml,
        position: 0,
    };
    parser.skip_misc()?;
    let root = parser.element()?;
    let Value::Array(document) = to_value(&root)? else {
        return Ok(Array::new());
    };
    let mut settings = Array::new();
    let Some(Value::Array(data)) = document.get(&"data".into()) else {
        return Ok(settings);
    };
    for sheet in data.values() {
        let Value::Array(sheet) = sheet else {
            continue;
        };
        let Some(Value::Array(language)) = sheet.get(&"lDEF".into()) else {
            continue;
        };
        for (key, definition) in language.iter() {
            if crate::values::key_string(key).contains('.') {
                return Err(unsupported());
            }
            settings.insert(key.clone(), walk(definition)?);
        }
    }
    Ok(settings)
}

/// `walkFlexFormNode()`.
fn walk(node: &Value) -> Result<Value, Error> {
    let Value::Array(node) = node else {
        return Ok(node.clone());
    };
    let mut result = Array::new();
    for (key, value) in node.iter() {
        let name = crate::values::key_string(key);
        if name == "vDEF" {
            return Ok(value.clone());
        }
        if name == "el" || name == "_arrayContainer" {
            return walk(value);
        }
        if name.starts_with('_') {
            continue;
        }
        if name.contains('.') {
            return Err(unsupported());
        }
        result.insert(key.clone(), walk(value)?);
    }
    Ok(Value::Array(result))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_the_driver_configuration() {
        let xml = local_driver_configuration_xml("fileadmin/", "relative", true);
        let configuration = convert_flex_form_content_to_array(&xml).unwrap();
        assert_eq!(
            crate::values::string_at(&configuration, "basePath"),
            "fileadmin/"
        );
        assert_eq!(
            crate::values::string_at(&configuration, "caseSensitive"),
            "1"
        );
    }
}
