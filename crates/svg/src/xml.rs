//! XML documents as `DOMDocument::loadXML()` reads and `saveXML()` writes them (libxml2 2.13).

/// Why there is no document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XmlError {
    /// libxml2 refuses the document, too.
    NotWellFormed,
    /// The document may be well-formed, but this parser cannot read it.
    Unsupported(String),
}

use XmlError::NotWellFormed;

type Result<T> = std::result::Result<T, XmlError>;

pub const XML_NAMESPACE: &str = "http://www.w3.org/XML/1998/namespace";
const XMLNS_NAMESPACE: &str = "http://www.w3.org/2000/xmlns/";
const MAX_DEPTH: usize = 257;
const MAX_TEXT: usize = 10_000_000;
const MAX_NAME: usize = 50_000;

#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    Element(Element),
    Text(String),
    CData(String),
    Comment(String),
    Instruction(String),
}

/// An attribute; without a namespace for its prefix, the prefix is part of the local name.
#[derive(Debug, Clone, PartialEq)]
pub struct Attribute {
    pub prefix: Option<String>,
    pub local: String,
    pub namespace: Option<String>,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Element {
    pub prefix: Option<String>,
    pub local: String,
    pub namespace: Option<String>,
    /// Prefix (empty for the default namespace) and URI.
    pub declarations: Vec<(String, String)>,
    pub attributes: Vec<Attribute>,
    pub children: Vec<Node>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Document {
    version: String,
    standalone: Option<String>,
    pub root: Element,
    /// There are references to entities of the document. They stay references, which nothing that reads the
    /// markup afterwards knows.
    pub has_entity_references: bool,
}

/// The options of `saveXML()`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Save {
    /// `LIBXML_NOEMPTYTAG`.
    pub long_tags: bool,
    /// `formatOutput`.
    pub format: bool,
    /// Attributes of a document that was not read from XML have references instead of other characters.
    pub ascii_attributes: bool,
}

fn qualified(prefix: &Option<String>, local: &str) -> String {
    match prefix {
        Some(prefix) => format!("{prefix}:{local}"),
        None => local.to_string(),
    }
}

impl Attribute {
    /// `$attribute->nodeName`.
    pub fn name(&self) -> String {
        qualified(&self.prefix, &self.local)
    }
}

impl Element {
    /// `$element->tagName`.
    pub fn name(&self) -> String {
        qualified(&self.prefix, &self.local)
    }

    /// `getAttribute()` of a name without a prefix.
    pub fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|attribute| attribute.namespace.is_none() && attribute.local == name)
            .map(|attribute| attribute.value.as_str())
    }

    /// `setAttribute()` of a name without a prefix.
    pub fn set_attribute(&mut self, name: &str, value: &str) {
        let mut attributes = self.attributes.iter_mut();
        match attributes.find(|attribute| attribute.namespace.is_none() && attribute.local == name)
        {
            Some(attribute) => attribute.value = value.to_string(),
            None => self.attributes.push(Attribute {
                prefix: None,
                local: name.to_string(),
                namespace: None,
                value: value.to_string(),
            }),
        }
    }

    /// `$element->textContent`.
    pub fn text(&self) -> String {
        let mut text = String::new();
        for child in &self.children {
            match child {
                Node::Element(element) => {
                    text.push_str(&stacker::maybe_grow(64 * 1024, 1024 * 1024, || {
                        element.text()
                    }));
                }
                Node::Text(content) | Node::CData(content) => text.push_str(content),
                Node::Comment(_) | Node::Instruction(_) => {}
            }
        }
        text
    }

    /// `saveXML($element)`.
    pub fn save(&self, options: Save) -> String {
        let mut out = String::new();
        self.write(&mut out, options, 0);
        out
    }

    fn write(&self, out: &mut String, options: Save, level: usize) {
        let name = self.name();
        out.push('<');
        out.push_str(&name);
        for (prefix, uri) in &self.declarations {
            out.push_str(" xmlns");
            if !prefix.is_empty() {
                out.push(':');
                out.push_str(prefix);
            }
            out.push_str("=\"");
            escape_attribute(out, uri, options);
            out.push('"');
        }
        for attribute in &self.attributes {
            out.push(' ');
            out.push_str(&attribute.name());
            out.push_str("=\"");
            escape_attribute(out, &attribute.value, options);
            out.push('"');
        }
        if self.children.is_empty() {
            match options.long_tags {
                true => out.push_str(&format!("></{name}>")),
                false => out.push_str("/>"),
            }
            return;
        }
        out.push('>');
        let is_text = |node: &Node| matches!(node, Node::Text(_) | Node::CData(_));
        let format = options.format && !self.children.iter().any(is_text);
        let break_line = |out: &mut String, level: usize| {
            if format {
                out.push('\n');
                // libxml2 indents by 60 characters at most
                out.push_str(&"  ".repeat(level.min(30)));
            }
        };
        for child in &self.children {
            break_line(out, level + 1);
            let options = Save { format, ..options };
            match child {
                Node::Element(element) => stacker::maybe_grow(64 * 1024, 1024 * 1024, || {
                    element.write(out, options, level + 1);
                }),
                Node::Text(text) => escape_text(out, text),
                Node::CData(text) => {
                    let text = text.replace("]]>", "]]]]><![CDATA[>");
                    out.push_str(&format!("<![CDATA[{text}]]>"));
                }
                Node::Comment(text) => out.push_str(&format!("<!--{text}-->")),
                Node::Instruction(text) => out.push_str(&format!("<?{text}?>")),
            }
        }
        break_line(out, level);
        out.push_str(&format!("</{name}>"));
    }
}

fn escape_attribute(out: &mut String, value: &str, options: Save) {
    for character in value.chars() {
        match character {
            '"' => out.push_str("&quot;"),
            '\n' => out.push_str("&#10;"),
            '\t' => out.push_str("&#9;"),
            _ if options.ascii_attributes && !character.is_ascii() => {
                out.push_str(&format!("&#x{:X};", u32::from(character)));
            }
            _ => escape_character(out, character),
        }
    }
}

fn escape_text(out: &mut String, value: &str) {
    value
        .chars()
        .for_each(|character| escape_character(out, character));
}

fn escape_character(out: &mut String, character: char) {
    match character {
        '<' => out.push_str("&lt;"),
        '>' => out.push_str("&gt;"),
        '&' => out.push_str("&amp;"),
        '\r' => out.push_str("&#13;"),
        _ => out.push(character),
    }
}

impl Document {
    /// `loadXML()`. `skip_blanks` is `preserveWhiteSpace = false`.
    pub fn load(xml: &str, skip_blanks: bool) -> Result<Self> {
        let mut parser = Parser {
            rest: xml.strip_prefix('\u{feff}').unwrap_or(xml),
            skip_blanks,
            entities: Vec::new(),
            uses_entities: false,
        };
        let (version, standalone) = parser.declaration()?;
        let mut has_doctype = false;
        loop {
            parser.whitespace();
            if parser.skip("<!--") {
                parser.comment()?;
            } else if parser.skip("<?") {
                parser.instruction()?;
            } else if !has_doctype && parser.skip("<!DOCTYPE") {
                has_doctype = true;
                parser.doctype()?;
            } else {
                break;
            }
        }
        if !parser.skip("<") {
            return Err(NotWellFormed);
        }
        let root = parser.tree()?;
        loop {
            parser.whitespace();
            if parser.skip("<!--") {
                parser.comment()?;
            } else if parser.skip("<?") {
                parser.instruction()?;
            } else if parser.rest.is_empty() {
                break;
            } else {
                return Err(NotWellFormed);
            }
        }
        Ok(Self {
            version,
            standalone,
            root,
            has_entity_references: parser.uses_entities,
        })
    }

    /// `saveXML()` of a document without anything beside its root element.
    pub fn save(&self, options: Save) -> String {
        let standalone = match &self.standalone {
            Some(standalone) => format!(" standalone=\"{standalone}\""),
            None => String::new(),
        };
        format!(
            "<?xml version=\"{}\" encoding=\"UTF-8\"{standalone}?>\n{}\n",
            self.version,
            self.root.save(options)
        )
    }
}

struct Parser<'a> {
    rest: &'a str,
    skip_blanks: bool,
    entities: Vec<(&'a str, Option<&'a str>)>,
    /// There is a reference to an entity of the document.
    uses_entities: bool,
}

fn is_blank(character: char) -> bool {
    matches!(character, ' ' | '\t' | '\n' | '\r')
}

fn is_character(character: char) -> bool {
    !matches!(character, '\0'..='\x08' | '\x0b' | '\x0c' | '\x0e'..='\x1f' | '\u{fffe}' | '\u{ffff}')
}

fn is_name_start(character: char) -> bool {
    matches!(character, ':' | 'A'..='Z' | '_' | 'a'..='z' | '\u{c0}'..='\u{d6}' | '\u{d8}'..='\u{f6}'
        | '\u{f8}'..='\u{2ff}' | '\u{370}'..='\u{37d}' | '\u{37f}'..='\u{1fff}' | '\u{200c}'..='\u{200d}'
        | '\u{2070}'..='\u{218f}' | '\u{2c00}'..='\u{2fef}' | '\u{3001}'..='\u{d7ff}' | '\u{f900}'..='\u{fdcf}'
        | '\u{fdf0}'..='\u{fffd}' | '\u{10000}'..='\u{effff}')
}

fn is_name_character(character: char) -> bool {
    is_name_start(character)
        || matches!(character, '-' | '.' | '0'..='9' | '\u{b7}' | '\u{300}'..='\u{36f}' | '\u{203f}'..='\u{2040}')
}

fn check_text(text: &str) -> Result<()> {
    match text.len() <= MAX_TEXT && text.chars().all(is_character) {
        true => Ok(()),
        false => Err(NotWellFormed),
    }
}

fn normalize_lines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// The prefix and the local name; both in one without a namespace for the prefix.
fn split_name(name: &str) -> Option<(&str, &str)> {
    name.split_once(':')
        .filter(|(prefix, local)| !prefix.is_empty() && !local.is_empty())
}

/// An element that is not closed yet.
struct Open<'a> {
    element: Element,
    name: &'a str,
    /// `*ctxt->space`: 1 keeps blank text, -2 has seen text that is not dropped, -1 is new, 0 is
    /// `xml:space="default"`.
    space: i8,
}

impl<'a> Parser<'a> {
    fn skip(&mut self, prefix: &str) -> bool {
        match self.rest.strip_prefix(prefix) {
            Some(rest) => {
                self.rest = rest;
                true
            }
            None => false,
        }
    }

    fn whitespace(&mut self) -> bool {
        let rest = self.rest.trim_start_matches(is_blank);
        let found = rest.len() < self.rest.len();
        self.rest = rest;
        found
    }

    fn until(&mut self, end: &str) -> Result<&'a str> {
        let (text, rest) = self.rest.split_once(end).ok_or(NotWellFormed)?;
        self.rest = rest;
        check_text(text)?;
        Ok(text)
    }

    fn name(&mut self) -> Result<&'a str> {
        if !self.rest.starts_with(is_name_start) {
            return Err(NotWellFormed);
        }
        let end = self.rest.find(|c| !is_name_character(c));
        let (name, rest) = self.rest.split_at(end.unwrap_or(self.rest.len()));
        self.rest = rest;
        match name.len() <= MAX_NAME {
            true => Ok(name),
            false => Err(NotWellFormed),
        }
    }

    fn quoted(&mut self) -> Result<&'a str> {
        let quote = match self.rest.chars().next() {
            Some('"') => "\"",
            Some('\'') => "'",
            _ => return Err(NotWellFormed),
        };
        self.rest = &self.rest[1..];
        self.until(quote)
    }

    fn equals(&mut self) -> Result<()> {
        self.whitespace();
        let found = self.skip("=");
        self.whitespace();
        found.then_some(()).ok_or(NotWellFormed)
    }

    /// `<?xml version="1.0" encoding="…" standalone="…"?>`; the encoding has been decoded before.
    fn declaration(&mut self) -> Result<(String, Option<String>)> {
        let Some(rest) = self
            .rest
            .strip_prefix("<?xml")
            .filter(|rest| rest.starts_with(is_blank))
        else {
            return Ok(("1.0".into(), None));
        };
        self.rest = rest;
        self.whitespace();
        if !self.skip("version") {
            return Err(NotWellFormed);
        }
        self.equals()?;
        let version = self.quoted()?;
        let minor = version.strip_prefix("1.").ok_or(NotWellFormed)?;
        if minor.is_empty() || !minor.bytes().all(|digit| digit.is_ascii_digit()) {
            return Err(NotWellFormed);
        }
        let mut blank = self.whitespace();
        if blank && self.skip("encoding") {
            self.equals()?;
            let encoding = self.quoted()?;
            let is_part = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
            if !encoding.starts_with(|c: char| c.is_ascii_alphabetic())
                || !encoding.chars().all(is_part)
            {
                return Err(NotWellFormed);
            }
            blank = self.whitespace();
        }
        let mut standalone = None;
        if blank && self.skip("standalone") {
            self.equals()?;
            let value = self.quoted()?;
            if !matches!(value, "yes" | "no") {
                return Err(NotWellFormed);
            }
            standalone = Some(value.to_string());
            self.whitespace();
        }
        match self.skip("?>") {
            true => Ok((version.to_string(), standalone)),
            false => Err(NotWellFormed),
        }
    }

    /// Behind `<!DOCTYPE`. An internal subset may only have entities.
    fn doctype(&mut self) -> Result<()> {
        if !self.whitespace() {
            return Err(NotWellFormed);
        }
        self.name()?;
        self.whitespace();
        self.external_id()?;
        self.whitespace();
        if self.skip("[") {
            loop {
                self.whitespace();
                if self.skip("]") {
                    break;
                } else if self.skip("<!--") {
                    self.comment()?;
                } else if self.skip("<!ENTITY") {
                    self.entity()?;
                } else {
                    return Err(XmlError::Unsupported(
                        "declarations in the DTD of an SVG document".into(),
                    ));
                }
            }
            self.whitespace();
        }
        self.skip(">").then_some(()).ok_or(NotWellFormed)
    }

    fn external_id(&mut self) -> Result<bool> {
        let literals = if self.skip("SYSTEM") {
            1
        } else if self.skip("PUBLIC") {
            2
        } else {
            return Ok(false);
        };
        for _ in 0..literals {
            if !self.whitespace() {
                return Err(NotWellFormed);
            }
            self.quoted()?;
        }
        Ok(true)
    }

    fn entity(&mut self) -> Result<()> {
        if !self.whitespace() {
            return Err(NotWellFormed);
        }
        if self.rest.starts_with('%') {
            return Err(XmlError::Unsupported(
                "parameter entities in an SVG document".into(),
            ));
        }
        let name = self.name()?;
        if !self.whitespace() {
            return Err(NotWellFormed);
        }
        let value = match self.external_id()? {
            true => None,
            false => Some(self.quoted()?),
        };
        self.whitespace();
        if !self.skip(">") {
            return Err(XmlError::Unsupported(
                "declarations in the DTD of an SVG document".into(),
            ));
        }
        if name.contains(':') || value.is_some_and(|value| value.contains(['&', '%', '<'])) {
            return Err(XmlError::Unsupported(
                "entities in entities of an SVG document".into(),
            ));
        }
        // The first declaration counts
        if !self.entities.iter().any(|(known, _)| *known == name) {
            self.entities.push((name, value));
        }
        Ok(())
    }

    /// Behind `<!--`.
    fn comment(&mut self) -> Result<String> {
        let text = self.until("--")?;
        match self.skip(">") {
            true => Ok(normalize_lines(text)),
            false => Err(NotWellFormed),
        }
    }

    /// Behind `<?`.
    fn instruction(&mut self) -> Result<String> {
        let target = self.name()?;
        if target.eq_ignore_ascii_case("xml") {
            return Err(NotWellFormed);
        }
        if self.skip("?>") {
            return Ok(target.to_string());
        }
        if !self.whitespace() {
            return Err(NotWellFormed);
        }
        let data = normalize_lines(self.until("?>")?);
        Ok(match data.is_empty() {
            true => target.to_string(),
            false => format!("{target} {data}"),
        })
    }

    /// The root element, behind its `<`.
    fn tree(&mut self) -> Result<Element> {
        let mut open: Vec<Open<'a>> = Vec::new();
        let mut scope: Vec<(String, String)> = Vec::new();
        if let Some(root) = self.start(&mut open, &mut scope)? {
            return Ok(root);
        }
        loop {
            let current = open.last_mut().ok_or(NotWellFormed)?;
            if self.skip("</") {
                if !self.rest.starts_with(current.name) {
                    return Err(NotWellFormed);
                }
                self.rest = &self.rest[current.name.len()..];
                self.whitespace();
                if !self.skip(">") {
                    return Err(NotWellFormed);
                }
                let closed = open.pop().ok_or(NotWellFormed)?.element;
                scope.truncate(scope.len() - closed.declarations.len());
                match open.last_mut() {
                    Some(parent) => parent.element.children.push(Node::Element(closed)),
                    None => return Ok(closed),
                }
            } else if self.skip("<!--") {
                let text = self.comment()?;
                current.element.children.push(Node::Comment(text));
            } else if self.skip("<![CDATA[") {
                let text = normalize_lines(self.until("]]>")?);
                current.element.children.push(Node::CData(text));
            } else if self.skip("<?") {
                let text = self.instruction()?;
                current.element.children.push(Node::Instruction(text));
            } else if self.skip("<") {
                if let Some(element) = self.start(&mut open, &mut scope)? {
                    let current = open.last_mut().ok_or(NotWellFormed)?;
                    current.element.children.push(Node::Element(element));
                }
            } else if self.skip("&") {
                match self.reference()? {
                    Some(character) => add_text(&mut current.element, &character.to_string())?,
                    None => self.uses_entities = true,
                }
            } else {
                self.text(current)?;
            }
        }
    }

    /// `xmlParseCharData()`: the text up to the next markup, without what `areBlanks()` drops.
    fn text(&mut self, open: &mut Open<'a>) -> Result<()> {
        let end = self.rest.find(['<', '&']).ok_or(NotWellFormed)?;
        let (text, rest) = self.rest.split_at(end);
        if text.contains("]]>") {
            return Err(NotWellFormed);
        }
        check_text(text)?;
        self.rest = rest;
        if !self.skip_blanks {
            return add_text(&mut open.element, &normalize_lines(text));
        }
        let mut pieces = text;
        while !pieces.is_empty() {
            // libxml2 hands over the text in parts that end before a carriage return
            let start = usize::from(pieces.starts_with('\r'));
            let end = pieces[start..]
                .find('\r')
                .map_or(pieces.len(), |end| start + end);
            let (piece, after) = pieces.split_at(end);
            pieces = after;
            let next = if after.is_empty() { rest } else { after };
            if piece == "\r" && after.is_empty() {
                add_text(&mut open.element, "\n")?;
                continue;
            }
            if piece.trim_start_matches('\r').starts_with(is_blank) {
                if is_droppable(open, piece, next) {
                    continue;
                }
            }
            let is_seen = piece.starts_with(is_blank) || !piece.is_ascii();
            if is_seen && open.space == -1 {
                open.space = -2;
            }
            add_text(&mut open.element, &normalize_lines(piece))?;
        }
        Ok(())
    }

    /// Behind `&`: the character; `None` for an entity of the document.
    fn reference(&mut self) -> Result<Option<char>> {
        if self.skip("#") {
            let (digits, radix) = match self.skip("x") {
                true => (self.until(";")?, 16),
                false => (self.until(";")?, 10),
            };
            let is_number = !digits.is_empty() && digits.chars().all(|c| c.is_digit(radix));
            return is_number
                .then(|| u32::from_str_radix(digits, radix).ok())
                .flatten()
                .and_then(char::from_u32)
                .filter(|character| is_character(*character))
                .map(Some)
                .ok_or(NotWellFormed);
        }
        let name = self.name()?;
        if !self.skip(";") {
            return Err(NotWellFormed);
        }
        Ok(Some(match name {
            "lt" => '<',
            "gt" => '>',
            "amp" => '&',
            "quot" => '"',
            "apos" => '\'',
            _ if self.entities.iter().any(|(entity, _)| *entity == name) => return Ok(None),
            _ => return Err(NotWellFormed),
        }))
    }

    /// A start tag behind its `<`: an element without content, or one more on the stack.
    fn start(
        &mut self,
        open: &mut Vec<Open<'a>>,
        scope: &mut Vec<(String, String)>,
    ) -> Result<Option<Element>> {
        let name = self.name()?;
        let mut space = match open.last().map(|parent| parent.space) {
            None | Some(-2) => -1,
            Some(space) => space,
        };
        let mut attributes: Vec<(&str, String)> = Vec::new();
        let mut declarations: Vec<(String, String)> = Vec::new();
        let mut names = std::collections::HashSet::new();
        let is_empty = loop {
            let blank = self.whitespace();
            if self.skip("/>") {
                break true;
            }
            if self.skip(">") {
                break false;
            }
            if !blank {
                return Err(NotWellFormed);
            }
            let attribute = self.name()?;
            self.equals()?;
            let declared = match attribute.strip_prefix("xmlns") {
                Some("") => Some(""),
                Some(prefix) => prefix
                    .strip_prefix(':')
                    .filter(|prefix| !prefix.is_empty() && !prefix.contains(':')),
                None => None,
            };
            let value = self.attribute_value(declared.is_some())?;
            if !names.insert(attribute) {
                return Err(NotWellFormed);
            }
            match declared {
                Some(prefix) => {
                    let is_reserved = matches!(prefix, "xml" | "xmlns")
                        || value == XMLNS_NAMESPACE
                        || value == XML_NAMESPACE
                        || (value.is_empty() && !prefix.is_empty());
                    if !is_reserved {
                        declarations.push((prefix.to_string(), value));
                    }
                }
                None => {
                    if attribute == "xml:space" {
                        match value.as_str() {
                            "preserve" => space = 1,
                            "default" => space = 0,
                            _ => {}
                        }
                    }
                    attributes.push((attribute, value));
                }
            }
        };
        scope.extend(declarations.iter().cloned());
        let namespace = |prefix: &str| match prefix {
            "xml" => Some(XML_NAMESPACE.to_string()),
            _ => {
                let mut declarations = scope.iter().rev();
                let (_, uri) = declarations.find(|(declared, _)| declared == prefix)?;
                Some(uri.clone()).filter(|uri| !uri.is_empty())
            }
        };
        let resolve = |name: &str| match split_name(name) {
            Some((prefix, local)) => match namespace(prefix) {
                Some(uri) => (Some(prefix.to_string()), local.to_string(), Some(uri)),
                None => (None, name.to_string(), None),
            },
            None => (None, name.to_string(), None),
        };
        let attributes = attributes
            .into_iter()
            .map(|(name, value)| {
                let (prefix, local, namespace) = resolve(name);
                Attribute {
                    prefix,
                    local,
                    namespace,
                    value,
                }
            })
            .collect();
        let (prefix, local, uri) = resolve(name);
        let element = Element {
            namespace: match prefix {
                Some(_) => uri,
                None if name.contains(':') => None,
                None => namespace(""),
            },
            prefix,
            local,
            declarations,
            attributes,
            children: Vec::new(),
        };
        if open.len() >= MAX_DEPTH {
            return Err(NotWellFormed);
        }
        if is_empty {
            scope.truncate(scope.len() - element.declarations.len());
            return Ok(Some(element));
        }
        open.push(Open {
            element,
            name,
            space,
        });
        Ok(None)
    }

    fn attribute_value(&mut self, is_namespace: bool) -> Result<String> {
        let raw = self.quoted()?;
        if raw.contains('<') {
            return Err(NotWellFormed);
        }
        let mut value = String::with_capacity(raw.len());
        let behind = std::mem::replace(&mut self.rest, raw);
        while let Some(position) = self.rest.find('&') {
            value.push_str(&normalize_lines(&self.rest[..position]).replace(['\n', '\t'], " "));
            let reference = &self.rest[position + 1..];
            self.rest = reference;
            match self.reference()? {
                Some(character) => value.push(character),
                None if is_namespace => {
                    let name = reference.split(';').next().unwrap_or_default();
                    let mut entities = self.entities.iter();
                    let entity = entities.find(|(entity, _)| *entity == name);
                    value.push_str(entity.and_then(|(_, value)| *value).ok_or(NotWellFormed)?);
                }
                None => self.uses_entities = true,
            }
        }
        value.push_str(&normalize_lines(self.rest).replace(['\n', '\t'], " "));
        self.rest = behind;
        Ok(value)
    }
}

fn add_text(element: &mut Element, text: &str) -> Result<()> {
    if text.is_empty() {
        return Ok(());
    }
    match element.children.last_mut() {
        Some(Node::Text(last)) => last.push_str(text),
        _ => element.children.push(Node::Text(text.to_string())),
    }
    match element.children.last() {
        Some(Node::Text(text)) if text.len() > MAX_TEXT => Err(NotWellFormed),
        _ => Ok(()),
    }
}

/// `areBlanks()` for text that starts with whitespace; `next` is what follows it.
fn is_droppable(open: &Open<'_>, text: &str, next: &str) -> bool {
    let children = &open.element.children;
    let is_text = |node: Option<&Node>| matches!(node, Some(Node::Text(_)));
    !matches!(open.space, 1 | -2)
        && text.chars().all(is_blank)
        && next.starts_with(['<', '\r'])
        && !(children.is_empty() && next.starts_with("</"))
        && !is_text(children.last())
        && !is_text(children.first())
}
