//! What `LoginLogoViewHelper` does with an SVG logo: `SvgDocumentFactory::fromStringAndSanitize()`
//! (libxml parsing, enshrined/svg-sanitize with minify and without links) and
//! `SvgDocumentService::toInlineMarkup()`. Only the parts a plain SVG goes through are ported:
//! input the sanitizer would rewrite beyond dropping unknown tags and attributes (links,
//! styles, `<use>`, URLs, duplicate ids, comments, DTDs) is reported as unsupported.

use super::svg_lists::{ALLOWED_ATTRIBUTES, ALLOWED_TAGS};

/// A parsed node.
#[derive(Debug, Clone, PartialEq)]
enum Node {
    Element(Element),
    Text(String),
}

#[derive(Debug, Clone, PartialEq)]
struct Element {
    name: String,
    attributes: Vec<(String, String)>,
    children: Vec<Node>,
}

/// Why the logo is not inlined, or that the input is beyond this port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SvgError {
    /// The document does not parse or is rejected: upstream falls back to an `<img>`.
    Invalid,
    Unsupported(String),
}

struct Parser<'a> {
    input: &'a str,
    position: usize,
}

impl Parser<'_> {
    fn rest(&self) -> &str {
        &self.input[self.position..]
    }

    fn skip_whitespace(&mut self) {
        let trimmed = self.rest().trim_start_matches([' ', '\t', '\n', '\r']);
        self.position = self.input.len() - trimmed.len();
    }

    fn name(&mut self) -> Result<String, SvgError> {
        let end = self
            .rest()
            .find(|c: char| c.is_whitespace() || matches!(c, '/' | '>' | '='))
            .unwrap_or(self.rest().len());
        if end == 0 {
            return Err(SvgError::Invalid);
        }
        let name = self.rest()[..end].to_string();
        self.position += end;
        Ok(name)
    }

    fn element(&mut self) -> Result<Element, SvgError> {
        if !self.rest().starts_with('<') {
            return Err(SvgError::Invalid);
        }
        self.position += 1;
        let name = self.name()?;
        let mut attributes = Vec::new();
        loop {
            self.skip_whitespace();
            if self.rest().starts_with("/>") {
                self.position += 2;
                return Ok(Element {
                    name,
                    attributes,
                    children: Vec::new(),
                });
            }
            if self.rest().starts_with('>') {
                self.position += 1;
                break;
            }
            let attribute = self.name()?;
            self.skip_whitespace();
            if !self.rest().starts_with('=') {
                return Err(SvgError::Invalid);
            }
            self.position += 1;
            self.skip_whitespace();
            let quote = self.rest().chars().next().ok_or(SvgError::Invalid)?;
            if quote != '"' && quote != '\'' {
                return Err(SvgError::Invalid);
            }
            self.position += 1;
            let end = self.rest().find(quote).ok_or(SvgError::Invalid)?;
            let raw = self.rest()[..end].to_string();
            self.position += end + 1;
            if attributes
                .iter()
                .any(|(existing, _)| *existing == attribute)
            {
                return Err(SvgError::Invalid);
            }
            let normalized: String = decode_entities(&raw.replace("\r\n", "\n"))?
                .chars()
                .map(|c| {
                    if matches!(c, '\t' | '\n' | '\r') {
                        ' '
                    } else {
                        c
                    }
                })
                .collect();
            attributes.push((attribute, normalized));
        }
        let mut children = Vec::new();
        loop {
            if self.rest().starts_with("</") {
                self.position += 2;
                let closing = self.name()?;
                self.skip_whitespace();
                if closing != name || !self.rest().starts_with('>') {
                    return Err(SvgError::Invalid);
                }
                self.position += 1;
                return Ok(Element {
                    name,
                    attributes,
                    children,
                });
            }
            if self.rest().starts_with("<!--")
                || self.rest().starts_with("<![CDATA[")
                || self.rest().starts_with("<?")
            {
                return Err(SvgError::Unsupported(
                    "comments, CDATA and processing instructions in SVG logos".into(),
                ));
            }
            if self.rest().starts_with('<') {
                children.push(Node::Element(self.element()?));
                continue;
            }
            let end = self.rest().find('<').ok_or(SvgError::Invalid)?;
            let text = decode_entities(&self.rest()[..end].replace("\r\n", "\n"))?;
            self.position += end;
            children.push(Node::Text(text));
        }
    }
}

fn decode_entities(text: &str) -> Result<String, SvgError> {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        let end = rest[start..].find(';').ok_or(SvgError::Invalid)? + start;
        let entity = &rest[start + 1..end];
        let decoded = match entity {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            _ => {
                let number = if let Some(hex) = entity.strip_prefix("#x") {
                    u32::from_str_radix(hex, 16).ok()
                } else if let Some(decimal) = entity.strip_prefix('#') {
                    decimal.parse().ok()
                } else {
                    None
                };
                number.and_then(char::from_u32).ok_or(SvgError::Invalid)?
            }
        };
        out.push(decoded);
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// libxml's removal of blank text nodes (`preserveWhiteSpace = false`) between elements.
fn drop_blank_text(element: &mut Element) {
    let has_elements = element
        .children
        .iter()
        .any(|child| matches!(child, Node::Element(_)));
    if has_elements {
        element
            .children
            .retain(|child| !matches!(child, Node::Text(text) if text.chars().all(|c| matches!(c, ' ' | '\t' | '\n' | '\r'))));
    }
    for child in &mut element.children {
        if let Node::Element(child) = child {
            drop_blank_text(child);
        }
    }
}

/// `preg_replace('/\s+/', ' ', ...)`.
fn collapse(value: &str) -> String {
    let mut out = String::new();
    let mut in_space = false;
    for c in value.chars() {
        if matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0B' | '\x0C') {
            if !in_space {
                out.push(' ');
            }
            in_space = true;
        } else {
            out.push(c);
            in_space = false;
        }
    }
    out
}

/// `collapseWhitespace()` and the allowlist part of `startClean()` without links.
fn clean(element: &mut Element, ids: &mut Vec<String>) -> Result<(), SvgError> {
    for (name, value) in &mut element.attributes {
        *value = collapse(value);
        let lower = name.to_ascii_lowercase();
        let compact: String = value
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect::<String>()
            .to_ascii_lowercase();
        if lower.contains("href")
            || lower == "style"
            || compact.contains("url(")
            || compact.contains("script:")
            || compact.contains("data:")
        {
            return Err(SvgError::Unsupported(
                "links, styles and URLs in SVG logos".into(),
            ));
        }
        if lower == "id" {
            if ids.contains(value) {
                return Err(SvgError::Unsupported("duplicate ids in SVG logos".into()));
            }
            ids.push(value.clone());
        }
    }
    element.attributes.retain(|(name, _)| {
        let lower = name.to_ascii_lowercase();
        name.starts_with("xmlns")
            || ALLOWED_ATTRIBUTES.contains(&lower.as_str())
            || lower.starts_with("aria-")
            || lower.starts_with("data-")
    });
    if element
        .attributes
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("id") && name != "id")
    {
        return Err(SvgError::Unsupported(
            "upper-case id attributes in SVG logos".into(),
        ));
    }
    let mut children = Vec::new();
    for child in std::mem::take(&mut element.children) {
        match child {
            Node::Text(text) => children.push(Node::Text(collapse(&text))),
            Node::Element(mut child) => {
                let lower = child.name.to_ascii_lowercase();
                if lower == "a" || !ALLOWED_TAGS.contains(&lower.as_str()) {
                    continue;
                }
                if matches!(
                    lower.as_str(),
                    "use"
                        | "style"
                        | "font"
                        | "set"
                        | "animate"
                        | "animatemotion"
                        | "animatetransform"
                        | "animatecolor"
                ) {
                    return Err(SvgError::Unsupported(format!("<{lower}> in SVG logos")));
                }
                clean(&mut child, ids)?;
                children.push(Node::Element(child));
            }
        }
    }
    element.children = children;
    Ok(())
}

fn escape_attribute(value: &str) -> String {
    let mut out = String::new();
    for c in value.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\r' => out.push_str("&#13;"),
            '\n' => out.push_str("&#10;"),
            '\t' => out.push_str("&#9;"),
            other => out.push(other),
        }
    }
    out
}

fn escape_text(value: &str) -> String {
    let mut out = String::new();
    for c in value.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\r' => out.push_str("&#13;"),
            other => out.push(other),
        }
    }
    out
}

/// libxml's `saveXML()` of an element.
fn serialize(element: &Element, out: &mut String) {
    out.push('<');
    out.push_str(&element.name);
    for (name, value) in &element.attributes {
        out.push_str(&format!(" {name}=\"{}\"", escape_attribute(value)));
    }
    if element.children.is_empty() {
        out.push_str("/>");
        return;
    }
    out.push('>');
    for child in &element.children {
        match child {
            Node::Element(child) => serialize(child, out),
            Node::Text(text) => out.push_str(&escape_text(text)),
        }
    }
    out.push_str(&format!("</{}>", element.name));
}

/// The inline markup of a sanitized SVG with `aria-hidden="true"`.
pub(crate) fn inline_logo(source: &str) -> Result<String, SvgError> {
    if source.trim().is_empty() || source.contains("<!DOCTYPE") || source.contains("<!ENTITY") {
        return Err(SvgError::Invalid);
    }
    let mut parser = Parser {
        input: source,
        position: 0,
    };
    parser.skip_whitespace();
    if parser.rest().starts_with("<?xml") {
        let end = parser.rest().find("?>").ok_or(SvgError::Invalid)?;
        parser.position += end + 2;
        parser.skip_whitespace();
    }
    let mut root = parser.element()?;
    parser.skip_whitespace();
    if !parser.rest().is_empty() {
        return Err(SvgError::Invalid);
    }
    if root.name != "svg" {
        return Err(SvgError::Invalid);
    }
    let namespace = root
        .attributes
        .iter()
        .find(|(name, _)| name == "xmlns")
        .map(|(_, value)| value.clone());
    if namespace
        .as_deref()
        .is_some_and(|ns| ns != "http://www.w3.org/2000/svg")
    {
        return Err(SvgError::Invalid);
    }
    drop_blank_text(&mut root);
    clean(&mut root, &mut Vec::new())?;
    root.attributes.push(("aria-hidden".into(), "true".into()));
    root.attributes
        .retain(|(name, _)| name != "version" && !(name == "xmlns" && namespace.is_some()));
    let attribute = |name: &str| {
        root.attributes
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.clone())
    };
    if attribute("viewBox").is_none()
        && let (Some(width), Some(height)) = (attribute("width"), attribute("height"))
    {
        let int = |value: &str| crate::php::bytes_to_int(value.as_bytes());
        root.attributes.push((
            "viewBox".into(),
            format!("0 0 {} {}", int(&width), int(&height)),
        ));
    }
    let mut out = String::new();
    serialize(&root, &mut out);
    Ok(out)
}
