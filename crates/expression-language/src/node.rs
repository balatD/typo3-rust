//! The node tree of `Symfony\Component\ExpressionLanguage\Node`, and `Node::dump()`.

use indexmap::IndexMap;

use crate::error::Warnings;
use crate::php;
use crate::{Key, Value};

#[derive(Clone, Debug)]
pub(crate) enum Scalar {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    String(Vec<u8>),
}

impl Scalar {
    pub(crate) fn to_value(&self) -> Value {
        match self {
            Scalar::Null => Value::Null,
            Scalar::Bool(b) => Value::Bool(*b),
            Scalar::Int(i) => Value::Int(*i),
            Scalar::Float(f) => Value::Float(*f),
            Scalar::String(s) => Value::String(s.clone()),
        }
    }

    fn from_value(value: Value) -> Self {
        match value {
            Value::Bool(b) => Scalar::Bool(b),
            Value::Int(i) => Scalar::Int(i),
            Value::Float(f) => Scalar::Float(f),
            Value::String(s) => Scalar::String(s),
            _ => Scalar::Null,
        }
    }
}

#[derive(Debug)]
pub(crate) enum Node {
    Constant(Scalar),
    Name(String),
    /// An unknown name followed by `??`.
    NullCoalescedName(String),
    Unary {
        operator: &'static str,
        node: Box<Node>,
    },
    Binary {
        operator: &'static str,
        left: Box<Node>,
        right: Box<Node>,
    },
    /// `then` is `None` for `a ?: b`, which reuses the condition.
    Conditional {
        condition: Box<Node>,
        then: Option<Box<Node>>,
        otherwise: Box<Node>,
    },
    NullCoalesce {
        left: Box<Node>,
        right: Box<Node>,
    },
    Function {
        name: String,
        arguments: Vec<Node>,
    },
    /// `null_coalesce` is set on the access chain on the left of `??`.
    GetAttr {
        node: Box<Node>,
        attribute: Attribute,
        null_coalesce: bool,
    },
    /// Key and value nodes; list elements get constant integer keys.
    Array(Vec<(Node, Node)>),
}

#[derive(Debug)]
pub(crate) enum Attribute {
    Property {
        name: String,
        null_safe: bool,
    },
    Method {
        name: String,
        null_safe: bool,
        arguments: Vec<Node>,
    },
    Item(Box<Node>),
}

impl Node {
    pub(crate) fn constant(value: Value) -> Self {
        Node::Constant(Scalar::from_value(value))
    }

    /// `NullCoalesceNode::addNullCoalesceAttributeToGetAttrNodes()`.
    pub(crate) fn mark_null_coalesce(&mut self) {
        if let Node::GetAttr {
            node,
            attribute,
            null_coalesce,
        } = self
        {
            *null_coalesce = true;
            node.mark_null_coalesce();
            if let Attribute::Item(item) = attribute {
                item.mark_null_coalesce();
            }
        }
    }

    /// The depth of the upstream node tree, whose argument lists and attribute names are nodes too.
    pub(crate) fn depth(&self) -> usize {
        let mut max = 0;
        let mut stack = vec![(self, 1)];
        while let Some((node, depth)) = stack.pop() {
            max = max.max(depth);
            match node {
                Node::Constant(_) | Node::Name(_) | Node::NullCoalescedName(_) => {}
                Node::Unary { node, .. } => stack.push((node, depth + 1)),
                Node::Binary { left, right, .. }
                | Node::NullCoalesce { left, right }
                | Node::Conditional {
                    condition: left,
                    otherwise: right,
                    then: None,
                } => stack.extend([(&**left, depth + 1), (&**right, depth + 1)]),
                Node::Conditional {
                    condition,
                    then: Some(then),
                    otherwise,
                } => stack.extend([
                    (&**condition, depth + 1),
                    (&**then, depth + 1),
                    (&**otherwise, depth + 1),
                ]),
                Node::Function { arguments, .. } => {
                    max = max.max(depth + 1);
                    stack.extend(arguments.iter().map(|a| (a, depth + 2)));
                }
                Node::GetAttr {
                    node, attribute, ..
                } => {
                    max = max.max(depth + 1);
                    stack.push((node, depth + 1));
                    match attribute {
                        Attribute::Property { .. } => {}
                        Attribute::Method { arguments, .. } => {
                            if !arguments.is_empty() {
                                max = max.max(depth + 2);
                            }
                            stack.extend(arguments.iter().map(|a| (a, depth + 2)));
                        }
                        Attribute::Item(item) => stack.push((item, depth + 1)),
                    }
                }
                Node::Array(elements) => {
                    for (key, value) in elements {
                        stack.extend([(key, depth + 1), (value, depth + 1)]);
                    }
                }
            }
        }
        max
    }

    /// `Node::dump()`.
    pub(crate) fn dump(&self, out: &mut Vec<u8>, w: &mut Warnings) {
        match self {
            Node::Constant(scalar) => dump_scalar(scalar, out),
            Node::Name(name) => out.extend_from_slice(name.as_bytes()),
            Node::NullCoalescedName(name) => {
                out.extend_from_slice(name.as_bytes());
                out.extend_from_slice(b" ?? null");
            }
            Node::Unary { operator, node } => {
                out.push(b'(');
                out.extend_from_slice(operator.as_bytes());
                out.push(b' ');
                node.dump(out, w);
                out.push(b')');
            }
            Node::Binary {
                operator,
                left,
                right,
            } => {
                out.push(b'(');
                left.dump(out, w);
                out.push(b' ');
                out.extend_from_slice(operator.as_bytes());
                out.push(b' ');
                right.dump(out, w);
                out.push(b')');
            }
            Node::Conditional {
                condition,
                then,
                otherwise,
            } => {
                out.push(b'(');
                condition.dump(out, w);
                match then {
                    Some(then) => {
                        out.extend_from_slice(b" ? ");
                        then.dump(out, w);
                        out.extend_from_slice(b" : ");
                    }
                    None => out.extend_from_slice(b" ?: "),
                }
                otherwise.dump(out, w);
                out.push(b')');
            }
            Node::NullCoalesce { left, right } => {
                out.push(b'(');
                left.dump(out, w);
                out.extend_from_slice(b") ?? (");
                right.dump(out, w);
                out.push(b')');
            }
            Node::Function { name, arguments } => {
                out.extend_from_slice(name.as_bytes());
                out.push(b'(');
                dump_list(arguments, out, w);
                out.push(b')');
            }
            Node::GetAttr {
                node, attribute, ..
            } => {
                node.dump(out, w);
                match attribute {
                    Attribute::Property { name, null_safe } => {
                        out.extend_from_slice(if *null_safe { b"?." } else { b"." });
                        out.extend_from_slice(name.as_bytes());
                    }
                    Attribute::Method {
                        name,
                        null_safe,
                        arguments,
                    } => {
                        out.extend_from_slice(if *null_safe { b"?." } else { b"." });
                        out.extend_from_slice(name.as_bytes());
                        out.push(b'(');
                        dump_list(arguments, out, w);
                        out.push(b')');
                    }
                    Attribute::Item(item) => {
                        out.push(b'[');
                        item.dump(out, w);
                        out.push(b']');
                    }
                }
            }
            Node::Array(elements) => dump_array(elements, out, w),
        }
    }

    fn take_children(&mut self, stack: &mut Vec<Node>) {
        let mut take = |node: &mut Box<Node>| {
            stack.push(std::mem::replace(&mut **node, Node::Constant(Scalar::Null)));
        };
        match self {
            Node::Constant(_) | Node::Name(_) | Node::NullCoalescedName(_) => {}
            Node::Unary { node, .. } => take(node),
            Node::Binary { left, right, .. } | Node::NullCoalesce { left, right } => {
                take(left);
                take(right);
            }
            Node::Conditional {
                condition,
                then,
                otherwise,
            } => {
                take(condition);
                if let Some(then) = then {
                    take(then);
                }
                take(otherwise);
            }
            Node::GetAttr {
                node, attribute, ..
            } => {
                take(node);
                match attribute {
                    Attribute::Property { .. } => {}
                    Attribute::Method { arguments, .. } => stack.append(arguments),
                    Attribute::Item(item) => take(item),
                }
            }
            Node::Function { arguments, .. } => stack.append(arguments),
            Node::Array(elements) => {
                for (key, value) in elements.drain(..) {
                    stack.extend([key, value]);
                }
            }
        }
    }
}

impl Drop for Node {
    /// Iterative, as trees deeper than the stack allows exist until the depth check rejects them.
    fn drop(&mut self) {
        let mut stack = Vec::new();
        self.take_children(&mut stack);
        while let Some(mut node) = stack.pop() {
            node.take_children(&mut stack);
        }
    }
}

fn dump_scalar(scalar: &Scalar, out: &mut Vec<u8>) {
    match scalar {
        Scalar::Null => out.extend_from_slice(b"null"),
        Scalar::Bool(true) => out.extend_from_slice(b"true"),
        Scalar::Bool(false) => out.extend_from_slice(b"false"),
        Scalar::Int(i) => out.extend_from_slice(&php::int_to_string(*i)),
        Scalar::Float(f) => out.extend_from_slice(php::float_to_string(*f).as_bytes()),
        Scalar::String(s) if php::is_numeric(s).is_some() => out.extend_from_slice(s),
        Scalar::String(s) => {
            out.push(b'"');
            php::add_c_slashes(s, out);
            out.push(b'"');
        }
    }
}

fn dump_list(nodes: &[Node], out: &mut Vec<u8>, w: &mut Warnings) {
    for (i, node) in nodes.iter().enumerate() {
        if i > 0 {
            out.extend_from_slice(b", ");
        }
        node.dump(out, w);
    }
}

/// `ArrayNode::toArray()`: keys are read from the `value` attribute, which only constants have.
fn dump_array(elements: &[(Node, Node)], out: &mut Vec<u8>, w: &mut Warnings) {
    let mut entries: IndexMap<Key, &Node> = IndexMap::new();
    for (key, value) in elements {
        let key = match key {
            Node::Constant(scalar) => {
                php::array_key(&scalar.to_value(), w).unwrap_or(Key::String(Vec::new()))
            }
            _ => {
                w.warning("Undefined array key \"value\"");
                Key::String(Vec::new())
            }
        };
        entries.insert(key, value);
    }
    let is_list = entries
        .keys()
        .enumerate()
        .all(|(i, key)| *key == Key::Int(i as i64));
    out.push(if is_list { b'[' } else { b'{' });
    for (i, (key, value)) in entries.iter().enumerate() {
        if i > 0 {
            out.extend_from_slice(b", ");
        }
        if !is_list {
            dump_scalar(&Scalar::from_value(key.to_value()), out);
            out.extend_from_slice(b": ");
        }
        value.dump(out, w);
    }
    out.push(if is_list { b']' } else { b'}' });
}
