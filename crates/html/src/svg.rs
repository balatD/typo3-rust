//! `SvgSanitizer::sanitizeNode()` for the `<svg>` elements of HTML.

use typo3_html_sanitizer::dom::{Document, NodeId, NodeKind};
use typo3_html_sanitizer::{Error, dom};
use typo3_svg::xml::{Attribute, Element, Node};

/// The sanitized element in a fragment; `None` if nothing is left in it.
pub(crate) fn sanitize_node(doc: &mut Document, node: NodeId) -> Result<Option<NodeId>, Error> {
    let mut missing = Vec::new();
    let Some(mut element) = to_xml(doc, node, &mut Vec::new(), &mut missing) else {
        return Ok(None);
    };
    element.declarations.extend(missing);
    let sanitized = typo3_svg::sanitize_element(element);
    let sanitized = sanitized.map_err(|what| Error::unsupported(what.0))?;
    let Some(sanitized) = sanitized.filter(|element| !element.children.is_empty()) else {
        return Ok(None);
    };
    let fragment = doc.create_fragment();
    let node = import(doc, &sanitized)
        .map_err(|error| Error::unsupported(format!("SVG in HTML ({error:?})")))?;
    doc.append_child(fragment, node);
    Ok(Some(fragment))
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// The element for `typo3-svg`. `missing` are the namespaces declared around it.
fn to_xml(
    doc: &Document,
    node: NodeId,
    scope: &mut Vec<(String, String)>,
    missing: &mut Vec<(String, String)>,
) -> Option<Element> {
    let element = doc.element(node)?;
    let definition = |id: dom::NsId| {
        let namespace = doc.namespace(id);
        let prefix = namespace.prefix.as_deref().map(text).unwrap_or_default();
        (prefix, text(&namespace.href))
    };
    let declarations: Vec<_> = element.ns_defs.iter().map(|id| definition(*id)).collect();
    scope.extend(declarations.iter().cloned());
    let mut resolve = |id: Option<dom::NsId>| match id.map(definition) {
        Some((prefix, uri)) => {
            let declaration = (prefix.clone(), uri.clone());
            if prefix != "xml" && !scope.contains(&declaration) && !missing.contains(&declaration) {
                missing.push(declaration);
            }
            (Some(prefix).filter(|prefix| !prefix.is_empty()), Some(uri))
        }
        None => (None, None),
    };
    let (prefix, namespace) = resolve(element.ns);
    let attributes = element.attrs.iter().map(|attribute| {
        let (prefix, namespace) = resolve(attribute.ns);
        Attribute {
            prefix,
            local: text(&attribute.name),
            namespace,
            value: text(&attribute.value),
        }
    });
    let attributes = attributes.collect();
    let mut children = Vec::new();
    for child in doc.children(node) {
        children.extend(match doc.kind(child) {
            NodeKind::Element(_) => {
                typo3_html_sanitizer::with_stack(|| to_xml(doc, child, scope, missing))
                    .map(Node::Element)
            }
            NodeKind::Text(data) => Some(Node::Text(text(data))),
            NodeKind::CData(data) => Some(Node::CData(text(data))),
            NodeKind::Comment(data) => Some(Node::Comment(text(data))),
            NodeKind::ProcessingInstruction { target, data } => Some(Node::Instruction(format!(
                "{} {}",
                text(target),
                text(data)
            ))),
            NodeKind::Document | NodeKind::Fragment => None,
        });
    }
    scope.truncate(scope.len() - declarations.len());
    Some(Element {
        prefix,
        local: text(&element.name),
        namespace,
        declarations,
        attributes,
        children,
    })
}

/// `importNode()`.
fn import(doc: &mut Document, element: &Element) -> Result<NodeId, dom::DomException> {
    const XMLNS: &[u8] = b"http://www.w3.org/2000/xmlns/";
    let name = element.name();
    let node = match &element.namespace {
        Some(uri) => doc.create_element_ns(uri.as_bytes(), name.as_bytes())?,
        None => doc.create_element(name.as_bytes())?,
    };
    for (prefix, uri) in &element.declarations {
        let name = match prefix.is_empty() {
            true => "xmlns".to_string(),
            false => format!("xmlns:{prefix}"),
        };
        doc.set_attribute_ns(node, XMLNS, name.as_bytes(), uri.as_bytes())?;
    }
    for attribute in &element.attributes {
        let name = attribute.name();
        let value = attribute.value.as_bytes();
        match &attribute.namespace {
            Some(uri) => doc.set_attribute_ns(node, uri.as_bytes(), name.as_bytes(), value)?,
            None => doc.set_attribute(node, name.as_bytes(), value)?,
        }
    }
    for child in &element.children {
        let child = match child {
            Node::Element(child) => typo3_html_sanitizer::with_stack(|| import(doc, child))?,
            Node::Text(text) => doc.create_text(text.as_bytes()),
            Node::CData(text) => doc.create_cdata(text.as_bytes()),
            Node::Comment(_) | Node::Instruction(_) => continue,
        };
        doc.append_child(node, child);
    }
    Ok(node)
}
