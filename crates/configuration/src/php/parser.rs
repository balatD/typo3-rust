//! The statements of a PHP file. Statements the configuration has no counterpart for, such as
//! `switch`, are only delimited.

use std::rc::Rc;

use super::lexer::{Part as TokenPart, Token, tokens};
use super::{Span, Unsupported};

/// How deep expressions and statements may be nested, and how many operators one may have.
const DEPTH: usize = 100;

#[derive(Debug, Clone, PartialEq)]
pub struct Expression {
    pub kind: Kind,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Int(i64),
    Float(f64),
    String(String),
    Template(Vec<Part>),
    Array(Vec<Item>),
    Variable(String),
    Constant(String),
    ClassConstant(Box<Class>, String),
    Property(Box<Expression>, String),
    Index(Box<Expression>, Option<Box<Expression>>),
    Binary(&'static str, Box<Expression>, Box<Expression>),
    Unary(&'static str, Box<Expression>),
    /// `(int)` and others, with the name in lower case
    Cast(String, Box<Expression>),
    Ternary(Box<Expression>, Option<Box<Expression>>, Box<Expression>),
    Call(Box<Callee>, Vec<Argument>),
    StaticCall(Box<Class>, String, Vec<Argument>),
    MethodCall(Box<Expression>, String, Vec<Argument>),
    New(Box<Class>, Vec<Argument>),
    Closure(Rc<Closure>),
    Assign(Box<Expression>, Box<Expression>),
    /// `+=` and others, with the operator without `=`
    AssignOperator(&'static str, Box<Expression>, Box<Expression>),
    Isset(Vec<Expression>),
    Empty(Box<Expression>),
    Exit,
    /// Something that is never understood
    Other,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    Text(String),
    Code(Expression),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Class {
    /// The resolved name; `self`, `static` and `parent` as they are
    Name(String),
    Expression(Expression),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Callee {
    /// The name of the function in lower case
    Name(String),
    Expression(Expression),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub key: Option<Expression>,
    pub value: Expression,
    pub is_reference: bool,
    pub is_spread: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Argument {
    pub name: Option<String>,
    pub value: Expression,
    pub is_spread: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Closure {
    pub parameters: Vec<Parameter>,
    /// The name and whether it is a reference
    pub uses: Vec<(String, bool)>,
    pub body: Vec<Statement>,
    pub returns_reference: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Parameter {
    pub name: String,
    pub default: Option<Expression>,
    /// The resolved names of the type
    pub types: Vec<String>,
    pub is_reference: bool,
    pub is_variadic: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Statement {
    pub kind: StatementKind,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum StatementKind {
    Expression(Expression),
    Return(Option<Expression>),
    If {
        condition: Expression,
        then: Vec<Statement>,
        /// `elseif` is an `if` in here
        otherwise: Vec<Statement>,
    },
    Foreach {
        values: Expression,
        /// Key and value, `None` when they are no simple variables
        variables: Option<(Option<String>, String)>,
        body: Vec<Statement>,
    },
    Unset(Vec<Expression>),
    Class(ClassDeclaration),
    Other,
}

/// A class, interface, trait or enum, with what configuration can refer to.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ClassDeclaration {
    /// The complete name
    pub name: String,
    pub line: usize,
    pub is_abstract: bool,
    pub is_enum: bool,
    pub is_class: bool,
    pub parent: Option<String>,
    pub interfaces: Vec<String>,
    pub traits: Vec<String>,
    pub attributes: Vec<Attribute>,
    /// With the cases of an enum
    pub constants: Vec<Constant>,
    pub methods: Vec<Method>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Constant {
    pub name: String,
    /// `None` for a case without value
    pub value: Option<Expression>,
    pub is_case: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Attribute {
    pub name: String,
    pub arguments: Vec<Argument>,
    pub line: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Method {
    pub name: String,
    pub parameters: Vec<Parameter>,
    pub attributes: Vec<Attribute>,
}

pub fn parse(source: &str) -> Result<Vec<Statement>, Unsupported> {
    let mut parser = Parser {
        tokens: tokens(source)?,
        at: 0,
        depth: 0,
        names: Names::default(),
    };
    let mut statements = Vec::new();
    while *parser.token() != Token::End {
        statements.extend(parser.statement()?);
    }
    Ok(statements)
}

/// The namespace and what `use` imports.
#[derive(Default, Clone)]
struct Names {
    namespace: String,
    /// The short names and what they stand for
    classes: Vec<(String, String)>,
    functions: Vec<(String, String)>,
    constants: Vec<(String, String)>,
}

fn imported<'a>(imports: &'a [(String, String)], name: &str) -> Option<&'a str> {
    let mut imports = imports.iter();
    let import = imports.find(|(alias, _)| alias.eq_ignore_ascii_case(name));
    import.map(|(_, name)| name.as_str())
}

impl Names {
    fn class(&self, name: &str) -> String {
        if let Some(name) = name.strip_prefix('\\') {
            return name.to_string();
        }
        let mut special = ["self", "static", "parent"].into_iter();
        if let Some(name) = special.find(|special| special.eq_ignore_ascii_case(name)) {
            return name.to_string();
        }
        let (first, rest) = name.split_once('\\').unwrap_or((name, ""));
        if first.eq_ignore_ascii_case("namespace") && !rest.is_empty() {
            return self.own(rest);
        }
        match imported(&self.classes, first) {
            Some(name) if rest.is_empty() => name.to_string(),
            Some(name) => format!("{name}\\{rest}"),
            None => self.own(name),
        }
    }

    fn own(&self, name: &str) -> String {
        if self.namespace.is_empty() {
            return name.to_string();
        }
        format!("{}\\{name}", self.namespace)
    }

    /// A function or constant. A short name stands for the global one, as no file of a
    /// configuration declares others.
    fn global(&self, name: &str, imports: &[(String, String)]) -> String {
        match name.strip_prefix('\\') {
            Some(name) => name.to_string(),
            None if name.contains('\\') => self.class(name),
            None => imported(imports, name).unwrap_or(name).to_string(),
        }
    }
}

struct Parser {
    /// The last one is `Token::End`
    tokens: Vec<(Token, Span)>,
    at: usize,
    depth: usize,
    names: Names,
}

/// The binding strength of a binary operator, and whether it groups to the right.
fn precedence(operator: &str) -> Option<(u8, bool)> {
    Some(match operator {
        "or" => (1, false),
        "xor" => (2, false),
        "and" => (3, false),
        "?" => (5, false),
        "??" => (6, true),
        "||" => (7, false),
        "&&" => (8, false),
        "|" => (9, false),
        "^" => (10, false),
        "&" => (11, false),
        "==" | "!=" | "<>" | "===" | "!==" | "<=>" => (EQUALITY, false),
        "<" | "<=" | ">" | ">=" => (COMPARISON, false),
        "|>" => (14, false),
        "." => (15, false),
        "<<" | ">>" => (16, false),
        "+" | "-" => (17, false),
        "*" | "/" | "%" => (18, false),
        "instanceof" => (20, false),
        "**" => (22, true),
        _ => return None,
    })
}
/// The right side of an assignment
const ASSIGNED: u8 = 4;
const EQUALITY: u8 = 12;
const COMPARISON: u8 = 13;
/// Of `!`
const NOT: u8 = 19;
/// Of `-`, `(int)` and other operators before a value
const PREFIX: u8 = 21;

const CASTS: [&str; 13] = [
    "int", "integer", "bool", "boolean", "float", "double", "real", "string", "binary", "array",
    "object", "unset", "void",
];

/// Words before an expression that is never understood.
const CODE: [&str; 8] = [
    "print",
    "include",
    "include_once",
    "require",
    "require_once",
    "throw",
    "yield",
    "clone",
];

const MODIFIERS: [&str; 8] = [
    "public",
    "protected",
    "private",
    "static",
    "abstract",
    "final",
    "readonly",
    "var",
];

impl Parser {
    fn token(&self) -> &Token {
        self.token_after(0)
    }

    fn token_after(&self, offset: usize) -> &Token {
        &self.tokens[(self.at + offset).min(self.tokens.len() - 1)].0
    }

    fn span(&self) -> Span {
        self.tokens[self.at].1
    }

    /// The place from `start` to the token before this one.
    fn since(&self, start: Span) -> Span {
        let end = self.tokens[self.at.saturating_sub(1)].1.end;
        Span {
            end: end.max(start.start),
            ..start
        }
    }

    fn next(&mut self) -> Token {
        let token = self.token().clone();
        self.at = (self.at + 1).min(self.tokens.len() - 1);
        token
    }

    fn is(&self, symbol: &str) -> bool {
        matches!(self.token(), Token::Symbol(token) if *token == symbol)
    }

    fn is_word(&self, word: &str) -> bool {
        matches!(self.token(), Token::Name(name) if name.eq_ignore_ascii_case(word))
    }

    fn accept(&mut self, symbol: &str) -> bool {
        let is = self.is(symbol);
        if is {
            self.next();
        }
        is
    }

    fn accept_word(&mut self, word: &str) -> bool {
        let is = self.is_word(word);
        if is {
            self.next();
        }
        is
    }

    fn expect(&mut self, symbol: &str) -> Result<(), Unsupported> {
        if self.accept(symbol) {
            return Ok(());
        }
        Err(self.error(format!(
            "syntax that is not understood, \"{symbol}\" is missing"
        )))
    }

    fn error(&self, reason: impl Into<String>) -> Unsupported {
        Unsupported::new(self.span(), reason)
    }

    fn name(&mut self) -> Result<String, Unsupported> {
        match self.token().clone() {
            Token::Name(name) => {
                self.next();
                Ok(name)
            }
            _ => Err(self.error("syntax that is not understood, a name is missing")),
        }
    }

    fn variable(&mut self) -> Result<String, Unsupported> {
        match self.token().clone() {
            Token::Variable(name) => {
                self.next();
                Ok(name)
            }
            _ => Err(self.error("syntax that is not understood, a variable is missing")),
        }
    }

    /// Entries with commas between them, up to the closing bracket.
    fn list<T>(
        &mut self,
        end: &str,
        mut entry: impl FnMut(&mut Self) -> Result<T, Unsupported>,
    ) -> Result<Vec<T>, Unsupported> {
        let mut entries = Vec::new();
        while !self.accept(end) {
            entries.push(entry(self)?);
            if !self.is(end) {
                self.expect(",")?;
            }
        }
        Ok(entries)
    }

    fn deeper<T>(
        &mut self,
        parse: impl FnOnce(&mut Self) -> Result<T, Unsupported>,
    ) -> Result<T, Unsupported> {
        self.check_depth(0)?;
        self.depth += 1;
        let result = parse(self);
        self.depth -= 1;
        result
    }

    fn check_depth(&self, more: usize) -> Result<(), Unsupported> {
        if self.depth + more >= DEPTH {
            return Err(self.error("nested too deeply"));
        }
        Ok(())
    }

    // Statements

    /// `None` for one without effect.
    fn statement(&mut self) -> Result<Option<Statement>, Unsupported> {
        let start = self.span();
        let kind = self.deeper(Self::statement_kind)?;
        Ok(kind.map(|kind| Statement {
            kind,
            span: self.since(start),
        }))
    }

    fn statement_kind(&mut self) -> Result<Option<StatementKind>, Unsupported> {
        if self.accept(";") {
            return Ok(None);
        }
        if let Some(class) = self.class_declaration()? {
            return Ok(Some(StatementKind::Class(class)));
        }
        let word = match self.token() {
            Token::Name(name) => name.to_ascii_lowercase(),
            _ => String::new(),
        };
        let is_named = matches!(self.token_after(1), Token::Name(_));
        Ok(Some(match word.as_str() {
            "namespace" => {
                self.next();
                self.names = Names {
                    namespace: self.name()?,
                    ..Names::default()
                };
                self.expect(";")?;
                return Ok(None);
            }
            "use" => {
                self.imports()?;
                return Ok(None);
            }
            "declare" => {
                self.next();
                self.skip_group()?;
                self.expect(";")?;
                return Ok(None);
            }
            "return" => {
                self.next();
                let has_value = !self.is(";") && *self.token() != Token::End;
                let value = has_value.then(|| self.expression()).transpose()?;
                self.end_of_statement()?;
                StatementKind::Return(value)
            }
            "if" => self.if_statement()?,
            "foreach" => self.foreach_statement()?,
            "unset" => {
                self.next();
                self.expect("(")?;
                let variables = self.list(")", Self::expression)?;
                self.end_of_statement()?;
                StatementKind::Unset(variables)
            }
            "while" | "for" | "switch" => {
                self.next();
                self.skip_group()?;
                self.skip_body()?;
                StatementKind::Other
            }
            "do" => {
                self.next();
                self.skip_body()?;
                self.skip_statement()?;
                StatementKind::Other
            }
            "try" => {
                self.next();
                self.skip_group()?;
                while self.accept_word("catch") || self.accept_word("finally") {
                    while !self.is("{") {
                        self.skip_token()?;
                    }
                    self.skip_group()?;
                }
                StatementKind::Other
            }
            "function" if is_named => {
                while !self.is("{") {
                    self.skip_token()?;
                }
                self.skip_group()?;
                StatementKind::Other
            }
            "echo" | "global" | "const" | "goto" | "break" | "continue" => {
                self.skip_statement()?;
                StatementKind::Other
            }
            "static" if matches!(self.token_after(1), Token::Variable(_)) => {
                self.skip_statement()?;
                StatementKind::Other
            }
            _ if self.is("{") => {
                self.skip_group()?;
                StatementKind::Other
            }
            _ if *self.token() == Token::Html => {
                self.next();
                StatementKind::Other
            }
            _ => {
                let expression = self.expression()?;
                self.end_of_statement()?;
                StatementKind::Expression(expression)
            }
        }))
    }

    fn end_of_statement(&mut self) -> Result<(), Unsupported> {
        if *self.token() == Token::End {
            return Ok(());
        }
        self.expect(";")
    }

    fn skip_statement(&mut self) -> Result<(), Unsupported> {
        while !self.is(";") {
            self.skip_token()?;
        }
        self.next();
        Ok(())
    }

    fn skip_body(&mut self) -> Result<(), Unsupported> {
        self.body().map(|_| ())
    }

    /// Skips a token, or all up to the bracket that closes this one.
    fn skip_token(&mut self) -> Result<(), Unsupported> {
        match self.token() {
            Token::Symbol("(" | "[" | "{" | "#[") => self.skip_group(),
            Token::Symbol(")" | "]" | "}") | Token::End => {
                Err(self.error("syntax that is not understood, brackets do not match"))
            }
            _ => {
                self.next();
                Ok(())
            }
        }
    }

    fn skip_group(&mut self) -> Result<(), Unsupported> {
        let mut closing = Vec::new();
        loop {
            match self.token() {
                Token::Symbol("(") => closing.push(")"),
                Token::Symbol("[" | "#[") => closing.push("]"),
                Token::Symbol("{") => closing.push("}"),
                Token::Symbol(symbol @ (")" | "]" | "}")) if closing.last() == Some(symbol) => {
                    closing.pop();
                }
                Token::Symbol(")" | "]" | "}") | Token::End => {
                    return Err(self.error("syntax that is not understood, brackets do not match"));
                }
                _ if closing.is_empty() => {
                    return Err(self.error("syntax that is not understood, a bracket is missing"));
                }
                _ => {}
            }
            self.next();
            if closing.is_empty() {
                return Ok(());
            }
        }
    }

    /// A block, or a single statement.
    fn body(&mut self) -> Result<Vec<Statement>, Unsupported> {
        if self.is(":") {
            return Err(self.error("no counterpart for a statement without braces"));
        }
        if !self.is("{") {
            return Ok(self.statement()?.into_iter().collect());
        }
        self.block()
    }

    fn block(&mut self) -> Result<Vec<Statement>, Unsupported> {
        self.expect("{")?;
        let mut statements = Vec::new();
        while !self.accept("}") {
            if *self.token() == Token::End {
                return Err(self.error("syntax that is not understood, \"}\" is missing"));
            }
            // The labels of a `switch`, whose statements are not looked at
            if self.is_word("case") || self.is_word("default") {
                while !self.is(":") && !self.is(";") {
                    self.skip_token()?;
                }
                self.next();
                continue;
            }
            statements.extend(self.statement()?);
        }
        Ok(statements)
    }

    fn if_statement(&mut self) -> Result<StatementKind, Unsupported> {
        self.next();
        self.expect("(")?;
        let condition = self.expression()?;
        self.expect(")")?;
        let then = self.body()?;
        let start = self.span();
        let otherwise = if self.is_word("elseif") {
            let kind = self.deeper(Self::if_statement)?;
            let span = self.since(start);
            vec![Statement { kind, span }]
        } else if self.accept_word("else") {
            self.body()?
        } else {
            Vec::new()
        };
        Ok(StatementKind::If {
            condition,
            then,
            otherwise,
        })
    }

    fn foreach_statement(&mut self) -> Result<StatementKind, Unsupported> {
        self.next();
        self.expect("(")?;
        let values = self.expression()?;
        if !self.accept_word("as") {
            return Err(self.error("syntax that is not understood, \"as\" is missing"));
        }
        let end = Token::Symbol(")");
        let variables = match (self.token(), self.token_after(1), self.token_after(2)) {
            (Token::Variable(value), next, _) if *next == end => Some((None, value.clone())),
            (Token::Variable(key), Token::Symbol("=>"), Token::Variable(value))
                if *self.token_after(3) == end =>
            {
                Some((Some(key.clone()), value.clone()))
            }
            _ => None,
        };
        while !self.is(")") {
            self.skip_token()?;
        }
        self.next();
        Ok(StatementKind::Foreach {
            values,
            variables,
            body: self.body()?,
        })
    }

    fn imports(&mut self) -> Result<(), Unsupported> {
        self.next();
        let kind = self.import_kind();
        loop {
            let name = self.name()?.trim_start_matches('\\').to_string();
            // `use Vendor\{A, function b as c};`
            if self.accept("\\") {
                self.expect("{")?;
                self.list("}", |parser| {
                    let kind = kind.or(parser.import_kind());
                    let part = parser.name()?;
                    parser.import(kind, format!("{name}\\{part}"))
                })?;
            } else {
                self.import(kind, name)?;
            }
            if !self.accept(",") {
                return self.end_of_statement();
            }
        }
    }

    fn import_kind(&mut self) -> Option<&'static str> {
        let mut kinds = ["function", "const"].into_iter();
        kinds.find(|kind| self.accept_word(kind))
    }

    fn import(&mut self, kind: Option<&str>, name: String) -> Result<(), Unsupported> {
        let alias = if self.accept_word("as") {
            self.name()?
        } else {
            name.rsplit('\\').next().unwrap_or_default().to_string()
        };
        let imports = match kind {
            Some("function") => &mut self.names.functions,
            Some(_) => &mut self.names.constants,
            None => &mut self.names.classes,
        };
        imports.push((alias, name));
        Ok(())
    }

    // Classes

    fn class_declaration(&mut self) -> Result<Option<ClassDeclaration>, Unsupported> {
        let start = self.at;
        while self.is("#[") {
            self.skip_group()?;
        }
        while ["abstract", "final", "readonly"]
            .iter()
            .any(|word| self.is_word(word))
        {
            self.next();
        }
        let mut kinds = ["class", "interface", "trait", "enum"].into_iter();
        let kind = kinds.find(|kind| self.is_word(kind));
        let is_named = matches!(self.token_after(1), Token::Name(_));
        self.at = start;
        let Some(kind) = kind.filter(|_| is_named) else {
            return Ok(None);
        };
        let mut class = ClassDeclaration {
            is_enum: kind == "enum",
            is_class: kind == "class",
            attributes: self.attributes()?,
            line: self.span().line,
            ..ClassDeclaration::default()
        };
        while !self.accept_word(kind) {
            class.is_abstract |= self.is_word("abstract");
            self.next();
        }
        let name = self.name()?;
        class.name = self.names.own(&name);
        if self.accept(":") {
            self.types()?;
        }
        for word in ["extends", "implements"] {
            if !self.accept_word(word) {
                continue;
            }
            loop {
                let name = self.name()?;
                let name = self.names.class(&name);
                if word == "extends" && class.is_class {
                    class.parent = Some(name);
                } else {
                    class.interfaces.push(name);
                }
                if !self.accept(",") {
                    break;
                }
            }
        }
        self.expect("{")?;
        while !self.accept("}") {
            self.member(&mut class)?;
        }
        Ok(Some(class))
    }

    fn member(&mut self, class: &mut ClassDeclaration) -> Result<(), Unsupported> {
        let attributes = self.attributes()?;
        if self.accept_word("use") {
            loop {
                let name = self.name()?;
                class.traits.push(self.names.class(&name));
                if !self.accept(",") {
                    break;
                }
            }
            return if self.is("{") {
                self.skip_group()
            } else {
                self.expect(";")
            };
        }
        if self.accept_word("case") {
            let name = self.name()?;
            let value = self.accept("=").then(|| self.expression()).transpose()?;
            class.constants.push(Constant {
                name,
                value,
                is_case: true,
            });
            return self.expect(";");
        }
        self.skip_modifiers()?;
        if self.accept_word("const") {
            // `const string NAME = …`
            while *self.token_after(1) != Token::Symbol("=") {
                self.skip_token()?;
            }
            loop {
                let name = self.name()?;
                self.expect("=")?;
                class.constants.push(Constant {
                    name,
                    value: Some(self.expression()?),
                    is_case: false,
                });
                if !self.accept(",") {
                    return self.expect(";");
                }
            }
        }
        if self.accept_word("function") {
            self.accept("&");
            let name = self.name()?;
            let parameters = self.parameters()?;
            while !self.is("{") && !self.is(";") {
                self.skip_token()?;
            }
            class.methods.push(Method {
                name,
                parameters,
                attributes,
            });
            return if self.is("{") {
                self.skip_group()
            } else {
                self.expect(";")
            };
        }
        // A property, possibly with hooks
        while !self.accept(";") {
            if self.is("{") {
                return self.skip_group();
            }
            self.skip_token()?;
        }
        Ok(())
    }

    fn skip_modifiers(&mut self) -> Result<(), Unsupported> {
        while MODIFIERS.iter().any(|word| self.is_word(word)) {
            self.next();
            // `private(set)`
            if self.is("(") {
                self.skip_group()?;
            }
        }
        Ok(())
    }

    fn attributes(&mut self) -> Result<Vec<Attribute>, Unsupported> {
        let mut attributes = Vec::new();
        while self.accept("#[") {
            attributes.extend(self.list("]", |parser| {
                let line = parser.span().line;
                let name = parser.name()?;
                let has_arguments = parser.is("(");
                let arguments = has_arguments.then(|| parser.arguments()).transpose()?;
                Ok(Attribute {
                    name: parser.names.class(&name),
                    arguments: arguments.unwrap_or_default(),
                    line,
                })
            })?);
        }
        Ok(attributes)
    }

    /// The names in a type.
    fn types(&mut self) -> Result<Vec<String>, Unsupported> {
        let mut types = Vec::new();
        let mut open = 0;
        loop {
            match (self.token().clone(), self.token_after(1)) {
                (Token::Name(name), _) => types.push(self.names.class(&name)),
                (Token::Symbol("?" | "|"), _) => {}
                // `A&B $x`, but not `A &$x`
                (Token::Symbol("&"), Token::Name(_)) => {}
                (Token::Symbol("("), _) => open += 1,
                (Token::Symbol(")"), _) if open > 0 => open -= 1,
                _ => return Ok(types),
            }
            self.next();
        }
    }

    fn parameters(&mut self) -> Result<Vec<Parameter>, Unsupported> {
        self.expect("(")?;
        self.list(")", |parser| {
            parser.attributes()?;
            parser.skip_modifiers()?;
            let types = parser.types()?;
            let is_reference = parser.accept("&");
            let is_variadic = parser.accept("...");
            let name = parser.variable()?;
            let has_default = parser.accept("=");
            let default = has_default.then(|| parser.expression()).transpose()?;
            if parser.is("{") {
                parser.skip_group()?;
            }
            Ok(Parameter {
                name,
                default,
                types,
                is_reference,
                is_variadic,
            })
        })
    }

    // Expressions

    fn expression(&mut self) -> Result<Expression, Unsupported> {
        self.binary(0)
    }

    fn boxed(&mut self, least: u8) -> Result<Box<Expression>, Unsupported> {
        self.binary(least).map(Box::new)
    }

    fn operator(&self) -> &'static str {
        match self.token() {
            Token::Symbol(symbol) => symbol,
            Token::Name(name) => ["and", "or", "xor", "instanceof"]
                .into_iter()
                .find(|word| word.eq_ignore_ascii_case(name))
                .unwrap_or(""),
            _ => "",
        }
    }

    /// An expression of operators that bind at least this strongly.
    fn binary(&mut self, least: u8) -> Result<Expression, Unsupported> {
        let start = self.span();
        let mut left = self.deeper(Self::prefix)?;
        let mut count = 0;
        loop {
            let operator = self.operator();
            let is_variable = matches!(
                left.kind,
                Kind::Variable(_) | Kind::Index(..) | Kind::Property(..) | Kind::Array(_)
            );
            let kind = match (assignment(operator), precedence(operator)) {
                // It takes the variable before it, whatever is in front of that
                (Some(before), _) if is_variable => {
                    self.next();
                    let is_reference = self.accept("&");
                    let value = self.assigned()?;
                    match before {
                        _ if is_reference => Kind::Other,
                        "" => Kind::Assign(Box::new(left), value),
                        before => Kind::AssignOperator(before, Box::new(left), value),
                    }
                }
                (_, Some((strength, is_right))) if strength >= least => {
                    self.next();
                    let next = strength + u8::from(!is_right);
                    let kind = if operator == "?" {
                        let has_middle = !self.is(":");
                        let then = has_middle.then(|| self.assigned()).transpose()?;
                        self.expect(":")?;
                        Kind::Ternary(Box::new(left), then, self.operand(next)?)
                    } else {
                        Kind::Binary(operator, Box::new(left), self.operand(next)?)
                    };
                    // `a == b == c` and `a ? b : c ? d : e` are no PHP
                    let is_same = precedence(self.operator())
                        .is_some_and(|(following, _)| following == strength);
                    if is_same && (operator == "?" || [EQUALITY, COMPARISON].contains(&strength)) {
                        return Err(self.error("syntax that is not understood"));
                    }
                    kind
                }
                _ => return Ok(left),
            };
            count += 1;
            self.check_depth(count)?;
            left = Expression {
                kind,
                span: self.since(start),
            };
        }
    }

    fn assigned(&mut self) -> Result<Box<Expression>, Unsupported> {
        self.operand(ASSIGNED)
    }

    fn operand(&mut self, least: u8) -> Result<Box<Expression>, Unsupported> {
        self.deeper(|parser| parser.boxed(least))
    }

    fn prefix(&mut self) -> Result<Expression, Unsupported> {
        let start = self.span();
        let cast = match (self.token(), self.token_after(1), self.token_after(2)) {
            (Token::Symbol("("), Token::Name(name), Token::Symbol(")")) => {
                let name = name.to_ascii_lowercase();
                Some(name).filter(|name| CASTS.contains(&name.as_str()))
            }
            _ => None,
        };
        let is_code = CODE.iter().any(|word| self.is_word(word));
        let kind = match self.token() {
            _ if cast.is_some() => {
                self.at += 3;
                Kind::Cast(cast.unwrap_or_default(), self.boxed(PREFIX)?)
            }
            Token::Symbol("!") => {
                self.next();
                Kind::Unary("!", self.boxed(NOT)?)
            }
            Token::Symbol(operator @ ("-" | "+" | "~")) => {
                let operator = *operator;
                self.next();
                Kind::Unary(operator, self.boxed(PREFIX)?)
            }
            Token::Symbol("@" | "++" | "--") => {
                self.next();
                self.binary(PREFIX)?;
                Kind::Other
            }
            _ if is_code => {
                self.next();
                self.binary(ASSIGNED)?;
                Kind::Other
            }
            _ => return self.postfix(),
        };
        Ok(Expression {
            kind,
            span: self.since(start),
        })
    }

    /// A value with `[…]`, `->…`, `::…` and `(…)` after it.
    fn postfix(&mut self) -> Result<Expression, Unsupported> {
        let start = self.span();
        // The name of a class or function is resolved in another way than that of a constant
        let name = match self.token() {
            Token::Name(name) => Some(name.clone()),
            _ => None,
        };
        let mut value = self.primary()?;
        let mut count = 0;
        loop {
            let name = name.as_deref();
            let name = name.filter(|_| matches!(value.kind, Kind::Constant(_)));
            let kind = match self.token() {
                Token::Symbol("[") => {
                    self.next();
                    let has_key = !self.is("]");
                    let key = has_key.then(|| self.boxed(0)).transpose()?;
                    self.expect("]")?;
                    Kind::Index(Box::new(value), key)
                }
                Token::Symbol(symbol @ ("->" | "?->")) => {
                    let is_simple = *symbol == "->";
                    self.next();
                    let member = self.member_name()?.filter(|_| is_simple);
                    let has_arguments = self.is("(");
                    let arguments = has_arguments.then(|| self.arguments()).transpose()?;
                    match (member, arguments) {
                        (Some(name), Some(arguments)) => {
                            Kind::MethodCall(Box::new(value), name, arguments)
                        }
                        (Some(name), None) => Kind::Property(Box::new(value), name),
                        (None, _) => Kind::Other,
                    }
                }
                Token::Symbol("::") => {
                    self.next();
                    let class = match name {
                        Some(name) => Class::Name(self.names.class(name)),
                        None => Class::Expression(value),
                    };
                    let member = self.member_name()?;
                    let has_arguments = self.is("(");
                    let arguments = has_arguments.then(|| self.arguments()).transpose()?;
                    match (member, arguments) {
                        (Some(name), Some(arguments)) => {
                            Kind::StaticCall(Box::new(class), name, arguments)
                        }
                        (Some(name), None) => Kind::ClassConstant(Box::new(class), name),
                        (None, _) => Kind::Other,
                    }
                }
                Token::Symbol("(") => {
                    let callee = match name {
                        Some(name) => {
                            let name = self.names.global(name, &self.names.functions);
                            Callee::Name(name.to_ascii_lowercase())
                        }
                        None => Callee::Expression(value),
                    };
                    Kind::Call(Box::new(callee), self.arguments()?)
                }
                Token::Symbol("++" | "--") => {
                    self.next();
                    Kind::Other
                }
                _ => return Ok(value),
            };
            count += 1;
            self.check_depth(count)?;
            value = Expression {
                kind,
                span: self.since(start),
            };
        }
    }

    /// `None` for a name that is calculated and for a static property.
    fn member_name(&mut self) -> Result<Option<String>, Unsupported> {
        match self.token() {
            Token::Variable(_) => {
                self.next();
                Ok(None)
            }
            Token::Symbol("{") => self.skip_group().map(|()| None),
            _ => self.name().map(Some),
        }
    }

    fn arguments(&mut self) -> Result<Vec<Argument>, Unsupported> {
        self.expect("(")?;
        // `function(...)` creates a closure
        if self.is("...") && *self.token_after(1) == Token::Symbol(")") {
            return Err(self.error("no counterpart for a function as value"));
        }
        self.list(")", |parser| {
            let is_spread = parser.accept("...");
            let name = match (parser.token(), parser.token_after(1)) {
                (Token::Name(name), Token::Symbol(":")) => Some(name.clone()),
                _ => None,
            };
            if name.is_some() {
                parser.at += 2;
            }
            Ok(Argument {
                name,
                value: parser.expression()?,
                is_spread,
            })
        })
    }

    fn primary(&mut self) -> Result<Expression, Unsupported> {
        let start = self.span();
        let utf8 = |text: Vec<u8>| {
            String::from_utf8(text).map_err(|_| Unsupported::new(start, "a string is not UTF-8"))
        };
        let kind = match self.next() {
            Token::Int(number) => Kind::Int(number),
            Token::Float(number) => Kind::Float(number),
            Token::String(text) => Kind::String(utf8(text)?),
            Token::Template(parts) => {
                let mut result = Vec::new();
                for part in parts {
                    result.push(match part {
                        TokenPart::Text(text) => Part::Text(utf8(text)?),
                        TokenPart::Code(tokens) => Part::Code(self.embedded(tokens)?),
                    });
                }
                Kind::Template(result)
            }
            Token::Variable(name) => Kind::Variable(name),
            Token::Symbol("(") => {
                let mut expression = self.expression()?;
                self.expect(")")?;
                // `(A)::B` is no name of a class
                if matches!(expression.kind, Kind::Constant(_)) {
                    expression.kind = Kind::Other;
                }
                return Ok(expression);
            }
            Token::Symbol("[") => Kind::Array(self.items("]")?),
            Token::Name(name) => self.word(&name)?,
            _ => return Err(Unsupported::new(start, "syntax that is not understood")),
        };
        Ok(Expression {
            kind,
            span: self.since(start),
        })
    }

    /// The expression in a string.
    fn embedded(&self, tokens: Vec<(Token, Span)>) -> Result<Expression, Unsupported> {
        let mut parser = Parser {
            tokens,
            at: 0,
            depth: self.depth,
            names: self.names.clone(),
        };
        let expression = parser.expression()?;
        if *parser.token() != Token::End {
            return Err(parser.error("syntax that is not understood"));
        }
        Ok(expression)
    }

    fn items(&mut self, end: &str) -> Result<Vec<Item>, Unsupported> {
        self.list(end, |parser| {
            let is_spread = parser.accept("...");
            let mut is_reference = parser.accept("&");
            let mut value = parser.expression()?;
            let mut key = None;
            if parser.accept("=>") {
                is_reference = parser.accept("&");
                key = Some(value);
                value = parser.expression()?;
            }
            Ok(Item {
                key,
                value,
                is_reference,
                is_spread,
            })
        })
    }

    /// An expression that starts with this word, which was read already.
    fn word(&mut self, name: &str) -> Result<Kind, Unsupported> {
        let is_call = self.is("(");
        Ok(match name.to_ascii_lowercase().as_str() {
            "array" if is_call => {
                self.next();
                Kind::Array(self.items(")")?)
            }
            "isset" if is_call => {
                self.next();
                Kind::Isset(self.list(")", Self::expression)?)
            }
            "empty" if is_call => {
                self.next();
                let value = self.boxed(0)?;
                self.expect(")")?;
                Kind::Empty(value)
            }
            "exit" | "die" => {
                if is_call {
                    self.skip_group()?;
                }
                Kind::Exit
            }
            "new" => {
                if self.is_word("class") {
                    return Err(self.error("no counterpart for this object"));
                }
                let class = self.name()?;
                let class = Class::Name(self.names.class(&class));
                let has_arguments = self.is("(");
                let arguments = has_arguments.then(|| self.arguments()).transpose()?;
                Kind::New(Box::new(class), arguments.unwrap_or_default())
            }
            "static" if self.is_word("function") || self.is_word("fn") => {
                let word = self.name()?;
                self.closure(&word)?
            }
            "function" | "fn" => self.closure(name)?,
            "match" if is_call => {
                self.skip_group()?;
                self.skip_group()?;
                Kind::Other
            }
            _ => Kind::Constant(self.names.global(name, &self.names.constants)),
        })
    }

    fn closure(&mut self, word: &str) -> Result<Kind, Unsupported> {
        let returns_reference = self.accept("&");
        let parameters = self.parameters()?;
        let mut uses = Vec::new();
        if self.accept_word("use") {
            self.expect("(")?;
            uses = self.list(")", |parser| {
                let is_reference = parser.accept("&");
                Ok((parser.variable()?, is_reference))
            })?;
        }
        if self.accept(":") {
            self.types()?;
        }
        if word.eq_ignore_ascii_case("fn") {
            self.expect("=>")?;
            self.assigned()?;
            return Ok(Kind::Other);
        }
        Ok(Kind::Closure(Rc::new(Closure {
            parameters,
            uses,
            body: self.block()?,
            returns_reference,
        })))
    }
}

/// The operator before `=` in an assignment, empty for a plain one.
fn assignment(operator: &str) -> Option<&'static str> {
    let operators = [
        "", "+", "-", "*", "/", ".", "%", "**", "??", "&", "|", "^", "<<", ">>",
    ];
    let before = operator.strip_suffix('=')?;
    operators.into_iter().find(|operator| *operator == before)
}

/// The variables of a file with their places, in this order.
pub fn variables(source: &str) -> Vec<(usize, String)> {
    fn collect(tokens: Vec<(Token, Span)>, names: &mut Vec<(usize, String)>) {
        for (token, span) in tokens {
            match token {
                Token::Variable(name) => names.push((span.start, name)),
                Token::Template(parts) => {
                    for part in parts {
                        if let TokenPart::Code(tokens) = part {
                            collect(tokens, names);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    let mut names = Vec::new();
    collect(tokens(source).unwrap_or_default(), &mut names);
    names
}
