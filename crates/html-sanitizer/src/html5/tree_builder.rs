//! `Masterminds\HTML5\Parser\DOMTreeBuilder` building a fragment, with
//! `TreeBuildingRules`, for the options of the sanitizer (`disable_html_ns`, no
//! `xmlNamespaces`, no `implicitNamespaces`, no target document).

use std::collections::HashMap;

use super::elements;
use super::tokenizer::Attributes;
use crate::Error;
use crate::dom::{
    Document, NAMESPACE_HTML, NAMESPACE_MATHML, NAMESPACE_SVG, NAMESPACE_XLINK, NAMESPACE_XML,
    NAMESPACE_XMLNS, NodeId,
};

const IM_BEFORE_HTML: i32 = 1;
const IM_BEFORE_HEAD: i32 = 2;
const IM_IN_HEAD: i32 = 3;
const IM_IN_HEAD_NOSCRIPT: i32 = 4;
const IM_AFTER_HEAD: i32 = 5;
const IM_IN_BODY: i32 = 6;
const IM_AFTER_BODY: i32 = 17;
const IM_IN_SVG: i32 = 22;
const IM_IN_MATHML: i32 = 23;

/// A namespace map of the stack: prefix → URI.
type NamespaceMap = Vec<(Vec<u8>, &'static [u8])>;

pub struct TreeBuilder {
    pub doc: Document,
    pub fragment: NodeId,
    current: NodeId,
    insert_mode: i32,
    only_inline: Option<Vec<u8>>,
    ns_stack: Vec<NamespaceMap>,
    pushes: HashMap<NodeId, usize>,
}

fn ns_roots(name: &[u8]) -> Option<&'static [u8]> {
    match name {
        b"html" => Some(NAMESPACE_HTML),
        b"svg" => Some(NAMESPACE_SVG),
        b"math" => Some(NAMESPACE_MATHML),
        _ => None,
    }
}

fn lookup(map: &NamespaceMap, prefix: &[u8]) -> Option<&'static [u8]> {
    map.iter()
        .find(|(candidate, _)| candidate == prefix)
        .map(|(_, uri)| *uri)
}

/// `($pos = strpos($name, ':')) ? substr($name, 0, $pos) : …`: a colon at position 0 does not
/// count.
fn prefix_of(name: &[u8]) -> Option<&[u8]> {
    match name.iter().position(|&c| c == b':') {
        Some(position) if position > 0 => Some(&name[..position]),
        _ => None,
    }
}

impl TreeBuilder {
    /// `new DOMTreeBuilder(true, $options)`.
    pub fn new_fragment() -> Self {
        let mut doc = Document::new();
        let fragment = doc.create_fragment();
        Self {
            doc,
            fragment,
            current: fragment,
            insert_mode: IM_IN_BODY,
            only_inline: None,
            ns_stack: vec![vec![
                (Vec::new(), NAMESPACE_HTML),
                (b"xml".to_vec(), NAMESPACE_XML),
                (b"xmlns".to_vec(), NAMESPACE_XMLNS),
                (b"xlink".to_vec(), NAMESPACE_XLINK),
            ]],
            pushes: HashMap::new(),
        }
    }

    fn is_current_element(&self) -> bool {
        self.doc.is_element(self.current)
    }

    pub fn start_tag(
        &mut self,
        name: &[u8],
        attributes: Attributes,
        mut self_closing: bool,
    ) -> Result<i32, Error> {
        let mut name = name.to_vec();
        let mut lname = name.clone();
        if name == b"image" && !(self.insert_mode == IM_IN_SVG || self.insert_mode == IM_IN_MATHML)
        {
            name = b"img".to_vec();
        }
        if self.insert_mode >= IM_IN_BODY && elements::is_a(&name, elements::AUTOCLOSE_P) {
            self.autoclose(b"p");
        }
        match name.as_slice() {
            b"html" => self.insert_mode = IM_BEFORE_HEAD,
            b"head" => {
                if self.insert_mode <= IM_BEFORE_HEAD {
                    self.insert_mode = IM_IN_HEAD;
                }
            }
            b"body" => self.insert_mode = IM_IN_BODY,
            b"svg" => self.insert_mode = IM_IN_SVG,
            b"math" => self.insert_mode = IM_IN_MATHML,
            b"noscript" if self.insert_mode == IM_IN_HEAD => {
                self.insert_mode = IM_IN_HEAD_NOSCRIPT;
            }
            _ => {}
        }
        if self.insert_mode == IM_IN_SVG {
            lname = elements::normalize_svg_element(&lname);
        }
        let mut pushes = 0;
        if let Some(root) = ns_roots(&lname)
            && lookup(&self.ns_stack[0], b"") != Some(root)
        {
            let mut map: NamespaceMap = vec![(Vec::new(), root)];
            map.extend(
                self.ns_stack[0]
                    .iter()
                    .filter(|(prefix, _)| !prefix.is_empty())
                    .cloned(),
            );
            self.ns_stack.insert(0, map);
            pushes += 1;
        }
        if let Some(only_inline) = self.only_inline.clone()
            && elements::is_a(&lname, elements::BLOCK_TAG)
        {
            self.autoclose(&only_inline);
            self.only_inline = None;
        }
        if self.is_current_element() {
            for parent_name in elements::optional_end_elements_parents_to_close(&lname) {
                if self.is_current_element()
                    && self.doc.tag_name(self.current) == parent_name.as_bytes()
                {
                    self.autoclose(parent_name.as_bytes());
                }
            }
        }
        let prefix = prefix_of(&lname).unwrap_or(b"");
        let created = match lookup(&self.ns_stack[0], prefix) {
            Some(uri) if !prefix.is_empty() => self.doc.create_element_ns(uri, &lname),
            _ => self.doc.create_element(&lname),
        };
        let element = match created {
            Ok(element) => element,
            Err(_) => self.doc.create_element(b"invalid").expect("a valid name"),
        };
        if elements::is_a(&lname, elements::BLOCK_ONLY_INLINE) {
            self.only_inline = Some(lname.clone());
        }
        if pushes > 0 && !elements::is_a(&name, elements::VOID_TAG) {
            self.pushes.insert(element, pushes);
        }
        for (attribute_name, value) in attributes {
            if attribute_name == b"xmlns" {
                continue;
            }
            let attribute_name = if self.insert_mode == IM_IN_SVG {
                elements::normalize_svg_attribute(&attribute_name)
            } else if self.insert_mode == IM_IN_MATHML {
                elements::normalize_mathml_attribute(&attribute_name)
            } else {
                attribute_name
            };
            let value = value.unwrap_or_default();
            let prefix = prefix_of(&attribute_name);
            let _ = match prefix {
                Some(b"xmlns") => {
                    self.doc
                        .set_attribute_ns(element, NAMESPACE_XMLNS, &attribute_name, &value)
                }
                Some(prefix) if lookup(&self.ns_stack[0], prefix).is_some() => {
                    let uri = lookup(&self.ns_stack[0], prefix).expect("checked");
                    self.doc
                        .set_attribute_ns(element, uri, &attribute_name, &value)
                }
                _ => self.doc.set_attribute(element, &attribute_name, &value),
            };
        }
        if self.fragment != self.current && has_rules(&name) {
            self.current = self.evaluate_rules(element);
        } else {
            self.doc.append_child(self.current, element);
            if !elements::is_a(&name, elements::VOID_TAG) {
                self.current = element;
            }
            if elements::is_html5_element(&name) {
                self_closing = false;
            }
        }
        if self.insert_mode <= IM_BEFORE_HEAD && name != b"head" && name != b"html" {
            self.insert_mode = IM_IN_BODY;
        }
        if pushes > 0 && elements::is_a(&name, elements::VOID_TAG) {
            for _ in 0..pushes {
                self.ns_stack.remove(0);
            }
        }
        if self_closing {
            self.end_tag(&name)?;
        }
        Ok(elements::element(&name))
    }

    pub fn end_tag(&mut self, name: &[u8]) -> Result<(), Error> {
        let mut lname = name.to_vec();
        if name == b"br" {
            self.start_tag(b"br", Vec::new(), false)?;
        } else if elements::is_a(name, elements::VOID_TAG) {
            return Ok(());
        }
        if self.insert_mode <= IM_BEFORE_HTML {
            if matches!(name, b"html" | b"br" | b"head" | b"title") {
                self.start_tag(b"html", Vec::new(), false)?;
                self.end_tag(name)?;
                self.insert_mode = IM_BEFORE_HEAD;
            }
            return Ok(());
        }
        if self.insert_mode == IM_IN_SVG {
            lname = elements::normalize_svg_element(&lname);
        }
        let current = self.current;
        if lname == b"html" {
            return Ok(());
        }
        if let Some(pushes) = self.pushes.remove(&current) {
            for _ in 0..pushes {
                self.ns_stack.remove(0);
            }
        }
        self.autoclose(&lname);
        match lname.as_slice() {
            b"head" => self.insert_mode = IM_AFTER_HEAD,
            b"body" => self.insert_mode = IM_AFTER_BODY,
            b"svg" | b"mathml" => self.insert_mode = IM_IN_BODY,
            _ => {}
        }
        Ok(())
    }

    pub fn comment(&mut self, data: &[u8]) {
        let node = self.doc.create_comment(data);
        self.doc.append_child(self.current, node);
    }

    pub fn text(&mut self, data: &[u8]) {
        if self.insert_mode < IM_IN_HEAD {
            return;
        }
        let node = self.doc.create_text(data);
        self.doc.append_child(self.current, node);
    }

    pub fn cdata(&mut self, data: &[u8]) {
        let node = self.doc.create_cdata(data);
        self.doc.append_child(self.current, node);
    }

    pub fn processing_instruction(&mut self, name: &[u8], data: &[u8]) -> Result<(), Error> {
        let node = self
            .doc
            .create_processing_instruction(name, data)
            .map_err(|exception| {
                Error::exception("DOMException", exception.code, "Invalid Character Error")
            })?;
        self.doc.append_child(self.current, node);
        Ok(())
    }

    /// `autoclose($tagName)`.
    fn autoclose(&mut self, tag_name: &[u8]) -> bool {
        let mut working = Some(self.current);
        while let Some(node) = working {
            if !self.doc.is_element(node) {
                return false;
            }
            let working_name = self.doc.tag_name(node);
            if working_name == tag_name {
                self.current = self.doc.parent(node).unwrap_or(self.fragment);
                return true;
            }
            if tag_name == b"p"
                && node != self.current
                && elements::is_a(&working_name, elements::AUTOCLOSE_P)
            {
                return false;
            }
            working = self.doc.parent(node);
        }
        false
    }

    /// `TreeBuildingRules::evaluate($new, $current)`.
    fn evaluate_rules(&mut self, new: NodeId) -> NodeId {
        let close: &[&[u8]] = match self.doc.tag_name(new).as_slice() {
            b"li" => &[b"li"],
            b"dt" | b"dd" => &[b"dt", b"dd"],
            b"rt" | b"rp" => &[b"rt", b"rp"],
            b"optgroup" => &[b"optgroup"],
            b"option" => &[b"option"],
            b"tr" => &[b"tr"],
            b"td" | b"th" => &[b"th", b"td"],
            b"tbody" | b"thead" | b"tfoot" | b"table" => &[b"thead", b"tfoot", b"tbody"],
            _ => return self.current,
        };
        let current_name = self.doc.tag_name(self.current);
        if close.contains(&current_name.as_slice())
            && let Some(parent) = self.doc.parent(self.current)
        {
            self.doc.append_child(parent, new);
        } else {
            self.doc.append_child(self.current, new);
        }
        new
    }
}

/// `TreeBuildingRules::hasRules($tagname)`.
fn has_rules(name: &[u8]) -> bool {
    matches!(
        name,
        b"li"
            | b"dd"
            | b"dt"
            | b"rt"
            | b"rp"
            | b"tr"
            | b"th"
            | b"td"
            | b"thead"
            | b"tfoot"
            | b"tbody"
            | b"table"
            | b"optgroup"
            | b"option"
    )
}
