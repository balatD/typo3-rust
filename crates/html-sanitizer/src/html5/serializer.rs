//! `Masterminds\HTML5\Serializer\OutputRules` with its `Traverser`, and the subclass
//! `TYPO3\HtmlSanitizer\Serializer\Rules` the sanitizer serializes with.

use super::elements;
use crate::behavior::Behavior;
use crate::dom::{
    Document, NAMESPACE_HTML, NAMESPACE_MATHML, NAMESPACE_SVG, NAMESPACE_XML, NAMESPACE_XMLNS,
    NodeId, NodeKind,
};

const IM_IN_HTML: u8 = 1;
const IM_IN_SVG: u8 = 2;
const IM_IN_MATHML: u8 = 3;

/// `OutputRules::$implicitNamespaces`.
const IMPLICIT_NAMESPACES: [&[u8]; 5] = [
    NAMESPACE_HTML,
    NAMESPACE_SVG,
    NAMESPACE_MATHML,
    NAMESPACE_XML,
    NAMESPACE_XMLNS,
];

/// `OutputRules::$nonBooleanAttributes`, the attribute names of the first rule.
const NON_BOOLEAN_ATTRIBUTES: [&str; 70] = [
    "href",
    "hreflang",
    "http-equiv",
    "icon",
    "id",
    "keytype",
    "kind",
    "label",
    "lang",
    "language",
    "list",
    "maxlength",
    "media",
    "method",
    "name",
    "placeholder",
    "rel",
    "rows",
    "rowspan",
    "sandbox",
    "spellcheck",
    "scope",
    "seamless",
    "shape",
    "size",
    "sizes",
    "span",
    "src",
    "srcdoc",
    "srclang",
    "srcset",
    "start",
    "step",
    "style",
    "summary",
    "tabindex",
    "target",
    "title",
    "type",
    "value",
    "width",
    "border",
    "charset",
    "cite",
    "class",
    "code",
    "codebase",
    "color",
    "cols",
    "colspan",
    "content",
    "coords",
    "data",
    "datetime",
    "default",
    "dir",
    "dirname",
    "enctype",
    "for",
    "form",
    "formaction",
    "headers",
    "height",
    "accept",
    "accept-charset",
    "accesskey",
    "action",
    "align",
    "alt",
    "bgcolor",
];

/// The serializer: plain `OutputRules` (`HTML5::saveHTML()`) or the sanitizer's `Rules` with
/// a behavior.
pub struct Serializer<'a> {
    doc: &'a Document,
    out: Vec<u8>,
    output_mode: u8,
    /// `Rules` of the sanitizer (with `encode_attributes`) instead of plain `OutputRules`.
    rules: Option<&'a Behavior>,
    typo3: bool,
}

/// `Traverser::isLocalElement()`.
fn is_local_element(doc: &Document, node: NodeId) -> bool {
    matches!(
        doc.namespace_uri(node),
        Some(uri) if !uri.is_empty() && (uri == NAMESPACE_HTML || uri == NAMESPACE_MATHML || uri == NAMESPACE_SVG)
    )
}

impl<'a> Serializer<'a> {
    /// `new OutputRules($stream, ['encode_entities' => false])`.
    pub fn output_rules(doc: &'a Document) -> Self {
        Self {
            doc,
            out: Vec::new(),
            output_mode: IM_IN_HTML,
            rules: None,
            typo3: false,
        }
    }

    /// `(new Rules($stream, $options))->withBehavior($behavior)` with `encode_attributes`.
    pub fn sanitizer_rules(doc: &'a Document, behavior: &'a Behavior) -> Self {
        Self {
            doc,
            out: Vec::new(),
            output_mode: IM_IN_HTML,
            rules: Some(behavior),
            typo3: true,
        }
    }

    pub fn into_output(self) -> Vec<u8> {
        self.out
    }

    /// `Traverser::walk()` for a fragment or a node.
    pub fn walk(&mut self, node: NodeId) {
        match self.doc.kind(node) {
            NodeKind::Fragment | NodeKind::Document => self.children(node),
            _ => self.node(node),
        }
    }

    fn children(&mut self, node: NodeId) {
        for child in self.doc.children(node) {
            self.node(child);
        }
    }

    /// `Traverser::node()`.
    fn node(&mut self, node: NodeId) {
        match self.doc.kind(node) {
            NodeKind::Element(_) => self.element(node),
            NodeKind::Text(_) => self.text(node),
            NodeKind::CData(data) => {
                let dumped = dump_cdata(data);
                self.out.extend_from_slice(&dumped);
            }
            NodeKind::ProcessingInstruction { target, data } => {
                self.out.extend_from_slice(b"<?");
                self.out.extend_from_slice(target);
                self.out.push(b' ');
                self.out.extend_from_slice(data);
                self.out.extend_from_slice(b"?>");
            }
            NodeKind::Comment(data) => {
                self.out.extend_from_slice(b"<!--");
                self.out.extend_from_slice(data);
                self.out.extend_from_slice(b"-->");
            }
            NodeKind::Document | NodeKind::Fragment => {}
        }
    }

    fn name_of(&self, node: NodeId) -> Vec<u8> {
        if is_local_element(self.doc, node) {
            self.doc.local_name(node).unwrap_or_default().to_vec()
        } else {
            self.doc.tag_name(node)
        }
    }

    fn element(&mut self, node: NodeId) {
        crate::with_stack(|| self.element_unguarded(node));
    }

    fn element_unguarded(&mut self, node: NodeId) {
        if self.typo3 {
            self.typo3_element(node);
        } else {
            self.output_rules_element(node);
        }
    }

    /// `OutputRules::element()`.
    fn output_rules_element(&mut self, node: NodeId) {
        let mut name = self.name_of(node);
        if name == b"svg" {
            self.output_mode = IM_IN_SVG;
            name = elements::normalize_svg_element(&name);
        } else if name == b"math" {
            self.output_mode = IM_IN_MATHML;
        }
        self.open_tag(node);
        let handled_as_void_tag = self.output_mode != IM_IN_HTML && !self.doc.has_child_nodes(node);
        if elements::is_a(&name, elements::TEXT_RAW) {
            for child in self.doc.children(node) {
                match self.doc.kind(child) {
                    NodeKind::Text(data) | NodeKind::CData(data) | NodeKind::Comment(data) => {
                        self.out.extend_from_slice(data);
                    }
                    NodeKind::Element(_) => self.element(child),
                    _ => {}
                }
            }
        } else {
            if self.doc.has_child_nodes(node) {
                self.children(node);
            }
            if name == b"svg" || name == b"math" {
                self.output_mode = IM_IN_HTML;
            }
        }
        if !handled_as_void_tag && !elements::is_a(&name, elements::VOID_TAG) {
            self.close_tag(node);
        }
    }

    /// `Rules::element()` of the sanitizer: raw text elements are encoded unless the behavior
    /// allows insecure raw text.
    fn typo3_element(&mut self, node: NodeId) {
        let name = self.name_of(node);
        if !self.is_raw_text(Some(node)) || name == b"svg" || name == b"math" {
            self.output_rules_element(node);
            return;
        }
        self.open_tag(node);
        if self.shall_allow_insecure_raw_text(Some(node)) {
            for child in self.doc.children(node) {
                match self.doc.kind(child) {
                    NodeKind::Text(data) | NodeKind::CData(data) | NodeKind::Comment(data) => {
                        self.out.extend_from_slice(data);
                    }
                    NodeKind::Element(_) => self.element(child),
                    _ => {}
                }
            }
        } else if self.doc.has_child_nodes(node) {
            self.children(node);
        }
        if !self.is_void(Some(node)) {
            self.close_tag(node);
        }
    }

    fn text(&mut self, node: NodeId) {
        let data = self.doc.data(node).to_vec();
        if self.typo3 {
            let parent = self.doc.parent(node);
            if !self.shall_allow_insecure_raw_text(parent) {
                let encoded = self.enc(&data, false);
                self.out.extend_from_slice(&encoded);
                return;
            }
            self.out.extend_from_slice(&data);
            return;
        }
        if let Some(parent) = self.doc.parent(node)
            && let Some(local_name) = self.doc.local_name(parent)
            && elements::is_a(local_name, elements::TEXT_RAW)
        {
            self.out.extend_from_slice(&data);
            return;
        }
        let encoded = self.enc(&data, false);
        self.out.extend_from_slice(&encoded);
    }

    fn open_tag(&mut self, node: NodeId) {
        self.out.push(b'<');
        let name = self.name_of(node);
        self.out.extend_from_slice(&name);
        self.attrs(node);
        self.namespace_attrs(node);
        if self.output_mode == IM_IN_HTML || self.doc.has_child_nodes(node) {
            self.out.push(b'>');
        } else {
            self.out.extend_from_slice(b" />");
        }
    }

    fn close_tag(&mut self, node: NodeId) {
        if self.output_mode == IM_IN_HTML || self.doc.has_child_nodes(node) {
            self.out.extend_from_slice(b"</");
            let name = self.name_of(node);
            self.out.extend_from_slice(&name);
            self.out.push(b'>');
        }
    }

    fn attrs(&mut self, node: NodeId) {
        for attr in self.doc.attributes(node) {
            let value = self.enc(&attr.value, true);
            let mut name = self.doc.attr_node_name(attr);
            if self.output_mode == IM_IN_SVG {
                name = elements::normalize_svg_attribute(&name);
            } else if self.output_mode == IM_IN_MATHML {
                name = elements::normalize_mathml_attribute(&name);
            }
            self.out.push(b' ');
            self.out.extend_from_slice(&name);
            if !value.is_empty() || self.non_boolean_attribute(node, &attr.name) {
                self.out.extend_from_slice(b"=\"");
                self.out.extend_from_slice(&value);
                self.out.push(b'"');
            }
        }
    }

    /// `nonBooleanAttribute()`: the rules only apply to elements in the HTML namespace.
    fn non_boolean_attribute(&self, node: NodeId, local_name: &[u8]) -> bool {
        if self.doc.namespace_uri(node) != Some(NAMESPACE_HTML) {
            return false;
        }
        NON_BOOLEAN_ATTRIBUTES
            .iter()
            .any(|name| name.as_bytes() == local_name)
            || local_name.starts_with(b"data-")
    }

    fn namespace_attrs(&mut self, node: NodeId) {
        for (name, value) in self.doc.namespace_declarations(node) {
            if IMPLICIT_NAMESPACES.contains(&value.as_slice()) {
                continue;
            }
            self.out.push(b' ');
            self.out.extend_from_slice(&name);
            self.out.extend_from_slice(b"=\"");
            let encoded = self.enc(&value, true);
            self.out.extend_from_slice(&encoded);
            self.out.push(b'"');
        }
    }

    /// `enc()`: `Rules` encodes attributes with `htmlspecialchars()`, everything else is
    /// escaped like `OutputRules::escape()`.
    fn enc(&self, text: &[u8], attribute: bool) -> Vec<u8> {
        if attribute && self.typo3 {
            let mut warnings = Vec::new();
            return typo3_php::string::htmlspecialchars(
                text,
                typo3_php::string::ENT_HTML5
                    | typo3_php::string::ENT_SUBSTITUTE
                    | typo3_php::string::ENT_QUOTES,
                b"UTF-8",
                true,
                &mut typo3_php::Warnings(&mut warnings),
            );
        }
        escape(text, attribute)
    }

    fn is_raw_text(&self, node: Option<NodeId>) -> bool {
        node.and_then(|node| self.doc.local_name(node))
            .is_some_and(|name| elements::is_a(name, elements::TEXT_RAW))
    }

    fn is_void(&self, node: Option<NodeId>) -> bool {
        node.and_then(|node| self.doc.local_name(node))
            .is_some_and(|name| elements::is_a(name, elements::VOID_TAG))
    }

    fn shall_allow_insecure_raw_text(&self, node: Option<NodeId>) -> bool {
        let Some(behavior) = self.rules else {
            return false;
        };
        let Some(node) = node else {
            return false;
        };
        if !self.is_raw_text(Some(node)) {
            return false;
        }
        let mut ancestor = self.doc.parent(node);
        while let Some(current) = ancestor {
            if self.doc.local_name(current) == Some(b"noscript") {
                return false;
            }
            ancestor = self.doc.parent(current);
        }
        behavior
            .get_tag(&self.doc.node_name(node))
            .is_some_and(|tag| tag.shall_allow_insecure_raw_text())
    }
}

/// `OutputRules::escape()`.
fn escape(text: &[u8], attribute: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        let c = text[i];
        match c {
            b'"' if attribute => out.extend_from_slice(b"&quot;"),
            b'<' if !attribute => out.extend_from_slice(b"&lt;"),
            b'>' if !attribute => out.extend_from_slice(b"&gt;"),
            b'&' => out.extend_from_slice(b"&amp;"),
            0xc2 if text.get(i + 1) == Some(&0xa0) => {
                out.extend_from_slice(b"&nbsp;");
                i += 1;
            }
            _ => out.push(c),
        }
        i += 1;
    }
    out
}

/// `saveXML()` of a CDATA section: `]]>` in the data splits the section.
fn dump_cdata(data: &[u8]) -> Vec<u8> {
    if data.is_empty() {
        return b"<![CDATA[]]>".to_vec();
    }
    let mut out = Vec::new();
    let mut start = 0;
    let mut end = 0;
    while end < data.len() {
        if data[end] == b']' && data.get(end + 1) == Some(&b']') && data.get(end + 2) == Some(&b'>')
        {
            end += 2;
            out.extend_from_slice(b"<![CDATA[");
            out.extend_from_slice(&data[start..end]);
            out.extend_from_slice(b"]]>");
            start = end;
        }
        end += 1;
    }
    if start != end {
        out.extend_from_slice(b"<![CDATA[");
        out.extend_from_slice(&data[start..]);
        out.extend_from_slice(b"]]>");
    }
    out
}
