//! The parts of PHP's `ext/dom` on top of libxml2 that masterminds/html5 and the sanitizer use:
//! a document with nodes in an arena, element and attribute namespaces (`xmlNs` definitions,
//! `xmlSearchNs()`, `xmlSearchNsByHref()`, `xmlReconciliateNs()` and PHP's reconciliation on
//! insertion), and the namespace axis of XPath for the serializer.
//!
//! Strings are C strings in libxml2: everything stored is cut at the first NUL byte.

pub mod names;

/// Index of a node in its [`Document`].
pub type NodeId = usize;

/// Index of a namespace definition (`xmlNs`) in its [`Document`].
pub type NsId = usize;

/// The XML namespace the document holds (`xmlTreeEnsureXMLDecl()`, created eagerly here).
const XML_NS: NsId = 0;

pub const NAMESPACE_HTML: &[u8] = b"http://www.w3.org/1999/xhtml";
pub const NAMESPACE_MATHML: &[u8] = b"http://www.w3.org/1998/Math/MathML";
pub const NAMESPACE_SVG: &[u8] = b"http://www.w3.org/2000/svg";
pub const NAMESPACE_XLINK: &[u8] = b"http://www.w3.org/1999/xlink";
pub const NAMESPACE_XML: &[u8] = b"http://www.w3.org/XML/1998/namespace";
pub const NAMESPACE_XMLNS: &[u8] = b"http://www.w3.org/2000/xmlns/";

/// A `DOMException`: `INVALID_CHARACTER_ERR` (5) or `NAMESPACE_ERR` (14).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DomException {
    pub code: i64,
}

const INVALID_CHARACTER_ERR: DomException = DomException { code: 5 };
const NAMESPACE_ERR: DomException = DomException { code: 14 };

/// `XML_*_NODE` constants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeType {
    Element = 1,
    Text = 3,
    CData = 4,
    ProcessingInstruction = 7,
    Comment = 8,
    Document = 9,
    Fragment = 11,
}

#[derive(Debug, Clone)]
pub struct Namespace {
    pub prefix: Option<Vec<u8>>,
    pub href: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct Attr {
    pub ns: Option<NsId>,
    /// The local name.
    pub name: Vec<u8>,
    pub value: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct Element {
    /// The local name (for elements without namespace the full name, colons included).
    pub name: Vec<u8>,
    pub ns: Option<NsId>,
    /// The namespace declarations (`nsDef`), in order.
    pub ns_defs: Vec<NsId>,
    pub attrs: Vec<Attr>,
}

#[derive(Debug, Clone)]
pub enum NodeKind {
    Document,
    Fragment,
    Element(Element),
    Text(Vec<u8>),
    CData(Vec<u8>),
    Comment(Vec<u8>),
    ProcessingInstruction { target: Vec<u8>, data: Vec<u8> },
}

#[derive(Debug, Clone)]
struct Node {
    kind: NodeKind,
    parent: Option<NodeId>,
    first: Option<NodeId>,
    last: Option<NodeId>,
    prev: Option<NodeId>,
    next: Option<NodeId>,
}

/// A `DOMDocument` with all nodes ever created for it.
#[derive(Debug, Clone)]
pub struct Document {
    nodes: Vec<Node>,
    namespaces: Vec<Namespace>,
    /// `doc->oldNs`: the XML namespace first, then definitions removed from elements.
    old_ns: Vec<NsId>,
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

/// libxml2 strings end at the first NUL byte.
fn c_string(bytes: &[u8]) -> Vec<u8> {
    let end = bytes.iter().position(|&c| c == 0).unwrap_or(bytes.len());
    bytes[..end].to_vec()
}

/// `xmlSplitQName2()`: prefix and local name of a qualified name with a colon (not leading).
fn split_qname2(name: &[u8]) -> Option<(&[u8], &[u8])> {
    if name.first() == Some(&b':') {
        return None;
    }
    let colon = name.iter().position(|&c| c == b':')?;
    Some((&name[..colon], &name[colon + 1..]))
}

/// `xmlSplitQName3()`: like [`split_qname2`], but neither part may be empty.
fn split_qname3(name: &[u8]) -> Option<(&[u8], &[u8])> {
    if name.first() == Some(&b':') {
        return None;
    }
    let colon = name.iter().position(|&c| c == b':')?;
    if colon + 1 >= name.len() {
        return None;
    }
    Some((&name[..colon], &name[colon + 1..]))
}

impl Document {
    /// `DOMImplementation::createDocument(null, '', $doctype)`; node 0 is the document.
    pub fn new() -> Self {
        Self {
            nodes: vec![Node {
                kind: NodeKind::Document,
                parent: None,
                first: None,
                last: None,
                prev: None,
                next: None,
            }],
            namespaces: vec![Namespace {
                prefix: Some(b"xml".to_vec()),
                href: NAMESPACE_XML.to_vec(),
            }],
            old_ns: vec![XML_NS],
        }
    }

    pub fn document_node(&self) -> NodeId {
        0
    }

    fn add(&mut self, kind: NodeKind) -> NodeId {
        self.nodes.push(Node {
            kind,
            parent: None,
            first: None,
            last: None,
            prev: None,
            next: None,
        });
        self.nodes.len() - 1
    }

    // ---- node creation -------------------------------------------------------------------

    pub fn create_fragment(&mut self) -> NodeId {
        self.add(NodeKind::Fragment)
    }

    /// `createElement($name)`.
    pub fn create_element(&mut self, name: &[u8]) -> Result<NodeId, DomException> {
        if !names::is_valid_name(name) {
            return Err(INVALID_CHARACTER_ERR);
        }
        Ok(self.add(NodeKind::Element(Element {
            name: c_string(name),
            ns: None,
            ns_defs: Vec::new(),
            attrs: Vec::new(),
        })))
    }

    /// `createElementNS($uri, $qualifiedName)` with a non-empty URI.
    pub fn create_element_ns(&mut self, uri: &[u8], qname: &[u8]) -> Result<NodeId, DomException> {
        let (prefix, local) = check_qname(qname, !uri.is_empty())?;
        if !names::is_valid_name(&local) {
            return Err(INVALID_CHARACTER_ERR);
        }
        let node = self.add(NodeKind::Element(Element {
            name: local,
            ns: None,
            ns_defs: Vec::new(),
            attrs: Vec::new(),
        }));
        let ns = match self.search_ns_by_href(node, uri) {
            Some(ns) => ns,
            None => self.get_ns(node, uri, prefix.as_deref())?,
        };
        self.element_mut(node).ns = Some(ns);
        Ok(node)
    }

    /// `createTextNode($data)`.
    pub fn create_text(&mut self, data: &[u8]) -> NodeId {
        self.add(NodeKind::Text(c_string(data)))
    }

    /// `createComment($data)`.
    pub fn create_comment(&mut self, data: &[u8]) -> NodeId {
        self.add(NodeKind::Comment(c_string(data)))
    }

    /// `createCDATASection($data)`.
    pub fn create_cdata(&mut self, data: &[u8]) -> NodeId {
        self.add(NodeKind::CData(c_string(data)))
    }

    /// `createProcessingInstruction($target, $data)`.
    pub fn create_processing_instruction(
        &mut self,
        target: &[u8],
        data: &[u8],
    ) -> Result<NodeId, DomException> {
        if !names::is_valid_name(target) {
            return Err(INVALID_CHARACTER_ERR);
        }
        Ok(self.add(NodeKind::ProcessingInstruction {
            target: c_string(target),
            data: c_string(data),
        }))
    }

    // ---- accessors -----------------------------------------------------------------------

    pub fn kind(&self, node: NodeId) -> &NodeKind {
        &self.nodes[node].kind
    }

    pub fn node_type(&self, node: NodeId) -> NodeType {
        match &self.nodes[node].kind {
            NodeKind::Document => NodeType::Document,
            NodeKind::Fragment => NodeType::Fragment,
            NodeKind::Element(_) => NodeType::Element,
            NodeKind::Text(_) => NodeType::Text,
            NodeKind::CData(_) => NodeType::CData,
            NodeKind::Comment(_) => NodeType::Comment,
            NodeKind::ProcessingInstruction { .. } => NodeType::ProcessingInstruction,
        }
    }

    pub fn is_element(&self, node: NodeId) -> bool {
        matches!(self.nodes[node].kind, NodeKind::Element(_))
    }

    pub fn element(&self, node: NodeId) -> Option<&Element> {
        match &self.nodes[node].kind {
            NodeKind::Element(element) => Some(element),
            _ => None,
        }
    }

    fn element_mut(&mut self, node: NodeId) -> &mut Element {
        match &mut self.nodes[node].kind {
            NodeKind::Element(element) => element,
            _ => panic!("node {node} is not an element"),
        }
    }

    pub fn namespace(&self, ns: NsId) -> &Namespace {
        &self.namespaces[ns]
    }

    /// `$node->nodeName`.
    pub fn node_name(&self, node: NodeId) -> Vec<u8> {
        match &self.nodes[node].kind {
            NodeKind::Document => b"#document".to_vec(),
            NodeKind::Fragment => b"#document-fragment".to_vec(),
            NodeKind::Element(_) => self.tag_name(node),
            NodeKind::Text(_) => b"#text".to_vec(),
            NodeKind::CData(_) => b"#cdata-section".to_vec(),
            NodeKind::Comment(_) => b"#comment".to_vec(),
            NodeKind::ProcessingInstruction { target, .. } => target.clone(),
        }
    }

    /// `$element->tagName`: the prefix of the namespace, a colon and the local name.
    pub fn tag_name(&self, node: NodeId) -> Vec<u8> {
        let element = self.element(node).expect("an element");
        self.qualified(element.ns, &element.name)
    }

    fn qualified(&self, ns: Option<NsId>, name: &[u8]) -> Vec<u8> {
        match ns.and_then(|ns| self.namespaces[ns].prefix.as_ref()) {
            Some(prefix) => {
                let mut qualified = prefix.clone();
                qualified.push(b':');
                qualified.extend_from_slice(name);
                qualified
            }
            None => name.to_vec(),
        }
    }

    /// `$element->localName`.
    pub fn local_name(&self, node: NodeId) -> Option<&[u8]> {
        self.element(node).map(|element| element.name.as_slice())
    }

    /// `$node->namespaceURI` of an element.
    pub fn namespace_uri(&self, node: NodeId) -> Option<&[u8]> {
        self.element(node)
            .and_then(|element| element.ns)
            .map(|ns| self.namespaces[ns].href.as_slice())
    }

    /// The `data` of a text, CDATA or comment node, the data of a processing instruction.
    pub fn data(&self, node: NodeId) -> &[u8] {
        match &self.nodes[node].kind {
            NodeKind::Text(data) | NodeKind::CData(data) | NodeKind::Comment(data) => data,
            NodeKind::ProcessingInstruction { data, .. } => data,
            _ => &[],
        }
    }

    pub fn set_data(&mut self, node: NodeId, value: &[u8]) {
        let value = c_string(value);
        match &mut self.nodes[node].kind {
            NodeKind::Text(data) | NodeKind::CData(data) | NodeKind::Comment(data) => {
                *data = value;
            }
            NodeKind::ProcessingInstruction { data, .. } => *data = value,
            _ => {}
        }
    }

    /// `$node->textContent` (`xmlNodeGetContent()`): the data of character nodes, the text
    /// and CDATA descendants of elements and fragments.
    pub fn text_content(&self, node: NodeId) -> Vec<u8> {
        match &self.nodes[node].kind {
            NodeKind::Element(_) | NodeKind::Fragment | NodeKind::Document => {
                let mut out = Vec::new();
                self.collect_text(node, &mut out);
                out
            }
            _ => self.data(node).to_vec(),
        }
    }

    fn collect_text(&self, node: NodeId, out: &mut Vec<u8>) {
        crate::with_stack(|| self.collect_text_unguarded(node, out));
    }

    fn collect_text_unguarded(&self, node: NodeId, out: &mut Vec<u8>) {
        for child in self.children(node) {
            match &self.nodes[child].kind {
                NodeKind::Text(data) | NodeKind::CData(data) => out.extend_from_slice(data),
                NodeKind::Element(_) => self.collect_text(child, out),
                _ => {}
            }
        }
    }

    pub fn parent(&self, node: NodeId) -> Option<NodeId> {
        self.nodes[node].parent
    }

    pub fn first_child(&self, node: NodeId) -> Option<NodeId> {
        self.nodes[node].first
    }

    pub fn last_child(&self, node: NodeId) -> Option<NodeId> {
        self.nodes[node].last
    }

    pub fn previous_sibling(&self, node: NodeId) -> Option<NodeId> {
        self.nodes[node].prev
    }

    pub fn next_sibling(&self, node: NodeId) -> Option<NodeId> {
        self.nodes[node].next
    }

    pub fn has_child_nodes(&self, node: NodeId) -> bool {
        self.nodes[node].first.is_some()
    }

    /// The children in order (a snapshot).
    pub fn children(&self, node: NodeId) -> Vec<NodeId> {
        let mut children = Vec::new();
        let mut child = self.nodes[node].first;
        while let Some(current) = child {
            children.push(current);
            child = self.nodes[current].next;
        }
        children
    }

    pub fn child_count(&self, node: NodeId) -> usize {
        let mut count = 0;
        let mut child = self.nodes[node].first;
        while let Some(current) = child {
            count += 1;
            child = self.nodes[current].next;
        }
        count
    }

    // ---- attributes ----------------------------------------------------------------------

    pub fn attributes(&self, node: NodeId) -> &[Attr] {
        self.element(node)
            .map_or(&[], |element| element.attrs.as_slice())
    }

    /// `$attr->nodeName`: prefix and local name.
    pub fn attr_node_name(&self, attr: &Attr) -> Vec<u8> {
        self.qualified(attr.ns, &attr.name)
    }

    pub fn attr_namespace_uri(&self, attr: &Attr) -> Option<&[u8]> {
        attr.ns.map(|ns| self.namespaces[ns].href.as_slice())
    }

    /// `xmlHasNsProp($node, $name, $href)`: the attribute with the local name in the
    /// namespace, or without namespace if `href` is `None`.
    fn has_ns_prop(&self, node: NodeId, name: &[u8], href: Option<&[u8]>) -> Option<usize> {
        let element = self.element(node)?;
        element.attrs.iter().position(|attr| {
            attr.name == name
                && match (href, attr.ns) {
                    (None, None) => true,
                    (Some(href), Some(ns)) => self.namespaces[ns].href == href,
                    _ => false,
                }
        })
    }

    /// `xmlSetNsProp()`: replaces the value of an existing attribute or appends one.
    fn set_ns_prop(&mut self, node: NodeId, ns: Option<NsId>, name: &[u8], value: &[u8]) {
        let href = ns.map(|ns| self.namespaces[ns].href.clone());
        let value = c_string(value);
        match self.has_ns_prop(node, name, href.as_deref()) {
            Some(index) => {
                let attr = &mut self.element_mut(node).attrs[index];
                attr.ns = ns;
                attr.value = value;
            }
            None => self.element_mut(node).attrs.push(Attr {
                ns,
                name: c_string(name),
                value,
            }),
        }
    }

    /// `xmlSetProp()`: a prefix declared in scope puts the attribute into its namespace.
    fn set_prop(&mut self, node: NodeId, name: &[u8], value: &[u8]) {
        if let Some((prefix, local)) = split_qname3(name)
            && let Some(ns) = self.search_ns(node, Some(prefix))
        {
            let local = local.to_vec();
            self.set_ns_prop(node, Some(ns), &local, value);
            return;
        }
        self.set_ns_prop(node, None, name, value);
    }

    /// `dom_get_dom1_attribute()`: an attribute or namespace declaration for a DOM level 1
    /// name.
    fn dom1_attribute(&self, node: NodeId, name: &[u8]) -> Option<Dom1Attribute> {
        let element = self.element(node)?;
        if let Some((prefix, local)) = split_qname3(name) {
            if prefix == b"xmlns" {
                return element
                    .ns_defs
                    .iter()
                    .find(|ns| self.namespaces[**ns].prefix.as_deref() == Some(local))
                    .map(|ns| Dom1Attribute::Namespace(*ns));
            }
            if let Some(ns) = self.search_ns(node, Some(prefix)) {
                let href = self.namespaces[ns].href.clone();
                return self
                    .has_ns_prop(node, local, Some(&href))
                    .map(Dom1Attribute::Attribute);
            }
        } else if name == b"xmlns" {
            return element
                .ns_defs
                .iter()
                .find(|ns| self.namespaces[**ns].prefix.is_none())
                .map(|ns| Dom1Attribute::Namespace(*ns));
        }
        self.has_ns_prop(node, name, None)
            .map(Dom1Attribute::Attribute)
    }

    /// `setAttribute($name, $value)`.
    pub fn set_attribute(
        &mut self,
        node: NodeId,
        name: &[u8],
        value: &[u8],
    ) -> Result<(), DomException> {
        if !names::is_valid_name(name) {
            return Err(INVALID_CHARACTER_ERR);
        }
        if let Some(Dom1Attribute::Namespace(_)) = self.dom1_attribute(node, name) {
            return Ok(());
        }
        if name == b"xmlns" {
            self.new_ns(node, Some(value), None);
        } else {
            self.set_prop(node, name, value);
        }
        Ok(())
    }

    /// `setAttributeNS($uri, $qualifiedName, $value)`.
    pub fn set_attribute_ns(
        &mut self,
        node: NodeId,
        uri: &[u8],
        qname: &[u8],
        value: &[u8],
    ) -> Result<(), DomException> {
        let (prefix, local) = check_qname(qname, !uri.is_empty())?;
        if uri.is_empty() {
            if !names::is_valid_name(&local) {
                return Err(INVALID_CHARACTER_ERR);
            }
            self.set_prop(node, &local, value);
            return Ok(());
        }
        let is_xmlns = (prefix.as_deref() == Some(b"xmlns")
            || (prefix.is_none() && local == b"xmlns"))
            && uri == NAMESPACE_XMLNS;
        let mut ns = if is_xmlns {
            let wanted = if prefix.is_none() {
                None
            } else {
                Some(local.as_slice())
            };
            self.element(node).and_then(|element| {
                element.ns_defs.iter().copied().find(|ns| match wanted {
                    None => self.namespaces[*ns].prefix.is_none(),
                    Some(wanted) => self.namespaces[*ns].prefix.as_deref() == Some(wanted),
                })
            })
        } else {
            let mut found = self.search_ns_by_href(node, uri);
            if let Some(ns) = found
                && self.namespaces[ns].prefix.is_none()
            {
                let following = self.following_definitions(node, ns);
                found = match following.iter().copied().find(|candidate| {
                    self.namespaces[*candidate].prefix.is_some()
                        && self.namespaces[*candidate].href == uri
                }) {
                    Some(prefixed) => Some(prefixed),
                    None => self.resolve_prefix_conflict(node, uri),
                };
            }
            found
        };
        match ns {
            None => {
                if is_xmlns {
                    let declared = if prefix.is_none() {
                        None
                    } else {
                        Some(local.as_slice())
                    };
                    self.new_ns(node, Some(value), declared);
                } else {
                    ns = Some(self.get_ns(node, uri, prefix.as_deref())?);
                }
                self.reconciliate_ns(node);
            }
            Some(existing) => {
                if is_xmlns {
                    self.namespaces[existing].href = c_string(value);
                }
            }
        }
        if !is_xmlns {
            self.set_ns_prop(node, ns, &local, value);
        }
        Ok(())
    }

    /// The definitions after `ns` in the `nsDef` list of `node` or an ancestor holding it
    /// (`ns->next`).
    fn following_definitions(&self, node: NodeId, ns: NsId) -> Vec<NsId> {
        let mut current = Some(node);
        while let Some(node) = current {
            if let Some(element) = self.element(node)
                && let Some(index) = element
                    .ns_defs
                    .iter()
                    .position(|candidate| *candidate == ns)
            {
                return element.ns_defs[index + 1..].to_vec();
            }
            current = self.nodes[node].parent;
        }
        Vec::new()
    }

    /// `removeAttribute($name)`.
    pub fn remove_attribute(&mut self, node: NodeId, name: &[u8]) -> bool {
        match self.dom1_attribute(node, name) {
            Some(Dom1Attribute::Attribute(index)) => {
                self.element_mut(node).attrs.remove(index);
                true
            }
            Some(Dom1Attribute::Namespace(ns)) => {
                self.element_mut(node)
                    .ns_defs
                    .retain(|candidate| *candidate != ns);
                self.reconciliate_ns(node);
                true
            }
            None => false,
        }
    }

    /// `hasAttribute($name)`.
    pub fn has_attribute(&self, node: NodeId, name: &[u8]) -> bool {
        self.dom1_attribute(node, name).is_some()
    }

    // ---- namespaces ----------------------------------------------------------------------

    /// `xmlNewNs($node, $href, $prefix)`: `None` for the predefined `xml` prefix and for a
    /// prefix the node declares already.
    fn new_ns(&mut self, node: NodeId, href: Option<&[u8]>, prefix: Option<&[u8]>) -> Option<NsId> {
        if prefix == Some(b"xml") && href == Some(NAMESPACE_XML) {
            return None;
        }
        let defs = &self.element(node)?.ns_defs;
        if defs
            .iter()
            .any(|ns| self.namespaces[*ns].prefix.as_deref() == prefix)
        {
            return None;
        }
        let ns = self.namespaces.len();
        self.namespaces.push(Namespace {
            prefix: prefix.map(c_string),
            href: href.map(c_string).unwrap_or_default(),
        });
        self.element_mut(node).ns_defs.push(ns);
        Some(ns)
    }

    /// `dom_get_ns()`: a new declaration on the node, `NAMESPACE_ERR` for reserved prefixes.
    fn get_ns(
        &mut self,
        node: NodeId,
        uri: &[u8],
        prefix: Option<&[u8]>,
    ) -> Result<NsId, DomException> {
        let reserved = match prefix {
            Some(b"xml") => uri != NAMESPACE_XML,
            Some(b"xmlns") => uri != NAMESPACE_XMLNS,
            Some(_) => uri == NAMESPACE_XMLNS,
            None => false,
        };
        if reserved {
            return Err(NAMESPACE_ERR);
        }
        match self.new_ns(node, Some(uri), prefix) {
            Some(ns) => Ok(ns),
            None => self.resolve_prefix_conflict(node, uri).ok_or(NAMESPACE_ERR),
        }
    }

    /// `dom_get_ns_resolve_prefix_conflict()`: a declaration with the prefix `default`,
    /// `default1`, … that is not in use.
    fn resolve_prefix_conflict(&mut self, node: NodeId, uri: &[u8]) -> Option<NsId> {
        let mut prefix = b"default".to_vec();
        let mut counter = 1;
        while self.search_ns(node, Some(&prefix)).is_some() {
            if counter > 1000 {
                return None;
            }
            prefix = format!("default{counter}").into_bytes();
            counter += 1;
        }
        self.new_ns(node, Some(uri), Some(&prefix))
    }

    /// `xmlSearchNs($doc, $node, $prefix)`.
    pub fn search_ns(&self, node: NodeId, prefix: Option<&[u8]>) -> Option<NsId> {
        if prefix == Some(b"xml") {
            return Some(XML_NS);
        }
        let orig = node;
        let mut current = Some(node);
        while let Some(node) = current {
            if let NodeKind::Element(element) = &self.nodes[node].kind {
                for ns in &element.ns_defs {
                    if self.namespaces[*ns].prefix.as_deref() == prefix {
                        return Some(*ns);
                    }
                }
                if orig != node
                    && let Some(ns) = element.ns
                    && self.namespaces[ns].prefix.as_deref() == prefix
                {
                    return Some(ns);
                }
            }
            current = self.nodes[node].parent;
        }
        None
    }

    /// `xmlNsInScope()`: whether no element between `node` and `ancestor` redeclares
    /// `prefix`.
    fn ns_in_scope(&self, node: NodeId, ancestor: NodeId, prefix: Option<&[u8]>) -> bool {
        let mut current = Some(node);
        while let Some(node) = current {
            if node == ancestor {
                return true;
            }
            if let NodeKind::Element(element) = &self.nodes[node].kind
                && element
                    .ns_defs
                    .iter()
                    .any(|ns| self.namespaces[*ns].prefix.as_deref() == prefix)
            {
                return false;
            }
            current = self.nodes[node].parent;
        }
        false
    }

    /// `xmlSearchNsByHref($doc, $node, $href)` for elements.
    pub fn search_ns_by_href(&self, node: NodeId, href: &[u8]) -> Option<NsId> {
        if href == NAMESPACE_XML {
            return Some(XML_NS);
        }
        let orig = node;
        let mut current = Some(node);
        while let Some(node) = current {
            if let NodeKind::Element(element) = &self.nodes[node].kind {
                for ns in &element.ns_defs {
                    let definition = &self.namespaces[*ns];
                    if definition.href == href
                        && self.ns_in_scope(orig, node, definition.prefix.as_deref())
                    {
                        return Some(*ns);
                    }
                }
                if orig != node
                    && let Some(ns) = element.ns
                {
                    let definition = &self.namespaces[ns];
                    if definition.href == href
                        && self.ns_in_scope(orig, node, definition.prefix.as_deref())
                    {
                        return Some(ns);
                    }
                }
            }
            current = self.nodes[node].parent;
        }
        None
    }

    /// `xmlNewReconciledNs()`: a definition of the namespace in scope of `tree`, declared on
    /// `tree` with a free prefix if needed.
    fn new_reconciled_ns(&mut self, tree: NodeId, ns: NsId) -> Option<NsId> {
        let href = self.namespaces[ns].href.clone();
        if let Some(found) = self.search_ns_by_href(tree, &href) {
            return Some(found);
        }
        let base = match &self.namespaces[ns].prefix {
            None => b"default".to_vec(),
            Some(prefix) => prefix[..prefix.len().min(20)].to_vec(),
        };
        let mut prefix = base.clone();
        let mut counter = 1;
        while self.search_ns(tree, Some(&prefix)).is_some() {
            if counter > 1000 {
                return None;
            }
            prefix = base.clone();
            prefix.extend_from_slice(counter.to_string().as_bytes());
            counter += 1;
        }
        self.new_ns(tree, Some(&href), Some(&prefix))
    }

    /// `xmlReconciliateNs($doc, $tree)`: every namespace used in the subtree is replaced by a
    /// definition in scope of `tree`.
    fn reconciliate_ns(&mut self, tree: NodeId) {
        if !self.is_element(tree) {
            return;
        }
        let mut cache: Vec<(NsId, NsId)> = Vec::new();
        let mut stack = vec![tree];
        while let Some(node) = stack.pop() {
            let used: Option<(Option<NsId>, Vec<Option<NsId>>)> =
                self.element(node).map(|element| {
                    (
                        element.ns,
                        element.attrs.iter().map(|attr| attr.ns).collect(),
                    )
                });
            if let Some((element_ns, attr_ns)) = used {
                if let Some(ns) = element_ns
                    && let Some(new) = self.reconciled(tree, ns, &mut cache)
                {
                    self.element_mut(node).ns = Some(new);
                }
                for (index, ns) in attr_ns.into_iter().enumerate() {
                    if let Some(ns) = ns
                        && let Some(new) = self.reconciled(tree, ns, &mut cache)
                    {
                        self.element_mut(node).attrs[index].ns = Some(new);
                    }
                }
            }
            let mut children = self.children(node);
            children.reverse();
            stack.extend(children);
        }
    }

    fn reconciled(
        &mut self,
        tree: NodeId,
        ns: NsId,
        cache: &mut Vec<(NsId, NsId)>,
    ) -> Option<NsId> {
        if let Some((_, new)) = cache.iter().find(|(old, _)| *old == ns) {
            return Some(*new);
        }
        let new = self.new_reconciled_ns(tree, ns)?;
        cache.push((ns, new));
        Some(new)
    }

    /// `dom_reconcile_ns()` after inserting `node`: declarations the new parent has in scope
    /// already are dropped, then the namespaces are reconciled.
    fn reconcile_inserted(&mut self, node: NodeId) {
        if !self.is_element(node) {
            return;
        }
        if let Some(parent) = self.nodes[node].parent {
            self.drop_redundant_ns(node, parent);
        }
        self.reconciliate_ns(node);
    }

    /// `dom_reconcile_ns_internal()`.
    fn drop_redundant_ns(&mut self, node: NodeId, search_parent: NodeId) {
        let defs = self
            .element(node)
            .map(|e| e.ns_defs.clone())
            .unwrap_or_default();
        for ns in defs {
            let href = self.namespaces[ns].href.clone();
            let prefix = self.namespaces[ns].prefix.clone();
            if let Some(found) = self.search_ns_by_href(search_parent, &href)
                && (prefix.is_none() || self.namespaces[found].prefix == prefix)
            {
                self.element_mut(node)
                    .ns_defs
                    .retain(|candidate| *candidate != ns);
                self.old_ns.push(ns);
            }
        }
    }

    /// The namespace axis of XPath (`xmlXPathNextNamespace()`): the XML namespace, then the
    /// definitions in scope (`xmlGetNsList()`, innermost first) in reverse order.
    fn namespace_axis(&self, node: NodeId) -> Vec<NsId> {
        if !self.is_element(node) {
            return Vec::new();
        }
        let mut list: Vec<NsId> = Vec::new();
        let mut current = Some(node);
        while let Some(node) = current {
            if let NodeKind::Element(element) = &self.nodes[node].kind {
                for ns in &element.ns_defs {
                    let prefix = &self.namespaces[*ns].prefix;
                    if !list
                        .iter()
                        .any(|seen| self.namespaces[*seen].prefix == *prefix)
                    {
                        list.push(*ns);
                    }
                }
            }
            current = self.nodes[node].parent;
        }
        // xmlXPathNodeSetAddNs() drops namespace nodes with a prefix already in the set
        let mut axis = vec![XML_NS];
        axis.extend(
            list.into_iter()
                .rev()
                .filter(|ns| self.namespaces[*ns].prefix.as_deref() != Some(b"xml")),
        );
        axis
    }

    /// `$xpath->query('namespace::*[not(.=../../namespace::*)]', $element)`: the namespaces in
    /// scope whose URI the parent element has none of, as (`nodeName`, `nodeValue`).
    pub fn namespace_declarations(&self, node: NodeId) -> Vec<(Vec<u8>, Vec<u8>)> {
        if self.namespaces.len() == 1 {
            // Only the XML namespace exists: it is in scope of every element
            let parent_is_element = self.nodes[node]
                .parent
                .is_some_and(|parent| self.is_element(parent));
            if !self.is_element(node) || parent_is_element {
                return Vec::new();
            }
            return vec![(b"xmlns:xml".to_vec(), NAMESPACE_XML.to_vec())];
        }
        let parent_hrefs: Vec<Vec<u8>> = match self.nodes[node].parent {
            Some(parent) => self
                .namespace_axis(parent)
                .into_iter()
                .map(|ns| self.namespaces[ns].href.clone())
                .collect(),
            None => Vec::new(),
        };
        self.namespace_axis(node)
            .into_iter()
            .filter(|ns| !parent_hrefs.contains(&self.namespaces[*ns].href))
            .map(|ns| {
                let definition = &self.namespaces[ns];
                let mut name = b"xmlns".to_vec();
                if let Some(prefix) = &definition.prefix {
                    name.push(b':');
                    name.extend_from_slice(prefix);
                }
                (name, definition.href.clone())
            })
            .collect()
    }

    // ---- tree manipulation ---------------------------------------------------------------

    fn unlink(&mut self, node: NodeId) {
        let Node {
            parent, prev, next, ..
        } = self.nodes[node].clone();
        if let Some(parent) = parent {
            if self.nodes[parent].first == Some(node) {
                self.nodes[parent].first = next;
            }
            if self.nodes[parent].last == Some(node) {
                self.nodes[parent].last = prev;
            }
        }
        if let Some(prev) = prev {
            self.nodes[prev].next = next;
        }
        if let Some(next) = next {
            self.nodes[next].prev = prev;
        }
        let entry = &mut self.nodes[node];
        entry.parent = None;
        entry.prev = None;
        entry.next = None;
    }

    fn link_before(&mut self, parent: NodeId, node: NodeId, reference: Option<NodeId>) {
        let prev = match reference {
            Some(reference) => self.nodes[reference].prev,
            None => self.nodes[parent].last,
        };
        self.nodes[node].parent = Some(parent);
        self.nodes[node].prev = prev;
        self.nodes[node].next = reference;
        match prev {
            Some(prev) => self.nodes[prev].next = Some(node),
            None => self.nodes[parent].first = Some(node),
        }
        match reference {
            Some(reference) => self.nodes[reference].prev = Some(node),
            None => self.nodes[parent].last = Some(node),
        }
    }

    /// Inserts `node` (or the children of a fragment) before `reference` or at the end.
    fn insert(&mut self, parent: NodeId, node: NodeId, reference: Option<NodeId>) {
        if matches!(self.nodes[node].kind, NodeKind::Fragment) {
            let children = self.children(node);
            for child in &children {
                self.unlink(*child);
                self.link_before(parent, *child, reference);
            }
            for child in &children {
                if self.is_element(*child) {
                    self.drop_redundant_ns_deep(*child, parent);
                }
            }
            for child in children {
                self.reconciliate_ns(child);
            }
            return;
        }
        if self.nodes[node].parent.is_some() {
            self.unlink(node);
        }
        self.link_before(parent, node, reference);
        self.reconcile_inserted(node);
    }

    /// `dom_reconcile_ns_list_internal()` for one inserted node and its descendants.
    fn drop_redundant_ns_deep(&mut self, node: NodeId, search_parent: NodeId) {
        crate::with_stack(|| self.drop_redundant_ns_deep_unguarded(node, search_parent));
    }

    fn drop_redundant_ns_deep_unguarded(&mut self, node: NodeId, search_parent: NodeId) {
        self.drop_redundant_ns(node, search_parent);
        for child in self.children(node) {
            if self.is_element(child) {
                self.drop_redundant_ns_deep(child, search_parent);
            }
        }
    }

    /// `appendChild($node)`; text nodes are not merged.
    pub fn append_child(&mut self, parent: NodeId, node: NodeId) {
        self.insert(parent, node, None);
    }

    /// `insertBefore($node, $reference)`.
    pub fn insert_before(&mut self, parent: NodeId, node: NodeId, reference: Option<NodeId>) {
        self.insert(parent, node, reference);
    }

    /// `removeChild($node)`.
    pub fn remove_child(&mut self, node: NodeId) {
        self.unlink(node);
    }

    /// `replaceChild($new, $old)`.
    pub fn replace_child(&mut self, new: NodeId, old: NodeId) {
        let Some(parent) = self.nodes[old].parent else {
            return;
        };
        if new == old {
            return;
        }
        let reference = self.nodes[old].next;
        self.unlink(old);
        if self.nodes[new].parent.is_some() {
            self.unlink(new);
        }
        self.insert(parent, new, reference);
    }

    /// `importNode($node, true)` within the same document: a deep copy.
    pub fn clone_node(&mut self, node: NodeId) -> NodeId {
        crate::with_stack(|| self.clone_node_unguarded(node))
    }

    fn clone_node_unguarded(&mut self, node: NodeId) -> NodeId {
        let kind = self.nodes[node].kind.clone();
        let copy = self.add(kind);
        for child in self.children(node) {
            let child_copy = self.clone_node(child);
            self.link_before(copy, child_copy, None);
        }
        copy
    }
}

enum Dom1Attribute {
    Attribute(usize),
    Namespace(NsId),
}

/// `dom_check_qname()`: prefix and local name, `NAMESPACE_ERR` for invalid qualified names
/// and prefixes without URI.
fn check_qname(qname: &[u8], has_uri: bool) -> Result<(Option<Vec<u8>>, Vec<u8>), DomException> {
    if qname.is_empty() {
        return Err(NAMESPACE_ERR);
    }
    let (prefix, local) = match split_qname2(qname) {
        Some((prefix, local)) => (Some(prefix.to_vec()), local.to_vec()),
        None => {
            if !has_uri {
                return Ok((None, qname.to_vec()));
            }
            (None, qname.to_vec())
        }
    };
    if !names::is_valid_qname(qname) {
        return Err(NAMESPACE_ERR);
    }
    if prefix.is_some() && !has_uri {
        return Err(NAMESPACE_ERR);
    }
    Ok((prefix, local))
}
