//! `Visitor\VisitorInterface` and `Visitor\CommonVisitor`. Logging (PSR-3 debug messages) is
//! left out: it has no effect on the result.

use std::rc::Rc;

use crate::Error;
use crate::behavior::{Behavior, NodeBehavior, Tag};
use crate::dom::{Document, NodeId, NodeKind};
use crate::sanitizer::Context;

/// `VisitorInterface`: `enter_node()` and `leave_node()` may replace the node (`None` removes
/// it).
pub trait Visitor {
    fn before_traverse(&self, _context: &Context) {}

    fn enter_node(
        &self,
        _doc: &mut Document,
        node: NodeId,
        _context: &Context,
    ) -> Result<Option<NodeId>, Error> {
        Ok(Some(node))
    }

    fn leave_node(
        &self,
        _doc: &mut Document,
        node: NodeId,
        _context: &Context,
    ) -> Result<Option<NodeId>, Error> {
        Ok(Some(node))
    }

    fn after_traverse(&self, _context: &Context) {}
}

/// `CommonVisitor`: applies the tags, attributes and values of a [`Behavior`].
pub struct CommonVisitor {
    behavior: Rc<Behavior>,
}

/// `Behavior\NodeException`: the node replacing the element whose attribute was invalid.
struct NodeException(Option<NodeId>);

impl CommonVisitor {
    pub fn new(behavior: Rc<Behavior>) -> Self {
        Self { behavior }
    }

    fn enter_dom_element(
        &self,
        doc: &mut Document,
        dom_node: Option<NodeId>,
        node: &NodeBehavior,
    ) -> Result<Option<NodeId>, Error> {
        let (Some(element), Some(tag)) = (dom_node.filter(|n| doc.is_element(*n)), node.as_tag())
        else {
            return Ok(dom_node);
        };
        let dom_node = self.process_attributes(doc, element, tag)?;
        let dom_node = self.process_children(doc, dom_node, tag);
        if let Some(element) = dom_node.filter(|n| doc.is_element(*n))
            && doc.attributes(element).is_empty()
            && tag.shall_purge_without_attrs()
        {
            return Ok(None);
        }
        Ok(self.handle_mandatory_attributes(doc, dom_node, tag))
    }

    fn process_attributes(
        &self,
        doc: &mut Document,
        element: NodeId,
        tag: &Tag,
    ) -> Result<Option<NodeId>, Error> {
        let mut index = doc.attributes(element).len();
        while index > 0 {
            index -= 1;
            let Some(attr) = doc.attributes(element).get(index) else {
                continue;
            };
            let name = attr.name.to_ascii_lowercase();
            let value = attr.value.clone();
            let valid = match tag.get_attr(&name) {
                Some(declared) => declared.matches_value(&value)?,
                None => false,
            };
            if !valid
                && let Err(NodeException(replacement)) =
                    self.handle_invalid_attr(doc, element, &name)
            {
                return Ok(replacement);
            }
        }
        Ok(Some(element))
    }

    fn process_children(
        &self,
        doc: &mut Document,
        dom_node: Option<NodeId>,
        tag: &Tag,
    ) -> Option<NodeId> {
        let element = dom_node.filter(|n| doc.is_element(*n))?;
        if !tag.shall_allow_children()
            && doc.has_child_nodes(element)
            && self.behavior.shall_remove_unexpected_children()
        {
            for child in doc.children(element).into_iter().rev() {
                doc.remove_child(child);
            }
        }
        Some(element)
    }

    fn handle_mandatory_attributes(
        &self,
        doc: &mut Document,
        dom_node: Option<NodeId>,
        tag: &Tag,
    ) -> Option<NodeId> {
        let element = dom_node.filter(|n| doc.is_element(*n))?;
        for attr in tag.attrs() {
            if attr.is_mandatory() && !doc.has_attribute(element, attr.name().as_bytes()) {
                return self.handle_invalid_node(doc, element);
            }
        }
        Some(element)
    }

    fn handle_invalid_node(&self, doc: &mut Document, dom_node: NodeId) -> Option<NodeId> {
        let encode = match doc.kind(dom_node) {
            NodeKind::Comment(_) => self.behavior.shall_encode_invalid_comment(),
            NodeKind::CData(_) => self.behavior.shall_encode_invalid_cdata_section(),
            NodeKind::ProcessingInstruction { .. } => {
                self.behavior.shall_encode_invalid_processing_instruction()
            }
            _ => false,
        };
        if encode {
            return Some(convert_to_text(doc, dom_node));
        }
        if doc.is_element(dom_node) {
            if self.behavior.shall_allow_custom_elements() && is_custom_element(doc, dom_node) {
                return Some(dom_node);
            }
            if self.behavior.shall_encode_invalid_tag() {
                return Some(convert_to_text(doc, dom_node));
            }
        }
        None
    }

    fn handle_invalid_attr(
        &self,
        doc: &mut Document,
        dom_node: NodeId,
        name: &[u8],
    ) -> Result<(), NodeException> {
        if self.behavior.shall_encode_invalid_attr() {
            return Err(NodeException(Some(convert_to_text(doc, dom_node))));
        }
        if !doc.is_element(dom_node) {
            return Err(NodeException(None));
        }
        doc.remove_attribute(dom_node, name);
        Ok(())
    }
}

/// `convertToText()`: the node serialized by `HTML5::saveHTML()` as text node.
fn convert_to_text(doc: &mut Document, dom_node: NodeId) -> NodeId {
    let html = crate::html5::save_html(doc, dom_node);
    doc.create_text(&html)
}

/// `hasNonEmptyChildren()`: children other than whitespace-only text (CDATA counts as text).
fn has_non_empty_children(doc: &Document, dom_node: NodeId) -> bool {
    doc.children(dom_node)
        .into_iter()
        .rev()
        .any(|child| match doc.kind(child) {
            NodeKind::Text(data) | NodeKind::CData(data) => {
                !typo3_php::string::trim(data).is_empty()
            }
            _ => true,
        })
}

/// `isCustomElement()`: `#^[a-z][a-z0-9]*-.+#`.
fn is_custom_element(doc: &Document, dom_node: NodeId) -> bool {
    let name = doc.node_name(dom_node);
    let Some(first) = name.first() else {
        return false;
    };
    if !first.is_ascii_lowercase() {
        return false;
    }
    let rest = &name[1..];
    let alnum = rest
        .iter()
        .take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        .count();
    // `.` does not match a line feed; at least one character must follow the hyphen
    rest.get(alnum) == Some(&b'-') && rest.get(alnum + 1).is_some_and(|c| *c != b'\n')
}

impl Visitor for CommonVisitor {
    fn enter_node(
        &self,
        doc: &mut Document,
        dom_node: NodeId,
        context: &Context,
    ) -> Result<Option<NodeId>, Error> {
        match doc.kind(dom_node) {
            NodeKind::ProcessingInstruction { .. } => {
                return Ok(self.handle_invalid_node(doc, dom_node));
            }
            NodeKind::CData(_) | NodeKind::Comment(_) | NodeKind::Element(_) => {}
            _ => return Ok(Some(dom_node)),
        }
        let Some(node) = self.behavior.get_node(&doc.node_name(dom_node)).cloned() else {
            return Ok(self.handle_invalid_node(doc, dom_node));
        };
        let behavior = &self.behavior;
        let result = match &node {
            NodeBehavior::Handler(handler) => {
                let mut current = Some(dom_node);
                if handler.shall_handle_first() {
                    current =
                        handler
                            .handler
                            .handle(&handler.node, current, doc, context, behavior)?;
                }
                if handler.shall_process_defaults() && current.is_some_and(|n| doc.is_element(n)) {
                    current = self.enter_dom_element(doc, current, &handler.node)?;
                }
                if !handler.shall_handle_first() {
                    current =
                        handler
                            .handler
                            .handle(&handler.node, current, doc, context, behavior)?;
                }
                current
            }
            NodeBehavior::Comment(comment) => {
                let handled = crate::behavior::Handler::handle(
                    comment,
                    &node,
                    Some(dom_node),
                    doc,
                    context,
                    behavior,
                )?;
                self.enter_dom_element(doc, handled, &node)?
            }
            NodeBehavior::CdataSection(cdata) => {
                let handled = crate::behavior::Handler::handle(
                    cdata,
                    &node,
                    Some(dom_node),
                    doc,
                    context,
                    behavior,
                )?;
                self.enter_dom_element(doc, handled, &node)?
            }
            NodeBehavior::Tag(_) => {
                if doc.is_element(dom_node) {
                    self.enter_dom_element(doc, Some(dom_node), &node)?
                } else {
                    Some(dom_node)
                }
            }
        };
        Ok(result)
    }

    fn leave_node(
        &self,
        doc: &mut Document,
        dom_node: NodeId,
        _context: &Context,
    ) -> Result<Option<NodeId>, Error> {
        if !doc.is_element(dom_node) {
            return Ok(Some(dom_node));
        }
        let Some(node) = self.behavior.get_node(&doc.node_name(dom_node)) else {
            if self.behavior.shall_allow_custom_elements() && is_custom_element(doc, dom_node) {
                return Ok(Some(dom_node));
            }
            return Ok(None);
        };
        if let NodeBehavior::Tag(tag) = node
            && tag.shall_purge_without_children()
            && !has_non_empty_children(doc, dom_node)
        {
            return Ok(None);
        }
        Ok(Some(dom_node))
    }
}
