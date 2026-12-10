//! The part of libxml2 that `simplexml_load_string($xml, SimpleXMLElement::class,
//! LIBXML_NOWARNING)` uses on XLIFF files: well-formedness errors (fatal ones make PHP return
//! `false`, namespace errors do not), namespaces, character and predefined entity references,
//! CDATA, line-end and attribute value normalization, UTF-8 and ISO-8859-1 input.
//!
//! Comments and processing instructions are checked and dropped, as SimpleXML never returns
//! them. A document type declaration with an internal subset is not supported.

/// Why a document could not be parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XmlError {
    /// A fatal libxml2 error: PHP returns `false`.
    Fatal(String),
    /// Input the port does not handle (an internal DTD subset, other encodings).
    Unsupported(String),
}

/// A namespace binding, `xmlNs`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Namespace {
    pub prefix: Option<String>,
    pub uri: String,
}

#[derive(Debug, Clone)]
pub struct Attribute {
    /// The local name, or the full qualified name when its prefix is undefined.
    pub name: String,
    pub namespace: Option<Namespace>,
    pub value: String,
}

#[derive(Debug, Clone)]
pub enum Node {
    Element(Element),
    /// Character data and CDATA sections.
    Text(String),
}

#[derive(Debug, Clone)]
pub struct Element {
    /// The local name, or the full qualified name when its prefix is undefined.
    pub name: String,
    pub namespace: Option<Namespace>,
    /// `nsDef`: the namespaces declared on this element, in document order.
    pub namespace_declarations: Vec<Namespace>,
    pub attributes: Vec<Attribute>,
    pub children: Vec<Node>,
}

const XML_NAMESPACE: &str = "http://www.w3.org/XML/1998/namespace";
const MAX_DEPTH: usize = 256;

impl Element {
    /// SimpleXML's namespace filter without a namespace argument: no namespace or the default one.
    fn matches_default_namespace(&self) -> bool {
        self.namespace.as_ref().is_none_or(|ns| ns.prefix.is_none())
    }

    /// `$element->children()`.
    pub fn children(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|node| match node {
            Node::Element(element) if element.matches_default_namespace() => Some(element),
            _ => None,
        })
    }

    /// `$element->name`: the first child element of that name.
    pub fn child(&self, name: &str) -> Option<&Element> {
        self.children().find(|element| element.name == name)
    }

    /// `$element['name']`: an attribute without namespace.
    pub fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|attribute| attribute.namespace.is_none() && attribute.name == name)
            .map(|attribute| attribute.value.as_str())
    }

    /// `$element->attributes($prefix, true)[$name]`.
    pub fn prefixed_attribute(&self, prefix: &str, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|attribute| {
                attribute.name == name
                    && attribute
                        .namespace
                        .as_ref()
                        .is_some_and(|ns| ns.prefix.as_deref() == Some(prefix))
            })
            .map(|attribute| attribute.value.as_str())
    }

    /// `(string)$element`: the text and CDATA of the direct children only.
    pub fn text(&self) -> String {
        let mut text = String::new();
        for node in &self.children {
            if let Node::Text(content) = node {
                text.push_str(content);
            }
        }
        text
    }

    /// The descendant elements (without this one) in document order.
    pub fn descendants(&self) -> Vec<&Element> {
        let mut found = Vec::new();
        fn walk<'a>(element: &'a Element, found: &mut Vec<&'a Element>) {
            for node in &element.children {
                if let Node::Element(child) = node {
                    found.push(child);
                    walk(child, found);
                }
            }
        }
        walk(self, &mut found);
        found
    }

    /// The descendants in the namespace `uri` named `name`, as XPath `.//ns:name` finds them.
    pub fn descendants_named(&self, uri: &str, name: &str) -> Vec<&Element> {
        self.descendants()
            .into_iter()
            .filter(|element| {
                element.name == name && element.namespace.as_ref().is_some_and(|ns| ns.uri == uri)
            })
            .collect()
    }

    /// `getNamespaces(true)`: the namespaces used by elements and attributes, keyed by prefix,
    /// the first use of a prefix wins.
    pub fn used_namespaces(&self) -> Vec<Namespace> {
        let mut found: Vec<Namespace> = Vec::new();
        fn add(found: &mut Vec<Namespace>, ns: &Option<Namespace>) {
            if let Some(ns) = ns
                && !found.iter().any(|known| known.prefix == ns.prefix)
            {
                found.push(ns.clone());
            }
        }
        fn walk(element: &Element, found: &mut Vec<Namespace>) {
            add(found, &element.namespace);
            for attribute in &element.attributes {
                add(found, &attribute.namespace);
            }
            for node in &element.children {
                if let Node::Element(child) = node {
                    walk(child, found);
                }
            }
        }
        walk(self, &mut found);
        found
    }
}

/// Parses a document and returns its root element.
pub fn parse(input: &[u8]) -> Result<Element, XmlError> {
    let text = decode(input)?;
    let mut chars: Vec<char> = Vec::with_capacity(text.len());
    let mut iter = text.chars().peekable();
    while let Some(c) = iter.next() {
        if c == '\r' {
            if iter.peek() == Some(&'\n') {
                iter.next();
            }
            chars.push('\n');
        } else {
            chars.push(c);
        }
    }
    Parser { chars, pos: 0 }.document()
}

fn fatal<T>(message: impl Into<String>) -> Result<T, XmlError> {
    Err(XmlError::Fatal(message.into()))
}

fn decode(input: &[u8]) -> Result<String, XmlError> {
    let input = input.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(input);
    let encoding = declared_encoding(input).map(|e| e.to_ascii_uppercase());
    match encoding.as_deref() {
        None | Some("UTF-8" | "UTF8") => match std::str::from_utf8(input) {
            Ok(text) => Ok(text.to_string()),
            Err(_) => fatal("Input is not proper UTF-8, indicate encoding !"),
        },
        Some("ISO-8859-1" | "LATIN1" | "ISO-LATIN-1") => {
            Ok(input.iter().map(|&b| char::from(b)).collect())
        }
        Some(other) => Err(XmlError::Unsupported(format!("encoding {other}"))),
    }
}

fn declared_encoding(input: &[u8]) -> Option<String> {
    let declaration = input.strip_prefix(b"<?xml")?;
    let end = declaration.windows(2).position(|w| w == b"?>")?;
    let declaration = std::str::from_utf8(&declaration[..end]).ok()?;
    let rest = &declaration[declaration.find("encoding")? + 8..];
    let rest = rest
        .trim_start_matches([' ', '\t', '\r', '\n'])
        .strip_prefix('=')?;
    let rest = rest.trim_start_matches([' ', '\t', '\r', '\n']);
    let quote = rest.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let value = &rest[1..];
    Some(value[..value.find(quote)?].to_string())
}

fn is_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r') || (c >= ' ' && c != '\u{FFFE}' && c != '\u{FFFF}')
}

fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

fn is_name_start_char(c: char) -> bool {
    matches!(c,
        ':' | 'A'..='Z' | '_' | 'a'..='z' | '\u{C0}'..='\u{D6}' | '\u{D8}'..='\u{F6}'
        | '\u{F8}'..='\u{2FF}' | '\u{370}'..='\u{37D}' | '\u{37F}'..='\u{1FFF}'
        | '\u{200C}'..='\u{200D}' | '\u{2070}'..='\u{218F}' | '\u{2C00}'..='\u{2FEF}'
        | '\u{3001}'..='\u{D7FF}' | '\u{F900}'..='\u{FDCF}' | '\u{FDF0}'..='\u{FFFD}'
        | '\u{10000}'..='\u{EFFFF}')
}

fn is_name_char(c: char) -> bool {
    is_name_start_char(c)
        || matches!(c, '-' | '.' | '0'..='9' | '\u{B7}' | '\u{300}'..='\u{36F}' | '\u{203F}'..='\u{2040}')
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
}

/// The namespace bindings in scope: (prefix, uri), innermost last.
type Scope = Vec<(Option<String>, String)>;

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn starts_with(&self, s: &str) -> bool {
        (self.pos..)
            .zip(s.chars())
            .all(|(i, c)| self.chars.get(i) == Some(&c))
    }

    fn eat(&mut self, s: &str) -> bool {
        if self.starts_with(s) {
            self.pos += s.chars().count();
            true
        } else {
            false
        }
    }

    fn skip_space(&mut self) -> bool {
        let start = self.pos;
        while self.peek().is_some_and(is_space) {
            self.pos += 1;
        }
        self.pos > start
    }

    fn name(&mut self) -> Option<String> {
        let start = self.pos;
        if !self.peek().is_some_and(is_name_start_char) {
            return None;
        }
        while self.peek().is_some_and(is_name_char) {
            self.pos += 1;
        }
        Some(self.chars[start..self.pos].iter().collect())
    }

    fn document(&mut self) -> Result<Element, XmlError> {
        if self.starts_with("<?xml") && self.chars.get(self.pos + 5).is_some_and(|c| is_space(*c)) {
            self.xml_declaration()?;
        }
        self.misc()?;
        if self.starts_with("<!DOCTYPE") {
            self.doctype()?;
            self.misc()?;
        }
        if self.pos >= self.chars.len() {
            return fatal("Document is empty");
        }
        if self.peek() != Some('<') {
            return fatal("Start tag expected, '<' not found");
        }
        let root = self.element(&mut Vec::new(), 0)?;
        self.misc()?;
        if self.pos < self.chars.len() {
            return fatal("Extra content at the end of the document");
        }
        Ok(root)
    }

    fn quoted(&mut self) -> Result<String, XmlError> {
        let quote = match self.peek() {
            Some(q @ ('"' | '\'')) => q,
            _ => return fatal("String not started expecting ' or \""),
        };
        self.pos += 1;
        let start = self.pos;
        while let Some(c) = self.peek() {
            if c == quote {
                let value = self.chars[start..self.pos].iter().collect();
                self.pos += 1;
                return Ok(value);
            }
            self.pos += 1;
        }
        fatal("String not closed")
    }

    fn equals(&mut self) -> Result<(), XmlError> {
        self.skip_space();
        if !self.eat("=") {
            return fatal("Specification mandates value for attribute");
        }
        self.skip_space();
        Ok(())
    }

    fn xml_declaration(&mut self) -> Result<(), XmlError> {
        self.pos += 5;
        self.skip_space();
        if !self.eat("version") {
            return fatal("Malformed declaration expecting version");
        }
        self.equals()?;
        let version = self.quoted()?;
        if version.is_empty() || !version.chars().all(|c| c.is_ascii_digit() || c == '.') {
            return fatal("Malformed declaration expecting version");
        }
        let mut had_space = self.skip_space();
        if self.starts_with("encoding") {
            if !had_space {
                return fatal("Blank needed here");
            }
            self.pos += 8;
            self.equals()?;
            self.quoted()?;
            had_space = self.skip_space();
        }
        if self.starts_with("standalone") {
            if !had_space {
                return fatal("Blank needed here");
            }
            self.pos += 10;
            self.equals()?;
            let standalone = self.quoted()?;
            if standalone != "yes" && standalone != "no" {
                return fatal("standalone accepts only 'yes' or 'no'");
            }
            self.skip_space();
        }
        if !self.eat("?>") {
            return fatal("parsing XML declaration: '?>' expected");
        }
        Ok(())
    }

    fn misc(&mut self) -> Result<(), XmlError> {
        loop {
            self.skip_space();
            if self.starts_with("<!--") {
                self.comment()?;
            } else if self.starts_with("<?") {
                self.processing_instruction()?;
            } else {
                return Ok(());
            }
        }
    }

    fn comment(&mut self) -> Result<(), XmlError> {
        self.pos += 4;
        loop {
            match self.peek() {
                None => return fatal("Comment not terminated"),
                Some('-') if self.starts_with("--") => {
                    if self.starts_with("-->") {
                        self.pos += 3;
                        return Ok(());
                    }
                    return fatal("Double hyphen within comment");
                }
                Some(c) if !is_char(c) => {
                    return fatal(format!(
                        "xmlParseComment: invalid xmlChar value {}",
                        c as u32
                    ));
                }
                Some(_) => self.pos += 1,
            }
        }
    }

    fn processing_instruction(&mut self) -> Result<(), XmlError> {
        self.pos += 2;
        let Some(target) = self.name() else {
            return fatal("xmlParsePI : no target name");
        };
        if target.eq_ignore_ascii_case("xml") {
            return fatal(if target == "xml" {
                "XML declaration allowed only at the start of the document"
            } else {
                "Invalid PI name"
            });
        }
        if self.eat("?>") {
            return Ok(());
        }
        if !self.skip_space() {
            return fatal("ParsePI: PI target space expected");
        }
        loop {
            match self.peek() {
                None => return fatal("PI not terminated"),
                Some('?') if self.starts_with("?>") => {
                    self.pos += 2;
                    return Ok(());
                }
                Some(c) if !is_char(c) => {
                    return fatal(format!("xmlParsePI: invalid xmlChar value {}", c as u32));
                }
                Some(_) => self.pos += 1,
            }
        }
    }

    fn doctype(&mut self) -> Result<(), XmlError> {
        self.pos += 9;
        if !self.skip_space() {
            return fatal("Space required after '<!DOCTYPE'");
        }
        if self.name().is_none() {
            return fatal("xmlParseDocTypeDecl : no DOCTYPE name !");
        }
        self.skip_space();
        if self.eat("SYSTEM") {
            self.skip_space();
            self.quoted()?;
        } else if self.eat("PUBLIC") {
            self.skip_space();
            self.quoted()?;
            self.skip_space();
            self.quoted()?;
        }
        self.skip_space();
        if self.peek() == Some('[') {
            return Err(XmlError::Unsupported("internal DTD subset".into()));
        }
        if !self.eat(">") {
            return fatal("DOCTYPE improperly terminated");
        }
        Ok(())
    }

    fn reference(&mut self) -> Result<char, XmlError> {
        self.pos += 1;
        if self.eat("#") {
            let hex = self.eat("x");
            let start = self.pos;
            while self.peek().is_some_and(|c| {
                if hex {
                    c.is_ascii_hexdigit()
                } else {
                    c.is_ascii_digit()
                }
            }) {
                self.pos += 1;
            }
            let digits: String = self.chars[start..self.pos].iter().collect();
            if digits.is_empty() || !self.eat(";") {
                return fatal("xmlParseCharRef: invalid decimal value");
            }
            let value = u32::from_str_radix(&digits, if hex { 16 } else { 10 }).unwrap_or(u32::MAX);
            return match char::from_u32(value).filter(|c| is_char(*c)) {
                Some(c) => Ok(c),
                None => fatal(format!("xmlParseCharRef: invalid xmlChar value {value}")),
            };
        }
        let Some(name) = self.name() else {
            return fatal("xmlParseEntityRef: no name");
        };
        if !self.eat(";") {
            return fatal("EntityRef: expecting ';'");
        }
        match name.as_str() {
            "lt" => Ok('<'),
            "gt" => Ok('>'),
            "amp" => Ok('&'),
            "apos" => Ok('\''),
            "quot" => Ok('"'),
            _ => fatal(format!("Entity '{name}' not defined")),
        }
    }

    fn attribute_value(&mut self) -> Result<String, XmlError> {
        let quote = match self.peek() {
            Some(q @ ('"' | '\'')) => q,
            _ => return fatal("AttValue: \" or ' expected"),
        };
        self.pos += 1;
        let mut value = String::new();
        loop {
            match self.peek() {
                None => return fatal("AttValue: ' expected"),
                Some(c) if c == quote => {
                    self.pos += 1;
                    return Ok(value);
                }
                Some('<') => return fatal("Unescaped '<' not allowed in attributes values"),
                Some('&') => value.push(self.reference()?),
                Some(c) if is_space(c) => {
                    value.push(' ');
                    self.pos += 1;
                }
                Some(c) if !is_char(c) => {
                    return fatal(format!("invalid character in attribute value {}", c as u32));
                }
                Some(c) => {
                    value.push(c);
                    self.pos += 1;
                }
            }
        }
    }

    fn element(&mut self, scope: &mut Scope, depth: usize) -> Result<Element, XmlError> {
        if depth > MAX_DEPTH {
            return fatal(format!(
                "Excessive depth in document: {MAX_DEPTH} use XML_PARSE_HUGE option"
            ));
        }
        self.pos += 1;
        let Some(qname) = self.name() else {
            return fatal("StartTag: invalid element name");
        };
        let mut raw_attributes: Vec<(String, String)> = Vec::new();
        let empty = loop {
            let had_space = self.skip_space();
            if self.eat("/>") {
                break true;
            }
            if self.eat(">") {
                break false;
            }
            if self.peek().is_none() {
                return fatal(format!("Couldn't find end of Start Tag {qname}"));
            }
            if !had_space {
                return fatal("attributes construct error");
            }
            let Some(name) = self.name() else {
                return fatal("attributes construct error");
            };
            self.equals()?;
            let value = self.attribute_value()?;
            if raw_attributes.iter().any(|(known, _)| *known == name) {
                return fatal(format!("Attribute {name} redefined"));
            }
            raw_attributes.push((name, value));
        };

        let scope_length = scope.len();
        let mut namespace_declarations = Vec::new();
        let mut attributes = Vec::new();
        for (name, value) in raw_attributes {
            if name == "xmlns" {
                scope.push((None, value.clone()));
                namespace_declarations.push(Namespace {
                    prefix: None,
                    uri: value,
                });
            } else if let Some(prefix) = name.strip_prefix("xmlns:") {
                if !value.is_empty() {
                    scope.push((Some(prefix.to_string()), value.clone()));
                    namespace_declarations.push(Namespace {
                        prefix: Some(prefix.to_string()),
                        uri: value,
                    });
                }
            } else {
                attributes.push((name, value));
            }
        }
        let resolve = |scope: &Scope, prefix: &str| -> Option<Namespace> {
            if prefix == "xml" {
                return Some(Namespace {
                    prefix: Some("xml".into()),
                    uri: XML_NAMESPACE.into(),
                });
            }
            scope
                .iter()
                .rev()
                .find(|(known, _)| known.as_deref() == Some(prefix))
                .map(|(_, uri)| Namespace {
                    prefix: Some(prefix.to_string()),
                    uri: uri.clone(),
                })
        };
        let (name, namespace) = match qname.split_once(':') {
            Some((prefix, local)) if !prefix.is_empty() && !local.is_empty() => {
                match resolve(scope, prefix) {
                    Some(ns) => (local.to_string(), Some(ns)),
                    None => (qname.clone(), None),
                }
            }
            _ => {
                let default = scope
                    .iter()
                    .rev()
                    .find(|(prefix, _)| prefix.is_none())
                    .map(|(_, uri)| uri.clone());
                (
                    qname.clone(),
                    default
                        .filter(|uri| !uri.is_empty())
                        .map(|uri| Namespace { prefix: None, uri }),
                )
            }
        };
        let attributes = attributes
            .into_iter()
            .map(|(qualified, value)| match qualified.split_once(':') {
                Some((prefix, local)) if !prefix.is_empty() && !local.is_empty() => {
                    match resolve(scope, prefix) {
                        Some(ns) => Attribute {
                            name: local.to_string(),
                            namespace: Some(ns),
                            value,
                        },
                        None => Attribute {
                            name: qualified,
                            namespace: None,
                            value,
                        },
                    }
                }
                _ => Attribute {
                    name: qualified,
                    namespace: None,
                    value,
                },
            })
            .collect();

        let mut element = Element {
            name,
            namespace,
            namespace_declarations,
            attributes,
            children: Vec::new(),
        };
        if !empty {
            self.content(&mut element, scope, depth)?;
            if self.name().as_deref() != Some(qname.as_str()) {
                return fatal(format!("Opening and ending tag mismatch: {qname}"));
            }
            self.skip_space();
            if !self.eat(">") {
                return fatal("End tag : expected '>'");
            }
        }
        scope.truncate(scope_length);
        Ok(element)
    }

    /// Parses the content up to and including the "</" of the end tag.
    fn content(
        &mut self,
        element: &mut Element,
        scope: &mut Scope,
        depth: usize,
    ) -> Result<(), XmlError> {
        let mut text = String::new();
        let flush = |text: &mut String, element: &mut Element| {
            if !text.is_empty() {
                if let Some(Node::Text(last)) = element.children.last_mut() {
                    last.push_str(text);
                } else {
                    element.children.push(Node::Text(std::mem::take(text)));
                }
                text.clear();
            }
        };
        loop {
            match self.peek() {
                None => return fatal(format!("Premature end of data in tag {}", element.name)),
                Some('<') => {
                    if self.eat("</") {
                        flush(&mut text, element);
                        return Ok(());
                    } else if self.eat("<![CDATA[") {
                        loop {
                            match self.peek() {
                                None => return fatal("CData section not finished"),
                                Some(']') if self.starts_with("]]>") => {
                                    self.pos += 3;
                                    break;
                                }
                                Some(c) if !is_char(c) => {
                                    return fatal(format!(
                                        "PCDATA invalid Char value {}",
                                        c as u32
                                    ));
                                }
                                Some(c) => {
                                    text.push(c);
                                    self.pos += 1;
                                }
                            }
                        }
                    } else if self.starts_with("<!--") {
                        self.comment()?;
                    } else if self.starts_with("<?") {
                        self.processing_instruction()?;
                    } else {
                        flush(&mut text, element);
                        let child = self.element(scope, depth + 1)?;
                        element.children.push(Node::Element(child));
                    }
                }
                Some('&') => text.push(self.reference()?),
                Some(']') if self.starts_with("]]>") => {
                    return fatal("Sequence ']]>' not allowed in content");
                }
                Some(c) if !is_char(c) => {
                    return fatal(format!("PCDATA invalid Char value {}", c as u32));
                }
                Some(c) => {
                    text.push(c);
                    self.pos += 1;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn string_cast_skips_child_elements_and_comments() {
        let root = parse(b"<r><a>x<b>y</b>z<![CDATA[<c>]]>&amp;&#65;<!-- c -->w</a></r>").unwrap();
        assert_eq!(root.child("a").unwrap().text(), "xz<c>&Aw");
    }

    #[test]
    fn normalizes_line_ends_and_attribute_whitespace() {
        let root = parse(b"<r a='x\ty\nz&#10;w'>a\r\nb\rc</r>").unwrap();
        assert_eq!(root.attribute("a"), Some("x y z\nw"));
        assert_eq!(root.text(), "a\nb\nc");
    }

    #[test]
    fn rejects_what_libxml2_rejects() {
        for input in [
            "<r>&nbsp;</r>",
            " <?xml version=\"1.0\"?><r/>",
            "<r><!-- a -- b --></r>",
            "<r a=\"1\" a=\"2\"/>",
            "<r/><r/>",
            "<r>\u{1}</r>",
        ] {
            assert!(
                matches!(parse(input.as_bytes()), Err(XmlError::Fatal(_))),
                "{input}"
            );
        }
        let root = parse(b"<r><p:q>x</p:q></r>").unwrap();
        assert_eq!(root.children().next().unwrap().name, "p:q");
    }
}
