//! `enshrined\svgSanitize\Sanitizer` as `SvgSanitizer` uses it: without remote references.

use std::collections::HashSet;

use crate::lists::{ALLOWED_ATTRIBUTES, ALLOWED_TAGS};
use crate::references::{self, References};
use crate::xml::{Attribute, Document, Element, Node, Save, XmlError};
use crate::{SVG_NAMESPACE, css, markup};

const XLINK_NAMESPACE: &str = "http://www.w3.org/1999/xlink";

/// Attributes that never hold a URL.
const INERT_ATTRIBUTES: &[&str] = &[
    "alt",
    "class",
    "for",
    "id",
    "label",
    "name",
    "pattern",
    "placeholder",
    "role",
    "summary",
    "title",
    "value",
    "style",
    "xmlns",
];

/// What this port cannot read, so that it cannot tell what the original makes of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unsupported(pub String);

/// `SvgSanitizer::sanitizeContent()`: empty for documents the sanitizer refuses.
pub fn sanitize_content(
    svg: &[u8],
    minify: bool,
    remove_links: bool,
) -> Result<String, Unsupported> {
    let Some(mut document) = sanitize(svg, minify, remove_links)? else {
        return Ok(String::new());
    };
    clean_references(&mut document.root);
    let xml = document.save(Save {
        long_tags: true,
        format: !minify,
        ..Save::default()
    });
    Ok(match minify {
        true => collapse_whitespace(&xml),
        false => xml,
    })
}

/// `SvgSanitizer::sanitizeNode()`: the element of the sanitized document, `None` if the sanitizer refuses it.
pub fn sanitize_element(mut element: Element) -> Result<Option<Element>, Unsupported> {
    crate::import(&mut element);
    let xml = element.save(Save {
        ascii_attributes: true,
        ..Save::default()
    });
    let Some(mut document) = sanitize(xml.as_bytes(), false, false)? else {
        return Ok(None);
    };
    clean_references(&mut document.root);
    let options = Save {
        long_tags: true,
        format: true,
        ..Save::default()
    };
    match Document::load(&document.root.save(options), true) {
        Ok(document) => Ok(Some(document.root)),
        Err(XmlError::NotWellFormed) => Ok(None),
        Err(XmlError::Unsupported(what)) => Err(Unsupported(what)),
    }
}

/// The text of a document. `None` if libxml2 and the sanitizer refuse it.
pub(crate) fn decode(svg: &[u8]) -> Result<Option<String>, Unsupported> {
    let is_wide = |start: &[u8]| svg.starts_with(start);
    if is_wide(b"\x00\x00\xfe\xff")
        || is_wide(b"\xff\xfe\x00\x00")
        || is_wide(b"\x00\x00\x00\x3c")
        || is_wide(b"\x3c\x00\x00\x00")
    {
        return Err(Unsupported("SVG documents in UTF-32".into()));
    }
    let marked = is_wide(b"\xfe\xff") || is_wide(b"\xff\xfe");
    let is_big_endian = is_wide(b"\xfe\xff") || is_wide(b"\x00\x3c\x00\x3f");
    if marked || is_big_endian || is_wide(b"\x3c\x00\x3f\x00") {
        let units = svg[if marked { 2 } else { 0 }..].chunks(2);
        let units = units.map(|unit| match (unit, is_big_endian) {
            ([high, low], true) | ([low, high], false) => Some(u16::from_be_bytes([*high, *low])),
            _ => None,
        });
        let text = units
            .collect::<Option<Vec<u16>>>()
            .and_then(|units| String::from_utf16(&units).ok());
        let declared = text
            .as_ref()
            .and_then(|text| markup::declared_encoding(text.as_bytes()));
        return match declared
            .map(|encoding| encoding.to_ascii_lowercase())
            .as_deref()
        {
            None | Some("utf-16" | "utf-16le" | "utf-16be") => Ok(text),
            Some(_) => Err(Unsupported(
                "SVG documents in UTF-16 with another name".into(),
            )),
        };
    }
    let encoding = markup::declared_encoding(svg).unwrap_or_else(|| "utf-8".into());
    match encoding.to_ascii_lowercase().as_str() {
        "utf-8" => Ok(String::from_utf8(svg.to_vec()).ok()),
        "us-ascii" | "ascii" if svg.is_ascii() => Ok(String::from_utf8(svg.to_vec()).ok()),
        "iso-8859-1" => Ok(Some(svg.iter().copied().map(char::from).collect())),
        name if !markup::is_ascii_compatible(name) => Ok(None),
        _ => Err(Unsupported(format!("SVG documents in {encoding}"))),
    }
}

/// The document with everything but the limits of references checked.
fn sanitize(svg: &[u8], minify: bool, remove_links: bool) -> Result<Option<Document>, Unsupported> {
    if svg.is_empty() {
        return Ok(None);
    }
    let Some(svg) = markup::remove_doctype(&markup::strip_php_tags(svg)) else {
        return Ok(None);
    };
    let Some(text) = decode(&svg)? else {
        return Ok(None);
    };
    // Only a document in UTF-16 can still have one
    if markup::has_internal_subset(text.as_bytes()) && !svg.is_ascii() {
        let is_wide = svg.contains(&0);
        if is_wide {
            return Ok(None);
        }
    }
    if markup::has_too_many_attributes(text.as_bytes()) {
        return Ok(None);
    }
    let mut document = match Document::load(&text, true) {
        Ok(document) => document,
        Err(XmlError::NotWellFormed) => return Ok(None),
        Err(XmlError::Unsupported(what)) => return Err(Unsupported(what)),
    };
    let root = &mut document.root;
    let namespace = root.namespace.clone();
    if namespace.as_deref().is_some_and(|uri| uri != SVG_NAMESPACE) || root.name() != "svg" {
        return Ok(None);
    }
    if minify {
        collapse(root);
    }
    let mut cleaner = Cleaner {
        namespace,
        remove_links,
        scope: Vec::new(),
    };
    if !cleaner.clean(root)? {
        // The original has a document without a root element then, which it cannot save
        return Ok(None);
    }
    Ok(Some(document))
}

fn collapse_whitespace(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_whitespace = false;
    for character in text.chars() {
        let is_whitespace = character.is_ascii_whitespace() || character == '\x0b';
        if !is_whitespace {
            out.push(character);
        } else if !in_whitespace {
            out.push(' ');
        }
        in_whitespace = is_whitespace;
    }
    out
}

fn grow<T>(work: impl FnOnce() -> T) -> T {
    stacker::maybe_grow(64 * 1024, 1024 * 1024, work)
}

/// `collapseWhitespace()`.
fn collapse(element: &mut Element) {
    for attribute in &mut element.attributes {
        attribute.value = collapse_whitespace(&attribute.value);
    }
    for child in &mut element.children {
        match child {
            Node::Element(child) => grow(|| collapse(child)),
            Node::Text(text) | Node::CData(text) => *text = collapse_whitespace(text),
            Node::Comment(_) | Node::Instruction(_) => {}
        }
    }
}

struct Cleaner {
    /// The namespace of the root element.
    namespace: Option<String>,
    remove_links: bool,
    /// The namespaces that the current element and those around it declare.
    scope: Vec<Vec<(String, String)>>,
}

impl Cleaner {
    /// `startClean()` for an element and its children; `false` if it has to be removed.
    fn clean(&mut self, element: &mut Element) -> Result<bool, Unsupported> {
        let tag = element.name().to_ascii_lowercase();
        if !ALLOWED_TAGS.contains(&tag.as_str()) || (self.remove_links && tag == "a") {
            return Ok(false);
        }
        if element.local.eq_ignore_ascii_case("use")
            && (element.name() != "use" || element.namespace != self.namespace)
        {
            return Ok(false);
        }
        if tag == "style" {
            let css = css::strip_remote(element.text().as_bytes());
            let css = String::from_utf8(css)
                .map_err(|_| Unsupported("styles of an SVG document that are not UTF-8".into()))?;
            element.children.clear();
            if !css.is_empty() {
                element.children.push(Node::Text(css));
            }
        }
        self.scope.push(element.declarations.clone());
        self.clean_hrefs(element, "");
        element.attributes.retain(|attribute| {
            !attribute.name().eq_ignore_ascii_case("xlink:href")
                || attribute.namespace.as_deref() == Some(XLINK_NAMESPACE)
        });
        self.clean_hrefs(element, "xlink");
        element.attributes.retain(is_allowed);
        let is_dirty_use = tag == "use"
            && references::href(element)
                .is_some_and(|href| !href.is_empty() && href != "0" && !href.starts_with('#'));
        let breaks_out = |attribute: &Attribute| {
            let name = attribute.name().to_ascii_lowercase();
            matches!(name.as_str(), "face" | "color" | "size")
        };
        let is_kept =
            !is_dirty_use && !(tag == "font" && element.attributes.iter().any(breaks_out));
        if is_kept {
            for child in std::mem::take(&mut element.children) {
                match child {
                    Node::Element(mut child) => {
                        if grow(|| self.clean(&mut child))? {
                            element.children.push(Node::Element(child));
                        }
                    }
                    Node::Text(text) | Node::CData(text) => {
                        element.children.push(Node::Text(text));
                    }
                    Node::Comment(_) | Node::Instruction(_) => {}
                }
            }
        }
        self.scope.pop();
        Ok(is_kept)
    }

    /// `cleanHrefAttributes()`.
    fn clean_hrefs(&self, element: &mut Element, prefix: &str) {
        let is_href = |attribute: &Attribute| {
            attribute.local.eq_ignore_ascii_case("href")
                && attribute
                    .prefix
                    .as_deref()
                    .unwrap_or("")
                    .eq_ignore_ascii_case(prefix)
        };
        let hrefs = element
            .attributes
            .iter()
            .filter(|attribute| is_href(attribute));
        for mut href in hrefs.cloned().collect::<Vec<_>>() {
            let is_same = |attribute: &Attribute| *attribute == href;
            if !css::is_safe_href(&href.value) {
                element.attributes.retain(|attribute| !is_same(attribute));
                continue;
            }
            if ALLOWED_ATTRIBUTES.contains(&href.name().as_str()) {
                continue;
            }
            element.attributes.retain(|attribute| !is_same(attribute));
            let has_one = element.attributes.iter().any(|attribute| {
                attribute.local == "href" && attribute.namespace == href.namespace
            });
            if !has_one {
                href.local = "href".into();
                if href.namespace.is_some() {
                    href.prefix = self.prefix_of(XLINK_NAMESPACE);
                }
                element.attributes.push(href);
            }
        }
    }

    /// `xmlSearchNsByHref()`: the prefix that is declared next to the element.
    fn prefix_of(&self, uri: &str) -> Option<String> {
        let mut scope = self.scope.iter().enumerate().rev();
        scope.find_map(|(level, declarations)| {
            let is_hidden = |prefix: &str| {
                let mut inner = self.scope[level + 1..].iter().flatten();
                inner.any(|(declared, _)| declared == prefix)
            };
            let mut declarations = declarations.iter();
            let found = declarations.find(|(prefix, declared)| {
                !prefix.is_empty() && declared == uri && !is_hidden(prefix)
            })?;
            Some(found.0.clone())
        })
    }
}

/// `cleanAttributesOnWhitelist()`.
fn is_allowed(attribute: &Attribute) -> bool {
    let exact = attribute.name();
    let name = exact.to_ascii_lowercase();
    let value = &attribute.value;
    let is_free = name.starts_with("aria-") || name.starts_with("data-");
    if !is_free && !ALLOWED_ATTRIBUTES.contains(&name.as_str()) {
        return false;
    }
    if name == "id" && exact != "id" {
        return false;
    }
    let may_hold_url = !is_free && !INERT_ATTRIBUTES.contains(&name.as_str());
    if may_hold_url && css::has_unsafe_url_scheme(value, name == "srcset") {
        return false;
    }
    if name == "attributename" && value.to_ascii_lowercase().contains("href") {
        return false;
    }
    if name.contains("href") && !css::is_safe_href(value) {
        return false;
    }
    !css::is_remote_attribute(&name, value)
}

/// `removeDuplicateIds()` and `removeUnsafeUseElements()`.
fn clean_references(root: &mut Element) {
    let mut referenced = HashSet::new();
    visit(root, &mut |element| {
        if element.local == "use" {
            referenced.extend(references::target(element));
        }
    });
    let mut seen = HashSet::new();
    visit(root, &mut |element| {
        let is_double = element.attribute("id").is_some_and(|id| {
            referenced.contains(id.as_bytes()) && !seen.insert(id.as_bytes().to_vec())
        });
        if is_double {
            let is_id = |a: &Attribute| a.namespace.is_none() && a.local == "id";
            element.attributes.retain(|attribute| !is_id(attribute));
        }
    });
    let references = References::new(root);
    remove_unsafe_uses(root, &references);
}

fn visit(element: &mut Element, action: &mut impl FnMut(&mut Element)) {
    action(element);
    for child in &mut element.children {
        if let Node::Element(child) = child {
            grow(|| visit(child, action));
        }
    }
}

fn remove_unsafe_uses(element: &mut Element, references: &References) {
    element.children.retain(|child| match child {
        Node::Element(child) => child.local != "use" || !references.is_unsafe(child),
        _ => true,
    });
    for child in &mut element.children {
        if let Node::Element(child) = child {
            grow(|| remove_unsafe_uses(child, references));
        }
    }
}
