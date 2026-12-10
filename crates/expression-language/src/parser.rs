//! `Parser`: precedence climbing over the token stream, with the nesting limits of Symfony 7.4.

use crate::lexer::{Kind, TokenStream, starts_like_name};
use crate::node::{Attribute, Node};
use crate::{Error, IGNORE_UNKNOWN_FUNCTIONS, IGNORE_UNKNOWN_VARIABLES, Value};

const MAX_NESTING_LEVEL: usize = 256;

const UNARY: [(&str, usize); 5] = [("not", 50), ("!", 50), ("-", 500), ("+", 500), ("~", 500)];

/// Operator, precedence and whether it is right-associative.
const BINARY: [(&str, usize, bool); 32] = [
    ("or", 10, false),
    ("||", 10, false),
    ("xor", 12, false),
    ("and", 15, false),
    ("&&", 15, false),
    ("|", 16, false),
    ("^", 17, false),
    ("&", 18, false),
    ("==", 20, false),
    ("===", 20, false),
    ("!=", 20, false),
    ("!==", 20, false),
    ("<", 20, false),
    (">", 20, false),
    (">=", 20, false),
    ("<=", 20, false),
    ("not in", 20, false),
    ("in", 20, false),
    ("contains", 20, false),
    ("starts with", 20, false),
    ("ends with", 20, false),
    ("matches", 20, false),
    ("..", 25, false),
    ("<<", 25, false),
    (">>", 25, false),
    ("+", 30, false),
    ("-", 30, false),
    ("~", 40, false),
    ("*", 60, false),
    ("/", 60, false),
    ("%", 60, false),
    ("**", 200, true),
];

pub(crate) struct Parser<'a> {
    stream: TokenStream,
    functions: &'a [Vec<u8>],
    names: &'a [Value],
    flags: u32,
    nesting_level: usize,
}

/// `Parser::parse()`. `names` must be sorted like `asort()` does in `ExpressionLanguage::parse()`.
pub(crate) fn parse(
    stream: TokenStream,
    functions: &[Vec<u8>],
    names: &[Value],
    flags: u32,
) -> Result<Node, Error> {
    let mut parser = Parser {
        stream,
        functions,
        names,
        flags,
        nesting_level: 0,
    };
    let node = parser.parse_expression(0)?;
    if !parser.stream.is_eof() {
        return Err(parser.unexpected_token());
    }
    if parser.stream.expression.len() >= MAX_NESTING_LEVEL && node.depth() > MAX_NESTING_LEVEL {
        return Err(parser.nested_too_deeply());
    }
    Ok(node)
}

impl Parser<'_> {
    fn error(&self, message: &[u8], cursor: usize) -> Error {
        Error::syntax(message, cursor, &self.stream.expression, None)
    }

    #[cold]
    #[inline(never)]
    fn invalid_hash_key(&self) -> Error {
        let token = self.stream.current();
        let message = [
            b"A hash key must be a quoted string, a number, a name, or an expression enclosed in parentheses (unexpected token \"".as_slice(),
            token.kind.as_str().as_bytes(),
            b"\" of value \"",
            &token.display(),
            b"\".",
        ]
        .concat();
        self.error(&message, token.cursor)
    }

    #[cold]
    #[inline(never)]
    fn unexpected_token(&self) -> Error {
        let token = self.stream.current();
        let message = [
            b"Unexpected token \"".as_slice(),
            token.kind.as_str().as_bytes(),
            b"\" of value \"",
            &token.display(),
            b"\".",
        ]
        .concat();
        self.error(&message, token.cursor)
    }

    #[cold]
    #[inline(never)]
    fn nested_too_deeply(&self) -> Error {
        let message = format!(
            "Expression is nested too deeply, the maximum nesting level is {MAX_NESTING_LEVEL}"
        );
        self.error(message.as_bytes(), self.stream.current().cursor)
    }

    fn enter_nesting_level(&mut self) -> Result<(), Error> {
        self.nesting_level += 1;
        if self.nesting_level > MAX_NESTING_LEVEL {
            return Err(self.nested_too_deeply());
        }
        Ok(())
    }

    fn current_is(&self, kind: Kind, value: &str) -> bool {
        self.stream.current().test(kind, Some(value))
    }

    fn parse_expression(&mut self, precedence: usize) -> Result<Node, Error> {
        let nesting_level = self.nesting_level;
        let result = self.parse_expression_at(precedence, nesting_level);
        self.nesting_level = nesting_level;
        result
    }

    fn parse_expression_at(
        &mut self,
        precedence: usize,
        nesting_level: usize,
    ) -> Result<Node, Error> {
        self.enter_nesting_level()?;
        let mut expr = self.get_primary()?;
        loop {
            let token = self.stream.current();
            if token.kind != Kind::Operator {
                break;
            }
            let Some(&(operator, operator_precedence, right)) =
                BINARY.iter().find(|(op, ..)| op.as_bytes() == token.text)
            else {
                break;
            };
            if operator_precedence < precedence {
                break;
            }
            self.enter_nesting_level()?;
            self.stream.next()?;
            let right_node = self.parse_expression(if right {
                operator_precedence
            } else {
                operator_precedence + 1
            })?;
            expr = Node::Binary {
                operator,
                left: Box::new(expr),
                right: Box::new(right_node),
            };
        }
        if precedence == 0 {
            self.nesting_level = nesting_level + 1;
            return self.parse_conditional_expression(expr);
        }
        Ok(expr)
    }

    fn get_primary(&mut self) -> Result<Node, Error> {
        let token = self.stream.current();
        if token.kind == Kind::Operator
            && let Some(&(operator, precedence)) =
                UNARY.iter().find(|(op, _)| op.as_bytes() == token.text)
        {
            self.stream.next()?;
            let node = self.parse_expression(precedence)?;
            return self.parse_postfix_expression(Node::Unary {
                operator,
                node: Box::new(node),
            });
        }
        if self.current_is(Kind::Punctuation, "(") {
            self.stream.next()?;
            let expr = self.parse_expression(0)?;
            self.stream.expect(
                Kind::Punctuation,
                Some(")"),
                Some("An opened parenthesis is not properly closed"),
            )?;
            return self.parse_postfix_expression(expr);
        }
        self.parse_primary_expression()
    }

    fn parse_conditional_expression(&mut self, mut expr: Node) -> Result<Node, Error> {
        while self.current_is(Kind::Punctuation, "??") {
            self.enter_nesting_level()?;
            self.stream.next()?;
            let right = self.parse_expression(0)?;
            expr.mark_null_coalesce();
            expr = Node::NullCoalesce {
                left: Box::new(expr),
                right: Box::new(right),
            };
        }
        while self.current_is(Kind::Punctuation, "?") {
            self.enter_nesting_level()?;
            self.stream.next()?;
            let (then, otherwise) = if !self.current_is(Kind::Punctuation, ":") {
                let then = self.parse_expression(0)?;
                let otherwise = if self.current_is(Kind::Punctuation, ":") {
                    self.stream.next()?;
                    self.parse_expression(0)?
                } else {
                    Node::constant(Value::Null)
                };
                (Some(Box::new(then)), otherwise)
            } else {
                self.stream.next()?;
                (None, self.parse_expression(0)?)
            };
            expr = Node::Conditional {
                condition: Box::new(expr),
                then,
                otherwise: Box::new(otherwise),
            };
        }
        Ok(expr)
    }

    fn parse_primary_expression(&mut self) -> Result<Node, Error> {
        let token = self.stream.current();
        let node = match token.kind {
            Kind::Name => match self.parse_name()? {
                Ok(node) => node,
                Err(constant) => return Ok(constant),
            },
            Kind::Number | Kind::String => {
                let constant = Node::constant(token.value());
                self.stream.next()?;
                return Ok(constant);
            }
            _ if token.test(Kind::Punctuation, Some("[")) => self.parse_array_expression()?,
            _ if token.test(Kind::Punctuation, Some("{")) => self.parse_hash_expression()?,
            _ => return Err(self.unexpected_token()),
        };
        self.parse_postfix_expression(node)
    }

    /// A name token: `Ok` for nodes that take postfix operators, `Err` for those that do not.
    fn parse_name(&mut self) -> Result<Result<Node, Node>, Error> {
        let cursor = self.stream.current().cursor;
        let name = self.stream.current().text.clone();
        self.stream.next()?;
        match name.as_slice() {
            b"true" | b"TRUE" => return Ok(Err(Node::constant(Value::Bool(true)))),
            b"false" | b"FALSE" => return Ok(Err(Node::constant(Value::Bool(false)))),
            b"null" | b"NULL" => return Ok(Err(Node::constant(Value::Null))),
            _ => {}
        }
        let next = self.stream.current();
        let text = String::from_utf8_lossy(&name).into_owned();
        // Upstream checks the value only, so a string token "(" also starts a call.
        if next.number.is_none() && next.kind != Kind::Eof && next.text == b"(" {
            if self.flags & IGNORE_UNKNOWN_FUNCTIONS == 0 && !self.functions.contains(&name) {
                return Err(self.unknown_function(&name, cursor));
            }
            return Ok(Ok(Node::Function {
                name: text,
                arguments: self.parse_arguments()?,
            }));
        }
        if self.flags & IGNORE_UNKNOWN_VARIABLES == 0
            && !self
                .names
                .iter()
                .any(|n| matches!(n, Value::String(s) if *s == name))
        {
            if self.current_is(Kind::Punctuation, "??") {
                return Ok(Err(Node::NullCoalescedName(text)));
            }
            return Err(self.unknown_variable(&name, cursor));
        }
        Ok(Ok(Node::Name(text)))
    }

    #[cold]
    #[inline(never)]
    fn unknown_function(&self, name: &[u8], cursor: usize) -> Error {
        let message = [b"The function \"".as_slice(), name, b"\" does not exist."].concat();
        Error::syntax(
            &message,
            cursor,
            &self.stream.expression,
            Some((name, self.functions)),
        )
    }

    #[cold]
    #[inline(never)]
    fn unknown_variable(&self, name: &[u8], cursor: usize) -> Error {
        let proposals: Vec<Vec<u8>> = self
            .names
            .iter()
            .map(|n| match n {
                Value::Int(i) => i.to_string().into_bytes(),
                Value::String(s) => s.clone(),
                _ => Vec::new(),
            })
            .collect();
        let message = [b"Variable \"".as_slice(), name, b"\" is not valid."].concat();
        Error::syntax(
            &message,
            cursor,
            &self.stream.expression,
            Some((name, &proposals)),
        )
    }

    fn parse_array_expression(&mut self) -> Result<Node, Error> {
        self.stream.expect(
            Kind::Punctuation,
            Some("["),
            Some("An array element was expected"),
        )?;
        let mut elements = Vec::new();
        while !self.current_is(Kind::Punctuation, "]") {
            if !elements.is_empty() {
                self.stream.expect(
                    Kind::Punctuation,
                    Some(","),
                    Some("An array element must be followed by a comma"),
                )?;
                if self.current_is(Kind::Punctuation, "]") {
                    break;
                }
            }
            let index = elements.len() as i64;
            elements.push((Node::constant(Value::Int(index)), self.parse_expression(0)?));
        }
        self.stream.expect(
            Kind::Punctuation,
            Some("]"),
            Some("An opened array is not properly closed"),
        )?;
        Ok(Node::Array(elements))
    }

    fn parse_hash_expression(&mut self) -> Result<Node, Error> {
        self.stream.expect(
            Kind::Punctuation,
            Some("{"),
            Some("A hash element was expected"),
        )?;
        let mut elements = Vec::new();
        while !self.current_is(Kind::Punctuation, "}") {
            if !elements.is_empty() {
                self.stream.expect(
                    Kind::Punctuation,
                    Some(","),
                    Some("A hash value must be followed by a comma"),
                )?;
                if self.current_is(Kind::Punctuation, "}") {
                    break;
                }
            }
            let current = self.stream.current();
            let key = match current.kind {
                Kind::String | Kind::Name | Kind::Number => {
                    let key = Node::constant(current.value());
                    self.stream.next()?;
                    key
                }
                _ if current.test(Kind::Punctuation, Some("(")) => self.parse_expression(0)?,
                _ => return Err(self.invalid_hash_key()),
            };
            self.stream.expect(
                Kind::Punctuation,
                Some(":"),
                Some("A hash key must be followed by a colon (:)"),
            )?;
            let value = self.parse_expression(0)?;
            elements.push((key, value));
        }
        self.stream.expect(
            Kind::Punctuation,
            Some("}"),
            Some("An opened hash is not properly closed"),
        )?;
        Ok(Node::Array(elements))
    }

    fn parse_postfix_expression(&mut self, mut node: Node) -> Result<Node, Error> {
        loop {
            let token = self.stream.current();
            if token.kind != Kind::Punctuation {
                break;
            }
            if token.text == b"." || token.text == b"?." {
                self.enter_nesting_level()?;
                let null_safe = self.stream.current().text == b"?.";
                self.stream.next()?;
                let token = self.stream.current().clone();
                self.stream.next()?;
                if token.kind != Kind::Name
                    && (token.kind != Kind::Operator || !starts_like_name(&token.text))
                {
                    return Err(self.error(b"Expected name.", token.cursor));
                }
                let name = String::from_utf8_lossy(&token.display()).into_owned();
                let attribute = if self.current_is(Kind::Punctuation, "(") {
                    Attribute::Method {
                        name,
                        null_safe,
                        arguments: self.parse_arguments()?,
                    }
                } else {
                    Attribute::Property { name, null_safe }
                };
                node = Node::GetAttr {
                    node: Box::new(node),
                    attribute,
                    null_coalesce: false,
                };
            } else if token.text == b"[" {
                self.enter_nesting_level()?;
                self.stream.next()?;
                let item = self.parse_expression(0)?;
                self.stream.expect(Kind::Punctuation, Some("]"), None)?;
                node = Node::GetAttr {
                    node: Box::new(node),
                    attribute: Attribute::Item(Box::new(item)),
                    null_coalesce: false,
                };
            } else {
                break;
            }
        }
        Ok(node)
    }

    fn parse_arguments(&mut self) -> Result<Vec<Node>, Error> {
        self.stream.expect(
            Kind::Punctuation,
            Some("("),
            Some("A list of arguments must begin with an opening parenthesis"),
        )?;
        let mut arguments = Vec::new();
        while !self.current_is(Kind::Punctuation, ")") {
            if !arguments.is_empty() {
                self.stream.expect(
                    Kind::Punctuation,
                    Some(","),
                    Some("Arguments must be separated by a comma"),
                )?;
            }
            arguments.push(self.parse_expression(0)?);
        }
        self.stream.expect(
            Kind::Punctuation,
            Some(")"),
            Some("A list of arguments must be closed by a parenthesis"),
        )?;
        Ok(arguments)
    }
}
