//! `Imaging\Svg`: `SvgDocumentFactory` (loading an SVG document like `DOMDocument::loadXML()`
//! without recovery) and `SvgDocumentService::getDimensions()`.
//!
//! The parser checks the well-formedness libxml2 enforces and keeps the attributes of the root
//! element, normalized like libxml2 does; documents it cannot judge (other encodings, parameter
//! entities, undefined entities) fail loudly. Cropping SVGs (`cropScale()`, which serializes a new
//! DOM) is not ported.

use super::instructions::ImageDimension;
use super::php_int;
use crate::{Error, Fal};

pub const INVALID_SVG_CLASS: &str = "TYPO3\\CMS\\Core\\Imaging\\Exception\\InvalidSvgException";

fn invalid(code: i64, message: impl Into<String>) -> Error {
    Error::exception(INVALID_SVG_CLASS, code, message)
}

fn not_well_formed() -> Error {
    invalid(1744620002, "SVG content could not be parsed as XML.")
}

/// A loaded SVG document: the attributes of its root element.
#[derive(Debug, Clone, PartialEq)]
pub struct SvgDocument {
    root_name: String,
    root_attributes: Vec<(String, String)>,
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
        Parser::new(svg).document()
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
        &self.root_name
    }

    /// `$documentElement->getAttribute($name)`.
    pub fn attribute(&self, name: &str) -> &str {
        self.root_attributes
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

/// `SvgDocumentService::cropScale()` and `toXml()`: not ported.
pub fn crop_scale_unsupported() -> Error {
    Error::unsupported("cropping SVG images (SvgDocumentService::cropScale(), a DOM serialization)")
}

struct Parser<'s> {
    text: &'s str,
    bytes: &'s [u8],
    at: usize,
    entities: Vec<(String, String)>,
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
        let (root_name, root_attributes) = self.element()?;
        self.misc(false)?;
        if self.at != self.bytes.len() {
            return Err(not_well_formed());
        }
        Ok(SvgDocument {
            root_name,
            root_attributes,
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
                    out.push_str(&value);
                }
            }
        }
        out.push_str(rest);
        Ok(out)
    }

    /// An element with its content; returns its name and attributes.
    fn element(&mut self) -> Result<(String, Vec<(String, String)>), Error> {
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
                return Ok((name, attributes));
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
        self.content(&name)?;
        Ok((name, attributes))
    }

    fn content(&mut self, name: &str) -> Result<(), Error> {
        loop {
            let rest = self.rest();
            let next = rest.find('<').ok_or_else(not_well_formed)?;
            let text = &rest[..next];
            if text.contains("]]>") || !text.chars().all(is_char) {
                return Err(not_well_formed());
            }
            self.expand(text, false)?;
            self.at += next;
            if self.starts("</") {
                self.at += 2;
                let closing = self.name()?;
                self.skip_whitespace();
                self.expect(">")?;
                if closing != name {
                    return Err(not_well_formed());
                }
                return Ok(());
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
                result?;
            }
        }
    }
}

/// `InvalidSvgException` of a document that is no SVG at all: the class for `catch` blocks.
pub fn is_invalid_svg(error: &Error) -> bool {
    error.class() == Some(INVALID_SVG_CLASS)
}
