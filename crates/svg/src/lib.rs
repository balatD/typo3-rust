//! `SvgSanitizer` of TYPO3 with `enshrined/svg-sanitize`, and `SvgDocumentFactory` and
//! `SvgDocumentService` for inline SVG. What this port cannot read as libxml2 does is an error, never let
//! through.

mod css;
mod lists;
mod markup;
mod references;
mod sanitizer;
pub mod xml;

pub use sanitizer::{Unsupported, sanitize_content, sanitize_element};

use xml::{Document, Element, Node, Save, XML_NAMESPACE, XmlError};

/// Why there is no document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SvgError {
    /// The code of an `InvalidSvgException`.
    Invalid(i64),
    Unsupported(Unsupported),
}

impl From<Unsupported> for SvgError {
    fn from(error: Unsupported) -> Self {
        SvgError::Unsupported(error)
    }
}

/// `SvgDocument`.
#[derive(Debug, Clone)]
pub struct SvgDocument {
    root: Element,
}

impl SvgDocument {
    /// `SvgDocumentFactory::fromString()`.
    fn from_string(svg: &[u8]) -> Result<Self, SvgError> {
        if svg.iter().all(|byte| b" \t\n\r\0\x0b".contains(byte)) {
            return Err(SvgError::Invalid(1744620001));
        }
        let text = sanitizer::decode(svg)?.ok_or(SvgError::Invalid(1744620002))?;
        match Document::load(&text, false) {
            // The sanitizer refuses what is left of them
            Ok(document) if document.has_entity_references => Err(SvgError::Invalid(1744620001)),
            Ok(document) => Ok(Self {
                root: document.root,
            }),
            Err(XmlError::NotWellFormed) => Err(SvgError::Invalid(1744620002)),
            Err(XmlError::Unsupported(what)) => Err(Unsupported(what).into()),
        }
    }

    /// `SvgDocumentFactory::fromStringAndSanitize()`.
    pub fn from_string_and_sanitize(svg: &[u8], remove_links: bool) -> Result<Self, SvgError> {
        let xml = Self::from_string(svg)?.to_xml();
        let sanitized = sanitize_content(xml.as_bytes(), true, remove_links)?;
        Self::from_string(sanitized.as_bytes())
    }

    pub fn root_mut(&mut self) -> &mut Element {
        &mut self.root
    }

    /// `SvgDocumentService::toXml()`.
    pub fn to_xml(&self) -> String {
        self.root.save(Save::default())
    }

    /// `SvgDocumentService::toInlineMarkup()`.
    pub fn to_inline_markup(&self) -> String {
        let mut root = self.root.clone();
        import(&mut root);
        let is_svg = |(prefix, uri): &(String, String)| prefix.is_empty() && uri == SVG_NAMESPACE;
        root.declarations.retain(|declaration| !is_svg(declaration));
        let is_version = |name: &str| name == "version";
        root.attributes
            .retain(|attribute| attribute.namespace.is_some() || !is_version(&attribute.local));
        if root.attribute("viewBox").is_none()
            && let (Some(width), Some(height)) = (root.attribute("width"), root.attribute("height"))
        {
            let int = |value: &str| {
                let mut problems = Vec::new();
                let mut warnings = typo3_php::Warnings(&mut problems);
                typo3_php::operators::to_int(&value.into(), &mut warnings)
            };
            let view_box = format!("0 0 {} {}", int(width), int(height));
            root.set_attribute("viewBox", &view_box);
        }
        root.save(Save {
            ascii_attributes: true,
            ..Save::default()
        })
    }
}

const SVG_NAMESPACE: &str = "http://www.w3.org/2000/svg";

/// `importNode()` of an element that becomes the root of another document, which ends with `xmlReconciliateNs()`:
/// everything uses the namespaces the root declares, where missing ones are added.
pub fn import(root: &mut Element) {
    let mut declarations = root.declarations.clone();
    reconcile_namespaces(root, &mut declarations);
    root.declarations = declarations;
}

fn reconcile_namespaces(element: &mut Element, declarations: &mut Vec<(String, String)>) {
    let mut reconcile = |namespace: &Option<String>, prefix: &mut Option<String>| {
        let Some(uri) = namespace.as_deref().filter(|uri| *uri != XML_NAMESPACE) else {
            return;
        };
        let known = declarations.iter().find(|(_, declared)| declared == uri);
        let declared = match known {
            Some((declared, _)) => declared.clone(),
            None => {
                let wanted: String = prefix
                    .as_deref()
                    .unwrap_or("default")
                    .chars()
                    .take(20)
                    .collect();
                let is_free = |name: &String| !declarations.iter().any(|(known, _)| known == name);
                let mut names = (1..).map(|number| format!("{wanted}{number}"));
                let name = Some(wanted.clone()).filter(is_free);
                let name = name.or_else(|| names.find(is_free)).unwrap_or(wanted);
                declarations.push((name.clone(), uri.to_string()));
                name
            }
        };
        *prefix = Some(declared).filter(|prefix| !prefix.is_empty());
    };
    reconcile(&element.namespace, &mut element.prefix);
    for attribute in &mut element.attributes {
        reconcile(&attribute.namespace, &mut attribute.prefix);
    }
    for child in &mut element.children {
        if let Node::Element(child) = child {
            stacker::maybe_grow(64 * 1024, 1024 * 1024, || {
                reconcile_namespaces(child, declarations);
            });
        }
    }
}
