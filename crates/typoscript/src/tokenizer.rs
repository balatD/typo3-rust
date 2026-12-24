//! Port of `TYPO3\CMS\Core\TypoScript\Tokenizer\LossyTokenizer`: the line stream the
//! frontend builds its AST from, without comments, invalid lines or positions.

use crate::Error;
use typo3_core::php::{ltrim, skip_chars, trim};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValueToken {
    Value(String),
    Newline,
    /// A `{$constant}` expression including its braces.
    Constant(String),
}

impl ValueToken {
    /// The lossless tokenizer keeps `\r\n`.
    pub(crate) fn line_break(text: &str) -> Self {
        match text {
            "\n" => Self::Newline,
            _ => Self::Value(text.to_string()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Identifier {
    pub parts: Vec<String>,
    /// Right side of `foo < .bar`: resolved from the current block instead of the root.
    pub relative: bool,
}

impl Identifier {
    /// `IdentifierTokenStream::__toString()`.
    pub fn to_path(&self) -> String {
        let parts: Vec<String> = self.parts.iter().map(|p| p.replace('.', "\\.")).collect();
        let path = parts.join(".");
        if self.relative {
            format!(".{path}")
        } else {
            path
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    Assignment {
        identifier: Identifier,
        value: Vec<ValueToken>,
    },
    BlockOpen(Identifier),
    BlockClose,
    Unset(Identifier),
    Copy {
        identifier: Identifier,
        source: Identifier,
    },
    Reference {
        identifier: Identifier,
        source: Identifier,
    },
    Function {
        identifier: Identifier,
        name: String,
        argument: Vec<ValueToken>,
    },
    Condition(String),
    ConditionElse,
    ConditionStop,
    Import(String),
    /// Only the lossless tokenizer knows the following lines.
    Empty,
    Comment,
    Invalid,
}

/// `TokenType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenType {
    Identifier = 100,
    Value = 200,
    OperatorAssignment = 300,
    OperatorReference = 301,
    OperatorCopy = 302,
    OperatorUnset = 303,
    OperatorFunction = 304,
    OperatorMultilineStart = 310,
    OperatorMultilineStop = 311,
    BlockStart = 400,
    BlockStop = 401,
    Dot = 500,
    Blank = 600,
    Newline = 700,
    CommentHash = 800,
    CommentDoubleSlash = 801,
    CommentMultilineStart = 802,
    CommentMultilineStop = 803,
    FunctionName = 900,
    FunctionValueStart = 901,
    FunctionValueStop = 902,
    ConditionStart = 1000,
    ConditionStop = 1001,
    ConditionElse = 1002,
    ConditionEnd = 1003,
    ConditionGlobal = 1004,
    Constant = 1100,
    ImportKeyword = 1200,
    ImportStart = 1201,
    ImportStop = 1202,
}

/// A piece of the source with its position, both counted from 0.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenType,
    pub value: String,
    pub line: usize,
    pub column: usize,
}

/// The source of tokens (`TokenStream::__toString()`).
pub fn source_of(tokens: &[Token]) -> String {
    tokens
        .iter()
        .map(|token| match token.kind {
            TokenType::Identifier => token.value.replace('.', "\\."),
            _ => token.value.clone(),
        })
        .collect()
}

/// A line with its tokens, which only the lossless tokenizer keeps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceLine {
    pub line: Line,
    pub tokens: Vec<Token>,
}

impl SourceLine {
    /// The value token of a condition or an import.
    pub(crate) fn value_token(&self) -> Option<&Token> {
        self.tokens
            .iter()
            .find(|token| token.kind == TokenType::Value)
    }
}

/// `LineStream::__toString()`.
pub fn source_of_lines(lines: &[SourceLine]) -> String {
    lines.iter().map(|line| source_of(&line.tokens)).collect()
}

/// `TokenizerInterface::tokenize()`.
pub type Tokenize = fn(&str) -> Result<Vec<SourceLine>, Error>;

pub fn tokenize(source: &str) -> Result<Vec<SourceLine>, Error> {
    let mut tokenizer = Tokenizer {
        lines: source
            .split('\n')
            .map(|line| line.trim_end_matches('\r'))
            .collect(),
        line_number: 0,
        current: "",
        identifier: Identifier::default(),
        out: Vec::new(),
    };
    let mut next = 0;
    while next < tokenizer.lines.len() {
        tokenizer.line_number = next;
        tokenizer.current = trim(tokenizer.lines[next]);
        tokenizer.line()?;
        next = tokenizer.line_number + 1;
    }
    let line = |line| SourceLine {
        line,
        tokens: Vec::new(),
    };
    Ok(tokenizer.out.into_iter().map(line).collect())
}

pub(crate) const ERR_ASSIGNMENT_IDENTIFIER: Error =
    Error::new(1655824257, "Identifier token stream must not be empty");
pub(crate) const ERR_ASSIGNMENT_VALUE: Error =
    Error::new(1655824258, "Value token stream must not be empty");
pub(crate) const ERR_BLOCK_IDENTIFIER: Error =
    Error::new(1655824621, "Identifier token stream must not be empty");
pub(crate) const ERR_COPY_IDENTIFIER: Error =
    Error::new(1655824946, "Identifier token stream must not be empty");
pub(crate) const ERR_FUNCTION_IDENTIFIER: Error =
    Error::new(1655825120, "Identifier token stream must not be empty");
pub(crate) const ERR_REFERENCE_IDENTIFIER: Error =
    Error::new(1655825891, "Identifier token stream must not be empty");
pub(crate) const ERR_UNSET_IDENTIFIER: Error =
    Error::new(1655826025, "Identifier token stream must not be empty");

struct Tokenizer<'a> {
    lines: Vec<&'a str>,
    line_number: usize,
    current: &'a str,
    identifier: Identifier,
    out: Vec<Line>,
}

impl<'a> Tokenizer<'a> {
    fn line(&mut self) -> Result<(), Error> {
        let current = self.current;
        if current.is_empty() || current.starts_with('#') || current.starts_with("//") {
            return Ok(());
        }
        if current.starts_with("/*") {
            self.ignore_until_end_of_multiline_comment();
        } else if current.starts_with('[') {
            self.condition();
        } else if current.starts_with('}') {
            self.out.push(Line::BlockClose);
        } else if current.starts_with("@import") {
            self.import();
        } else if !current.starts_with("<INCLUDE_TYPOSCRIPT:") {
            self.identifier_line()?;
        }
        Ok(())
    }

    fn ignore_until_end_of_multiline_comment(&mut self) {
        while !self.current.contains("*/") && self.line_number + 1 < self.lines.len() {
            self.line_number += 1;
            self.current = trim(self.lines[self.line_number]);
        }
    }

    fn ignore_comment_start(&mut self) {
        if self.current.starts_with("/*") {
            self.ignore_until_end_of_multiline_comment();
        }
    }

    fn condition(&mut self) {
        let upper = self.current.to_ascii_uppercase();
        for (marker, line) in [
            ("[ELSE]", Line::ConditionElse),
            ("[END]", Line::ConditionStop),
            ("[GLOBAL]", Line::ConditionStop),
        ] {
            if upper.starts_with(marker) {
                self.out.push(line);
                self.current = trim(&self.current[marker.len()..]);
                self.ignore_comment_start();
                return;
            }
        }
        let chars: Vec<char> = self.current[1..].chars().collect();
        let mut body = String::new();
        let mut count = 0;
        let mut brackets = 1;
        loop {
            let Some(&c) = chars.get(count) else { return };
            if c == '[' {
                brackets += 1;
            } else if c == ']' {
                brackets -= 1;
                if brackets == 0 {
                    if count > 0 {
                        self.out.push(Line::Condition(body));
                    }
                    count += 1;
                    break;
                }
            }
            body.push(c);
            count += 1;
        }
        self.current = trim(skip_chars(self.current, count + 1));
        self.ignore_comment_start();
    }

    fn import(&mut self) {
        self.current = trim(&self.current[7..]);
        if !self.current.starts_with(['\'', '"']) {
            return;
        }
        let chars: Vec<char> = self.current[1..].chars().collect();
        let mut body = String::new();
        let mut count = 0;
        loop {
            match chars.get(count) {
                None => {
                    if count > 0 {
                        self.out.push(Line::Import(body));
                    }
                    return;
                }
                Some('\'' | '"') => {
                    if count > 0 {
                        self.out.push(Line::Import(body));
                    }
                    break;
                }
                Some(&c) => {
                    body.push(c);
                    count += 1;
                }
            }
        }
        self.current = trim(skip_chars(self.current, count + 2));
        self.ignore_comment_start();
    }

    fn identifier_line(&mut self) -> Result<(), Error> {
        let chars: Vec<char> = self.current.chars().collect();
        let position = self.identifier_until_stop_char(&chars, false);
        if position == 0 {
            return Ok(());
        }
        self.current = trim(skip_chars(self.current, position));
        let current = self.current;
        if current.starts_with("=<") {
            self.copy_or_reference(2, true)
        } else if current.starts_with('=') {
            self.assignment()
        } else if current.starts_with('{') {
            self.block_start()
        } else if current.starts_with('>') {
            self.unset()
        } else if current.starts_with('<') {
            self.copy_or_reference(1, false)
        } else if current.starts_with('(') {
            self.multiline_assignment()
        } else if current.starts_with(":=") {
            self.function()
        } else {
            self.ignore_comment_start();
            Ok(())
        }
    }

    fn identifier_until_stop_char(&mut self, chars: &[char], relative: bool) -> usize {
        self.identifier = Identifier {
            parts: Vec::new(),
            relative,
        };
        let mut position = 0;
        let mut body = String::new();
        let mut count = 0;
        loop {
            let Some(&c) = chars.get(position) else {
                if count > 0 {
                    self.identifier.parts.push(body);
                }
                return position;
            };
            let next = chars.get(position + 1).copied();
            let stop = matches!(c, ' ' | '\t' | '=' | '<' | '>' | '{' | '(')
                || (c == ':' && next == Some('='));
            if position > 0 && stop {
                if count > 0 {
                    self.identifier.parts.push(body);
                }
                return position;
            }
            if c == '\\' && next == Some('.') {
                body.push('.');
                position += 2;
                count += 1;
            } else if c == '.' {
                if count > 0 {
                    self.identifier.parts.push(std::mem::take(&mut body));
                    count = 0;
                }
                position += 1;
            } else {
                body.push(c);
                count += 1;
                position += 1;
            }
        }
    }

    fn block_start(&mut self) -> Result<(), Error> {
        self.current = trim(&self.current[1..]);
        let identifier = std::mem::take(&mut self.identifier);
        if identifier.parts.is_empty() {
            return Err(ERR_BLOCK_IDENTIFIER);
        }
        self.out.push(Line::BlockOpen(identifier));
        if self.current.starts_with('}') {
            // "foo { }" in one line; anything between the braces is ignored.
            self.out.push(Line::BlockClose);
        }
        Ok(())
    }

    fn unset(&mut self) -> Result<(), Error> {
        let identifier = std::mem::take(&mut self.identifier);
        if identifier.parts.is_empty() {
            return Err(ERR_UNSET_IDENTIFIER);
        }
        self.out.push(Line::Unset(identifier));
        self.current = trim(trim(self.current).trim_matches('>'));
        self.ignore_comment_start();
        Ok(())
    }

    fn assignment(&mut self) -> Result<(), Error> {
        self.current = trim(&self.current[1..]);
        let value = value_with_constants(Vec::new(), self.current);
        let identifier = self.identifier.clone();
        self.push_assignment(identifier, value)
    }

    fn push_assignment(
        &mut self,
        identifier: Identifier,
        value: Vec<ValueToken>,
    ) -> Result<(), Error> {
        if identifier.parts.is_empty() {
            return Err(ERR_ASSIGNMENT_IDENTIFIER);
        }
        if value.is_empty() {
            return Err(ERR_ASSIGNMENT_VALUE);
        }
        self.out.push(Line::Assignment { identifier, value });
        Ok(())
    }

    fn multiline_assignment(&mut self) -> Result<(), Error> {
        let mut value = Vec::new();
        self.current = &self.current[1..];
        let mut is_first_line = true;
        let mut value_on_first_line = false;
        let mut is_second_line = false;
        loop {
            if ltrim(self.current).starts_with(')') {
                self.current = trim(&self.current[1..]);
                if !value.is_empty() {
                    self.push_assignment(self.identifier.clone(), value)?;
                }
                self.ignore_comment_start();
                return Ok(());
            }
            if is_first_line && self.current.ends_with(')') {
                self.current = &self.current[..self.current.len() - 1];
                if self.current.len() > 1 {
                    value = value_with_constants(value, self.current);
                    self.push_assignment(self.identifier.clone(), value)?;
                }
                return Ok(());
            }
            if is_first_line && !self.current.is_empty() {
                value = value_with_constants(value, self.current);
                value_on_first_line = true;
            }
            if (is_first_line && value_on_first_line) || (!is_first_line && !is_second_line) {
                value.push(ValueToken::Newline);
            }
            if !is_first_line && !self.current.is_empty() {
                value = value_with_constants(value, self.current);
            }
            if self.line_number + 1 >= self.lines.len() {
                return Ok(());
            }
            is_second_line = is_first_line;
            is_first_line = false;
            value_on_first_line = false;
            self.line_number += 1;
            self.current = self.lines[self.line_number];
        }
    }

    fn copy_or_reference(
        &mut self,
        operator_length: usize,
        is_reference: bool,
    ) -> Result<(), Error> {
        self.current = trim(&self.current[operator_length..]);
        let identifier = std::mem::take(&mut self.identifier);
        let chars_handled = self.identifier_at_end_of_line();
        let source = std::mem::take(&mut self.identifier);
        if source.parts.is_empty() {
            return Ok(());
        }
        if identifier.parts.is_empty() {
            return Err(if is_reference {
                ERR_REFERENCE_IDENTIFIER
            } else {
                ERR_COPY_IDENTIFIER
            });
        }
        self.out.push(if is_reference {
            Line::Reference { identifier, source }
        } else {
            Line::Copy { identifier, source }
        });
        self.current = trim(skip_chars(self.current, chars_handled));
        self.ignore_comment_start();
        Ok(())
    }

    fn identifier_at_end_of_line(&mut self) -> usize {
        self.identifier = Identifier::default();
        let mut chars: Vec<char> = self.current.chars().collect();
        let Some(&first) = chars.first() else {
            return 0;
        };
        let second = chars.get(1).copied();
        let relative = first == '.';
        if relative {
            chars.remove(0);
            self.current = &self.current[1..];
        }
        match (first, second) {
            ('#', _) => 1,
            ('/', Some('/')) => 2,
            ('/', Some('*')) => {
                self.ignore_until_end_of_multiline_comment();
                0
            }
            _ => self.identifier_until_stop_char(&chars, relative),
        }
    }

    fn function(&mut self) -> Result<(), Error> {
        self.current = trim(&self.current[2..]);
        if self.current.is_empty() {
            return Ok(());
        }
        let chars: Vec<char> = self.current.chars().collect();
        let mut name = String::new();
        let mut name_length = 0;
        loop {
            match chars.get(name_length) {
                None => return Ok(()),
                Some('(') if name_length > 0 => {
                    name_length += 1;
                    break;
                }
                Some('(') => return Ok(()),
                Some(&c) => {
                    name.push(c);
                    name_length += 1;
                }
            }
        }
        let mut body = String::new();
        let mut body_length = 0;
        let mut argument = Vec::new();
        let mut parentheses_level = 0;
        loop {
            let Some(&c) = chars.get(name_length + body_length) else {
                return Ok(());
            };
            if c == '(' {
                parentheses_level += 1;
            }
            if c == ')' {
                if parentheses_level > 0 {
                    parentheses_level -= 1;
                } else {
                    if body_length > 0 {
                        argument = value_with_constants(argument, &body);
                        body_length += 1;
                    }
                    break;
                }
            }
            body.push(c);
            body_length += 1;
        }
        let identifier = std::mem::take(&mut self.identifier);
        if identifier.parts.is_empty() {
            return Err(ERR_FUNCTION_IDENTIFIER);
        }
        self.out.push(Line::Function {
            identifier,
            name,
            argument,
        });
        self.current = skip_chars(self.current, name_length + body_length + 1);
        self.ignore_comment_start();
        Ok(())
    }
}

fn value_with_constants(mut stream: Vec<ValueToken>, value: &str) -> Vec<ValueToken> {
    if !value.contains("{$") {
        stream.push(ValueToken::Value(value.to_string()));
        return stream;
    }
    let chars: Vec<char> = value.chars().collect();
    let mut in_constant = false;
    let mut position = 0;
    let mut current = String::new();
    // Not reset when a constant starts, so "a{$" keeps "{$" but a lone "{$" yields nothing.
    let mut current_length = 0;
    loop {
        let Some(&c) = chars.get(position) else {
            if current_length > 0 {
                stream.push(ValueToken::Value(current));
            }
            return stream;
        };
        if c == '{' && chars.get(position + 1) == Some(&'$') {
            in_constant = true;
            if current_length > 0 {
                stream.push(ValueToken::Value(current));
            }
            current = "{$".to_string();
            position += 2;
            continue;
        }
        if in_constant && c == '}' {
            current.push('}');
            stream.push(ValueToken::Constant(std::mem::take(&mut current)));
            position += 1;
            current_length = 0;
            in_constant = false;
            continue;
        }
        position += 1;
        current_length += 1;
        current.push(c);
    }
}
