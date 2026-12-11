//! `SimpleParser` and `SimpleNode`: a character-level split of markup into text, element,
//! comment and CDATA nodes, which keeps the markup as is.

/// `SimpleNode`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimpleNode {
    pub node_type: u8,
    pub index: usize,
    pub string: Vec<u8>,
}

impl SimpleNode {
    pub const TYPE_ELEMENT: u8 = 1;
    pub const TYPE_TEXT: u8 = 3;
    pub const TYPE_CDATA: u8 = 4;
    pub const TYPE_COMMENT: u8 = 8;

    /// `getElementName()`: `#^<(?P<name>[a-z][a-z0-9-]*)\b#i` of an element node.
    pub fn element_name(&self) -> Option<Vec<u8>> {
        if self.node_type != Self::TYPE_ELEMENT {
            return None;
        }
        let s = &self.string;
        if s.first() != Some(&b'<') || !s.get(1).is_some_and(u8::is_ascii_alphabetic) {
            return None;
        }
        let length = s[2..]
            .iter()
            .take_while(|c| c.is_ascii_alphanumeric() || **c == b'-')
            .count();
        let mut end = 2 + length;
        // \b after the name: backtrack over trailing hyphens until a word boundary
        let is_word = |c: Option<&u8>| c.is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_');
        while end > 1 {
            if is_word(s.get(end - 1)) != is_word(s.get(end)) {
                return Some(s[1..end].to_vec());
            }
            end -= 1;
        }
        None
    }
}

/// `SimpleParser`.
pub struct SimpleParser {
    nodes: Vec<SimpleNode>,
}

impl SimpleParser {
    pub fn from_string(string: &[u8]) -> Self {
        let mut parser = Builder {
            nodes: Vec::new(),
            current_type: SimpleNode::TYPE_TEXT,
            current_data: Vec::new(),
            attribute: None,
        };
        parser.process(string);
        Self {
            nodes: parser.nodes,
        }
    }

    /// `getNodes(...$types)`: all nodes, or those of the types (reindexed).
    pub fn nodes(&self, types: &[u8]) -> Vec<&SimpleNode> {
        self.nodes
            .iter()
            .filter(|node| types.is_empty() || types.contains(&node.node_type))
            .collect()
    }

    pub fn all_nodes(&self) -> &[SimpleNode] {
        &self.nodes
    }

    pub fn first_node(&self, node_type: Option<u8>) -> Option<&SimpleNode> {
        self.nodes
            .iter()
            .find(|node| node_type.is_none_or(|t| t == node.node_type))
    }

    pub fn last_node(&self, node_type: Option<u8>) -> Option<&SimpleNode> {
        self.nodes
            .iter()
            .rev()
            .find(|node| node_type.is_none_or(|t| t == node.node_type))
    }
}

struct Builder {
    nodes: Vec<SimpleNode>,
    current_type: u8,
    current_data: Vec<u8>,
    attribute: Option<u8>,
}

impl Builder {
    fn process(&mut self, string: &[u8]) {
        let mut skip = 0;
        for (i, &character) in string.iter().enumerate() {
            if skip > 0 {
                skip -= 1;
                continue;
            }
            let rest = &string[i..];
            let in_text = self.current_type == SimpleNode::TYPE_TEXT;
            if character == b'<' && in_text && rest.starts_with(b"<![CDATA[") {
                self.next(SimpleNode::TYPE_CDATA);
                self.current_data.extend_from_slice(b"<![CDATA[");
                skip = 8;
            } else if character == b'<' && in_text && rest.starts_with(b"<!--") {
                self.next(SimpleNode::TYPE_COMMENT);
                self.current_data.extend_from_slice(b"<!--");
                skip = 3;
            } else if character == b'<' && in_text && starts_element(rest) {
                self.next(SimpleNode::TYPE_ELEMENT);
                self.current_data.push(character);
            } else if character == b']'
                && self.current_type == SimpleNode::TYPE_CDATA
                && rest.starts_with(b"]]>")
            {
                self.current_data.extend_from_slice(b"]]>");
                self.next(SimpleNode::TYPE_TEXT);
                skip = 2;
            } else if character == b'-'
                && self.current_type == SimpleNode::TYPE_COMMENT
                && rest.starts_with(b"-->")
            {
                self.current_data.extend_from_slice(b"-->");
                self.next(SimpleNode::TYPE_TEXT);
                skip = 2;
            } else if character == b'>'
                && self.current_type == SimpleNode::TYPE_ELEMENT
                && self.attribute.is_none()
            {
                self.current_data.push(character);
                self.next(SimpleNode::TYPE_TEXT);
            } else if (character == b'"' || character == b'\'')
                && self.current_type == SimpleNode::TYPE_ELEMENT
                && self.attribute.is_none()
            {
                self.attribute = Some(character);
                self.current_data.push(character);
            } else if (character == b'"' || character == b'\'')
                && self.current_type == SimpleNode::TYPE_ELEMENT
                && self.attribute == Some(character)
            {
                self.current_data.push(character);
                self.attribute = None;
            } else {
                self.current_data.push(character);
            }
        }
        if !self.current_data.is_empty() && self.current_type == SimpleNode::TYPE_TEXT {
            let index = self.nodes.len();
            self.nodes.push(SimpleNode {
                node_type: self.current_type,
                index,
                string: std::mem::take(&mut self.current_data),
            });
        }
    }

    fn next(&mut self, next_type: u8) {
        if !self.current_data.is_empty() {
            let index = self.nodes.len();
            self.nodes.push(SimpleNode {
                node_type: self.current_type,
                index,
                string: std::mem::take(&mut self.current_data),
            });
        }
        self.current_type = next_type;
        self.current_data.clear();
    }
}

/// `preg_match('#^</?[a-z]#i', substr($string, $i, 3))`.
fn starts_element(rest: &[u8]) -> bool {
    match rest.get(1) {
        Some(b'/') => rest.get(2).is_some_and(u8::is_ascii_alphabetic),
        Some(c) => c.is_ascii_alphabetic(),
        None => false,
    }
}
