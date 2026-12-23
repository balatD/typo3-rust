//! `Imaging\Svg`: `SvgDocumentFactory` (loading an SVG document like `DOMDocument::loadXML()`
//! without recovery), `SvgDocumentService::getDimensions()` and `cropScale()` with `toXml()`.
//!
//! The parser checks the well-formedness libxml2 enforces and keeps the tree of the root element,
//! normalized like libxml2 does; documents it cannot judge (other encodings, parameter entities,
//! undefined entities) fail loudly, and so does cropping documents whose namespaces the DOM
//! extension of PHP renames (SVG elements with a prefix, elements of another default namespace).

use super::instructions::ImageDimension;
use super::{Area, php_int};
use crate::{Error, Fal};

pub const INVALID_SVG_CLASS: &str = "TYPO3\\CMS\\Core\\Imaging\\Exception\\InvalidSvgException";

fn invalid(code: i64, message: impl Into<String>) -> Error {
    Error::exception(INVALID_SVG_CLASS, code, message)
}

fn not_well_formed() -> Error {
    invalid(1744620002, "SVG content could not be parsed as XML.")
}

const SVG_NAMESPACE: &str = "http://www.w3.org/2000/svg";

#[derive(Debug, Clone, PartialEq)]
enum Node {
    Element(Element),
    Text(String),
    /// A comment, CDATA section or processing instruction as it is written.
    Verbatim(String),
}

#[derive(Debug, Clone, PartialEq)]
struct Element {
    name: String,
    /// With the namespace declarations.
    attributes: Vec<(String, String)>,
    children: Vec<Node>,
}

/// A loaded SVG document.
#[derive(Debug, Clone, PartialEq)]
pub struct SvgDocument {
    root: Element,
    /// References to entities of the document, which stay references in the DOM.
    has_entity_references: bool,
}

impl SvgDocument {
    /// `SvgDocumentFactory::fromString()`.
    pub fn from_string(svg: &str) -> Result<SvgDocument, Error> {
        if svg
            .trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B'])
            .is_empty()
        {
            return Err(invalid(1744620001, "SVG content is empty."));
        }
        let svg = svg.replace("\r\n", "\n").replace('\r', "\n");
        Parser::new(&svg).document()
    }

    /// `SvgDocumentFactory::fromFile()` of a local path.
    pub fn from_path(fal: &Fal, path: &str) -> Result<SvgDocument, Error> {
        let content = fal.fs().read(path).map_err(|_| {
            invalid(
                1744620003,
                format!("SVG file \"{path}\" could not be read."),
            )
        })?;
        let content = String::from_utf8(content).map_err(|_| not_well_formed())?;
        SvgDocument::from_string(&content)
    }

    pub fn root_name(&self) -> &str {
        &self.root.name
    }

    /// `$documentElement->getAttribute($name)`.
    pub fn attribute(&self, name: &str) -> &str {
        self.root
            .attributes
            .iter()
            .find(|(attribute, _)| attribute == name)
            .map_or("", |(_, value)| value.as_str())
    }

    /// `SvgDocumentService::getDimensions()`: from `width`/`height`, else the `viewBox`, else 64.
    pub fn dimensions(&self) -> ImageDimension {
        let view_box = self.attribute("viewBox");
        let width_attribute = self.attribute("width");
        let height_attribute = self.attribute("height");
        let mut width = None;
        let mut height = None;
        let numeric = |value: &str| typo3_php::php::is_numeric(value.as_bytes()).is_some();
        let int_of_float = |value: &str| {
            typo3_php::php::float_to_int(super::php_float(&typo3_php::Value::from(value)))
        };
        if !view_box.is_empty() {
            let parts: Vec<&str> = view_box
                .trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B'])
                .split(|c: char| c.is_ascii_whitespace() || c == ',' || c == '\x0B')
                .filter(|part| !part.is_empty())
                .collect();
            if let Some(part) = parts.get(2).filter(|part| numeric(part)) {
                width = Some(int_of_float(part));
            }
            if let Some(part) = parts.get(3).filter(|part| numeric(part)) {
                height = Some(int_of_float(part));
            }
        }
        if !width_attribute.is_empty() {
            if numeric(width_attribute) {
                width = Some(int_of_float(width_attribute));
            } else if width.is_none() {
                width = Some(php_int(&typo3_php::Value::from(width_attribute)));
            }
        }
        if !height_attribute.is_empty() {
            if numeric(height_attribute) {
                height = Some(int_of_float(height_attribute));
            } else if height.is_none() {
                height = Some(php_int(&typo3_php::Value::from(height_attribute)));
            }
        }
        ImageDimension::new(width.unwrap_or(64).max(0), height.unwrap_or(64).max(0))
    }
}

type Declaration = (String, String);

/// The prefix a namespace declaration declares, empty for the default namespace.
fn declared_prefix(attribute: &str) -> Option<&str> {
    match attribute.strip_prefix("xmlns") {
        Some("") => Some(""),
        Some(rest) => rest.strip_prefix(':'),
        None => None,
    }
}

/// The prefixed namespaces an element and its descendants use, in document order.
fn used_namespaces(
    element: &Element,
    scope: &[Declaration],
    used: &mut Vec<Declaration>,
) -> Result<(), Error> {
    let unsupported = || Error::unsupported("cropping SVG images with renamed namespaces");
    let mut scope = scope.to_vec();
    for (name, uri) in &element.attributes {
        let Some(prefix) = declared_prefix(name) else {
            continue;
        };
        if (uri == SVG_NAMESPACE) != prefix.is_empty()
            || uri.contains(['"', '&', '<'])
            || scope.iter().any(|(p, u)| (p == prefix) != (u == uri))
        {
            return Err(unsupported());
        }
        scope.push((prefix.to_string(), uri.clone()));
    }
    let names = std::iter::once(&element.name).chain(element.attributes.iter().map(|(n, _)| n));
    for name in names {
        let Some((prefix, _)) = name.split_once(':') else {
            continue;
        };
        if let Some(declaration) = scope.iter().find(|(declared, _)| declared == prefix)
            && !used.contains(declaration)
        {
            if used.iter().any(|(p, u)| *p == declaration.0 || *u == declaration.1) {
                return Err(unsupported());
            }
            used.push(declaration.clone());
        }
    }
    for child in &element.children {
        if let Node::Element(child) = child {
            used_namespaces(child, &scope, used)?;
        }
    }
    Ok(())
}

/// The content of an attribute as libxml2 writes it for a document without an encoding.
fn write_attribute(out: &mut String, name: &str, value: &str) {
    out.push_str(&format!(" {name}=\""));
    for c in value.chars() {
        match c {
            '"' => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            '\t' | '\n' | '\r' => out.push_str(&format!("&#{};", c as u32)),
            c if c.is_ascii() => out.push(c),
            c => out.push_str(&format!("&#x{:X};", c as u32)),
        }
    }
    out.push('"');
}

/// An element as `saveXML()` writes it with `formatOutput`: the children of elements without
/// text are indented.
fn write_element(out: &mut String, element: &Element, level: usize, format: bool) {
    out.push_str(&format!("<{}", element.name));
    let (declarations, attributes): (Vec<_>, Vec<_>) = element
        .attributes
        .iter()
        .partition(|(name, _)| declared_prefix(name).is_some());
    for (name, value) in declarations.into_iter().chain(attributes) {
        write_attribute(out, name, value);
    }
    if element.children.is_empty() {
        out.push_str("/>");
        return;
    }
    out.push('>');
    let format = format
        && !element
            .children
            .iter()
            .any(|child| match child {
                Node::Text(_) => true,
                Node::Verbatim(markup) => markup.starts_with("<![CDATA["),
                Node::Element(_) => false,
            });
    for child in &element.children {
        if format {
            out.push('\n');
            out.push_str(&"  ".repeat(level + 1));
        }
        match child {
            Node::Element(child) => write_element(out, child, level + 1, format),
            Node::Verbatim(markup) => out.push_str(markup),
            Node::Text(text) => {
                let text = text.replace('&', "&amp;").replace('<', "&lt;");
                out.push_str(&text.replace('>', "&gt;").replace('\r', "&#13;"));
            }
        }
    }
    if format {
        out.push('\n');
        out.push_str(&"  ".repeat(level));
    }
    out.push_str(&format!("</{}>", element.name));
}

impl SvgDocument {
    /// `SvgDocumentService::cropScale()` and `toXml()`: the document in an outer `<svg>` with the
    /// crop area as `viewBox` and the target dimension.
    pub fn crop_scale(&self, area: &Area, target: ImageDimension) -> Result<String, Error> {
        if self.has_entity_references {
            return Err(Error::unsupported(
                "cropping SVG images with entity references",
            ));
        }
        let mut used = Vec::new();
        used_namespaces(&self.root, &[], &mut used)?;
        let used: Vec<(String, String)> = used
            .into_iter()
            .map(|(prefix, uri)| (format!("xmlns:{prefix}"), uri))
            .collect();

        let dimensions = self.dimensions();
        let mut inner = self.root.clone();
        inner.attributes.retain(|(name, _)| name != "xmlns");
        for declaration in &used {
            if !inner.attributes.contains(declaration) {
                inner.attributes.push(declaration.clone());
            }
        }
        for (name, value) in [("width", dimensions.width), ("height", dimensions.height)] {
            if !self.attribute(name).is_empty() {
                continue;
            }
            match inner.attributes.iter_mut().find(|(n, _)| n == name) {
                Some(attribute) => attribute.1 = value.to_string(),
                None => inner.attributes.push((name.into(), value.to_string())),
            }
            let marker = (format!("data-manipulated-{name}"), "true".to_string());
            match inner.attributes.iter_mut().find(|(n, _)| *n == marker.0) {
                Some(attribute) => *attribute = marker,
                None => inner.attributes.push(marker),
            }
        }

        let int = typo3_php::php::float_to_int;
        let view_box = format!(
            "{} {} {} {}",
            int(area.offset_left()),
            int(area.offset_top()),
            int(area.width().round()),
            int(area.height().round())
        );
        let mut attributes = vec![("xmlns".to_string(), SVG_NAMESPACE.to_string())];
        attributes.extend(used);
        attributes.push(("viewBox".into(), view_box));
        attributes.push(("width".into(), target.width.to_string()));
        attributes.push(("height".into(), target.height.to_string()));
        let aspect_ratio = self.attribute("preserveAspectRatio");
        if !aspect_ratio.is_empty() {
            attributes.push(("preserveAspectRatio".into(), aspect_ratio.into()));
        }
        let outer = Element {
            name: "svg".into(),
            attributes,
            children: vec![Node::Element(inner)],
        };
        let mut xml = String::new();
        write_element(&mut xml, &outer, 0, true);
        Ok(xml)
    }
}

struct Parser<'s> {
    text: &'s str,
    bytes: &'s [u8],
    at: usize,
    entities: Vec<(String, String)>,
    has_entity_references: std::cell::Cell<bool>,
    depth: usize,
}

fn is_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..='\u{10FFFF}')
}

fn is_name_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_' || c == ':' || (c as u32) >= 0xC0
}

fn is_name_char(c: char) -> bool {
    is_name_start(c) || c.is_ascii_digit() || c == '-' || c == '.' || c == '\u{B7}'
}

impl<'s> Parser<'s> {
    fn new(text: &'s str) -> Self {
        let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
        Parser {
            text,
            bytes: text.as_bytes(),
            at: 0,
            entities: Vec::new(),
            has_entity_references: Default::default(),
            depth: 0,
        }
    }

    fn rest(&self) -> &'s str {
        &self.text[self.at..]
    }

    fn starts(&self, prefix: &str) -> bool {
        self.rest().starts_with(prefix)
    }

    fn skip_whitespace(&mut self) -> bool {
        let start = self.at;
        while self.at < self.bytes.len()
            && matches!(self.bytes[self.at], b' ' | b'\t' | b'\n' | b'\r')
        {
            self.at += 1;
        }
        self.at > start
    }

    fn expect(&mut self, text: &str) -> Result<(), Error> {
        if !self.starts(text) {
            return Err(not_well_formed());
        }
        self.at += text.len();
        Ok(())
    }

    fn name(&mut self) -> Result<String, Error> {
        let rest = self.rest();
        let mut chars = rest.char_indices();
        match chars.next() {
            Some((_, c)) if is_name_start(c) => {}
            _ => return Err(not_well_formed()),
        }
        let end = chars
            .find(|(_, c)| !is_name_char(*c))
            .map_or(rest.len(), |(position, _)| position);
        self.at += end;
        Ok(rest[..end].to_string())
    }

    /// Text up to `terminator` (consumed), checked for XML characters.
    fn until(&mut self, terminator: &str) -> Result<&'s str, Error> {
        let rest = self.rest();
        let end = rest.find(terminator).ok_or_else(not_well_formed)?;
        let text = &rest[..end];
        if !text.chars().all(is_char) {
            return Err(not_well_formed());
        }
        self.at += end + terminator.len();
        Ok(text)
    }

    fn document(mut self) -> Result<SvgDocument, Error> {
        if self.starts("<?xml") && self.rest()[5..].starts_with([' ', '\t', '\n', '\r', '?']) {
            let declaration = self.until("?>")?;
            if let Some(position) = declaration.find("encoding") {
                let value = declaration[position + 8..]
                    .trim_start_matches([' ', '\t', '\n', '\r', '='])
                    .trim_start_matches(['"', '\''])
                    .split(['"', '\''])
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if !matches!(value.as_str(), "utf-8" | "utf8" | "us-ascii" | "ascii") {
                    return Err(Error::unsupported(format!(
                        "SVG documents in the encoding {value}"
                    )));
                }
            }
        }
        self.misc(true)?;
        if !self.starts("<") {
            return Err(not_well_formed());
        }
        let root = self.element()?;
        self.misc(false)?;
        if self.at != self.bytes.len() {
            return Err(not_well_formed());
        }
        Ok(SvgDocument {
            root,
            has_entity_references: self.has_entity_references.get(),
        })
    }

    /// Comments, processing instructions, white space and (before the root) the DOCTYPE.
    fn misc(&mut self, prolog: bool) -> Result<(), Error> {
        let mut doctype_seen = false;
        loop {
            self.skip_whitespace();
            if self.starts("<!--") {
                self.comment()?;
            } else if self.starts("<?") {
                self.processing_instruction()?;
            } else if prolog && !doctype_seen && self.starts("<!DOCTYPE") {
                self.doctype()?;
                doctype_seen = true;
            } else {
                return Ok(());
            }
        }
    }

    fn comment(&mut self) -> Result<(), Error> {
        self.at += 4;
        let text = self.until("-->")?;
        if text.contains("--") || text.ends_with('-') {
            return Err(not_well_formed());
        }
        Ok(())
    }

    fn processing_instruction(&mut self) -> Result<(), Error> {
        self.at += 2;
        let target = self.name()?;
        if target.eq_ignore_ascii_case("xml") {
            return Err(not_well_formed());
        }
        if self.starts("?>") {
            self.at += 2;
            return Ok(());
        }
        if !self.skip_whitespace() {
            return Err(not_well_formed());
        }
        self.until("?>")?;
        Ok(())
    }

    fn quoted(&mut self) -> Result<&'s str, Error> {
        let quote = match self.bytes.get(self.at) {
            Some(b'"') => "\"",
            Some(b'\'') => "'",
            _ => return Err(not_well_formed()),
        };
        self.at += 1;
        self.until(quote)
    }

    fn doctype(&mut self) -> Result<(), Error> {
        self.at += 9;
        if !self.skip_whitespace() {
            return Err(not_well_formed());
        }
        self.name()?;
        self.skip_whitespace();
        if self.starts("PUBLIC") {
            self.at += 6;
            self.skip_whitespace();
            self.quoted()?;
            self.skip_whitespace();
            self.quoted()?;
        } else if self.starts("SYSTEM") {
            self.at += 6;
            self.skip_whitespace();
            self.quoted()?;
        }
        self.skip_whitespace();
        if self.starts("[") {
            self.at += 1;
            self.internal_subset()?;
        }
        self.skip_whitespace();
        self.expect(">")
    }

    fn internal_subset(&mut self) -> Result<(), Error> {
        loop {
            self.skip_whitespace();
            if self.starts("]") {
                self.at += 1;
                return Ok(());
            }
            if self.starts("<!--") {
                self.comment()?;
            } else if self.starts("<?") {
                self.processing_instruction()?;
            } else if self.starts("<!ENTITY") {
                self.at += 8;
                if !self.skip_whitespace() {
                    return Err(not_well_formed());
                }
                if self.starts("%") {
                    return Err(Error::unsupported("parameter entities in SVG documents"));
                }
                let name = self.name()?;
                self.skip_whitespace();
                if self.starts("SYSTEM") || self.starts("PUBLIC") {
                    return Err(Error::unsupported("external entities in SVG documents"));
                }
                let value = self.quoted()?;
                if value.contains('%') || value.contains('<') {
                    return Err(Error::unsupported(
                        "entities with markup or parameter references in SVG documents",
                    ));
                }
                let value = self.expand(value, false)?;
                self.skip_whitespace();
                self.expect(">")?;
                if !self.entities.iter().any(|(existing, _)| *existing == name) {
                    self.entities.push((name, value));
                }
            } else if self.starts("<!") {
                self.at += 2;
                loop {
                    match self.bytes.get(self.at) {
                        None => return Err(not_well_formed()),
                        Some(b'"' | b'\'') => {
                            self.quoted()?;
                        }
                        Some(b'>') => {
                            self.at += 1;
                            break;
                        }
                        Some(_) => self.at += 1,
                    }
                }
            } else if self.starts("%") {
                return Err(Error::unsupported("parameter entities in SVG documents"));
            } else {
                return Err(not_well_formed());
            }
        }
    }

    /// Character and entity references of text; `attribute` normalizes white space characters.
    fn expand(&self, text: &str, attribute: bool) -> Result<String, Error> {
        let mut out = String::new();
        let mut rest = text;
        while let Some(position) = rest.find(['&', '\t', '\n', '\r']) {
            out.push_str(&rest[..position]);
            let c = rest.as_bytes()[position];
            if c != b'&' {
                out.push(if attribute { ' ' } else { c as char });
                rest = &rest[position + 1..];
                continue;
            }
            let after = &rest[position + 1..];
            let end = after.find(';').ok_or_else(not_well_formed)?;
            let reference = &after[..end];
            rest = &after[end + 1..];
            if let Some(number) = reference.strip_prefix('#') {
                let code = match number.strip_prefix('x') {
                    Some(hex) if !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit()) => {
                        u32::from_str_radix(hex, 16).ok()
                    }
                    None if !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) => {
                        number.parse().ok()
                    }
                    _ => None,
                };
                let c = code
                    .and_then(char::from_u32)
                    .filter(|c| is_char(*c))
                    .ok_or_else(not_well_formed)?;
                out.push(c);
                continue;
            }
            match reference {
                "lt" => out.push('<'),
                "gt" => out.push('>'),
                "amp" => out.push('&'),
                "apos" => out.push('\''),
                "quot" => out.push('"'),
                name => {
                    if name.is_empty()
                        || !name.starts_with(is_name_start)
                        || !name.chars().all(is_name_char)
                    {
                        return Err(not_well_formed());
                    }
                    let value = self
                        .entities
                        .iter()
                        .find(|(entity, _)| entity == name)
                        .map(|(_, value)| value.clone())
                        .ok_or_else(|| {
                            Error::unsupported(format!(
                                "the undefined entity &{name}; in SVG documents"
                            ))
                        })?;
                    self.has_entity_references.set(true);
                    out.push_str(&value);
                }
            }
        }
        out.push_str(rest);
        Ok(out)
    }

    /// An element with its content.
    fn element(&mut self) -> Result<Element, Error> {
        // libxml2's xmlParserMaxDepth without XML_PARSE_HUGE
        if self.depth >= 256 {
            return Err(not_well_formed());
        }
        self.expect("<")?;
        let name = self.name()?;
        let mut attributes: Vec<(String, String)> = Vec::new();
        loop {
            let had_space = self.skip_whitespace();
            if self.starts("/>") {
                self.at += 2;
                return Ok(Element {
                    name,
                    attributes,
                    children: Vec::new(),
                });
            }
            if self.starts(">") {
                self.at += 1;
                break;
            }
            if !had_space {
                return Err(not_well_formed());
            }
            let attribute = self.name()?;
            self.skip_whitespace();
            self.expect("=")?;
            self.skip_whitespace();
            let raw = self.quoted()?;
            if raw.contains('<') {
                return Err(not_well_formed());
            }
            let value = self.expand(raw, true)?;
            if attributes
                .iter()
                .any(|(existing, _)| *existing == attribute)
            {
                return Err(not_well_formed());
            }
            attributes.push((attribute, value));
        }
        let children = self.content(&name)?;
        Ok(Element {
            name,
            attributes,
            children,
        })
    }

    fn content(&mut self, name: &str) -> Result<Vec<Node>, Error> {
        let mut children = Vec::new();
        loop {
            let rest = self.rest();
            let next = rest.find('<').ok_or_else(not_well_formed)?;
            let text = &rest[..next];
            if text.contains("]]>") || !text.chars().all(is_char) {
                return Err(not_well_formed());
            }
            if !text.is_empty() {
                children.push(Node::Text(self.expand(text, false)?));
            }
            self.at += next;
            let start = self.at;
            if self.starts("</") {
                self.at += 2;
                let closing = self.name()?;
                self.skip_whitespace();
                self.expect(">")?;
                if closing != name {
                    return Err(not_well_formed());
                }
                return Ok(children);
            }
            if self.starts("<!--") {
                self.comment()?;
            } else if self.starts("<![CDATA[") {
                self.at += 9;
                self.until("]]>")?;
            } else if self.starts("<?") {
                self.processing_instruction()?;
            } else if self.starts("<!") {
                return Err(not_well_formed());
            } else {
                self.depth += 1;
                let result = self.element();
                self.depth -= 1;
                children.push(Node::Element(result?));
                continue;
            }
            children.push(Node::Verbatim(self.text[start..self.at].to_string()));
        }
    }
}

/// `InvalidSvgException` of a document that is no SVG at all: the class for `catch` blocks.
pub fn is_invalid_svg(error: &Error) -> bool {
    error.class() == Some(INVALID_SVG_CLASS)
}
