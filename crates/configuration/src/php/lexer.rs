//! The tokens of a PHP file. Their positions are those in the file, also inside of strings.

use super::{Span, Unsupported};

#[derive(Debug, Clone, PartialEq)]
pub enum Token {
    /// Text outside of `<?php … ?>`
    Html,
    /// `$name`, without the dollar sign
    Variable(String),
    /// A word or a name with backslashes
    Name(String),
    Int(i64),
    Float(f64),
    String(Vec<u8>),
    /// A string with variables
    Template(Vec<Part>),
    Symbol(&'static str),
    End,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    Text(Vec<u8>),
    /// The tokens of an expression in a string
    Code(Vec<(Token, Span)>),
}

/// Longest first.
const SYMBOLS: &[&str] = &[
    "<<<=", "**=", "...", "<=>", "===", "!==", "<<=", ">>=", "??=", "?->", "++", "--", "->", "=>",
    "::", "==", "!=", "<>", "<=", ">=", "&&", "||", "??", "|>", "+=", "-=", "*=", "/=", ".=", "%=",
    "&=", "|=", "^=", "<<", ">>", "**", "#[", "+", "-", "*", "/", "%", "=", "<", ">", "!", ".",
    "(", ")", "[", "]", "{", "}", ",", ";", "?", ":", "&", "|", "^", "~", "@", "$", "\\", "`",
];

pub fn tokens(source: &str) -> Result<Vec<(Token, Span)>, Unsupported> {
    let mut lexer = Lexer {
        source: source.as_bytes(),
        at: 0,
        line: 1,
    };
    let mut tokens = Vec::new();
    lexer.html(&mut tokens)?;
    while lexer.at < lexer.source.len() {
        lexer.next(&mut tokens)?;
    }
    tokens.push((Token::End, lexer.span(lexer.at, lexer.line)));
    Ok(tokens)
}

struct Lexer<'a> {
    source: &'a [u8],
    at: usize,
    line: usize,
}

/// How the text of a string is written.
#[derive(Clone, Copy)]
struct Style {
    /// The quote that can be escaped
    quote: Option<u8>,
    /// Whether there are escape sequences and variables
    is_raw: bool,
    /// The spaces to remove from each line of a heredoc
    indentation: usize,
}

fn is_name_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_' || byte >= 0x80
}

fn is_name(byte: u8) -> bool {
    is_name_start(byte) || byte.is_ascii_digit()
}

fn count(bytes: &[u8], is_part: impl Fn(u8) -> bool) -> usize {
    bytes.iter().take_while(|byte| is_part(**byte)).count()
}

impl Lexer<'_> {
    fn span(&self, start: usize, line: usize) -> Span {
        Span {
            start,
            end: self.at,
            line,
        }
    }

    fn error(&self, reason: &str) -> Unsupported {
        Unsupported::new(self.span(self.at, self.line), reason)
    }

    fn rest(&self) -> &[u8] {
        self.from(0)
    }

    fn from(&self, offset: usize) -> &[u8] {
        &self.source[(self.at + offset).min(self.source.len())..]
    }

    fn peek(&self, offset: usize) -> u8 {
        self.from(offset).first().copied().unwrap_or(0)
    }

    /// Goes on by some bytes and counts their lines.
    fn skip(&mut self, count: usize) {
        let end = (self.at + count).min(self.source.len());
        let lines = self.source[self.at..end].iter();
        self.line += lines.filter(|byte| **byte == b'\n').count();
        self.at = end;
    }

    /// Everything up to the next `<?php`.
    fn html(&mut self, tokens: &mut Vec<(Token, Span)>) -> Result<(), Unsupported> {
        let (start, line) = (self.at, self.line);
        loop {
            let length = count(self.rest(), |byte| byte != b'<');
            self.skip(length);
            let rest = self.rest();
            if rest.is_empty() {
                break;
            }
            if rest.starts_with(b"<?=") {
                return Err(self.error("no counterpart for output"));
            }
            if rest.len() >= 5
                && rest[..5].eq_ignore_ascii_case(b"<?php")
                && rest.get(5).is_none_or(u8::is_ascii_whitespace)
            {
                break;
            }
            self.skip(1);
        }
        let text = &self.source[start..self.at];
        if !text.iter().all(u8::is_ascii_whitespace) {
            tokens.push((Token::Html, self.span(start, line)));
        }
        self.skip(5);
        Ok(())
    }

    fn next(&mut self, tokens: &mut Vec<(Token, Span)>) -> Result<(), Unsupported> {
        let (start, line) = (self.at, self.line);
        let first = self.peek(0);
        if first.is_ascii_whitespace() {
            self.skip(1);
            return Ok(());
        }
        let rest = self.rest();
        if rest.starts_with(b"?>") {
            self.skip(2);
            tokens.push((Token::Symbol(";"), self.span(start, line)));
            return self.html(tokens);
        }
        if rest.starts_with(b"/*") {
            let end = rest[2..].windows(2).position(|bytes| bytes == b"*/");
            let end = end.ok_or_else(|| self.error("a comment has no end"))?;
            self.skip(end + 4);
            return Ok(());
        }
        if rest.starts_with(b"//") || first == b'#' && self.peek(1) != b'[' {
            let line = &rest[..count(rest, |byte| byte != b'\n')];
            let end = line.windows(2).position(|bytes| bytes == b"?>");
            self.skip(end.unwrap_or(line.len()));
            return Ok(());
        }
        let token = match first {
            b'$' if is_name_start(self.peek(1)) => {
                self.skip(1);
                Token::Variable(self.word()?)
            }
            b'\\' if is_name_start(self.peek(1)) => Token::Name(self.name()?),
            b'0'..=b'9' => self.number()?,
            b'.' if self.peek(1).is_ascii_digit() => self.number()?,
            b'\'' => self.single_quoted()?,
            b'"' => self.double_quoted()?,
            _ if rest.starts_with(b"<<<") => self.heredoc()?,
            _ if is_name_start(first) => Token::Name(self.name()?),
            _ => {
                let mut symbols = SYMBOLS.iter();
                let symbol = symbols
                    .find(|symbol| rest.starts_with(symbol.as_bytes()))
                    .ok_or_else(|| self.error("a character that is not understood"))?;
                self.skip(symbol.len());
                Token::Symbol(symbol)
            }
        };
        tokens.push((token, self.span(start, line)));
        Ok(())
    }

    fn word(&mut self) -> Result<String, Unsupported> {
        let length = count(self.rest(), is_name);
        let word = String::from_utf8(self.rest()[..length].to_vec());
        self.skip(length);
        word.map_err(|_| self.error("a name that is not UTF-8"))
    }

    fn name(&mut self) -> Result<String, Unsupported> {
        let mut name = String::new();
        if self.peek(0) != b'\\' {
            name = self.word()?;
        }
        while self.peek(0) == b'\\' && is_name_start(self.peek(1)) {
            self.skip(1);
            name.push('\\');
            name.push_str(&self.word()?);
        }
        Ok(name)
    }

    fn number(&mut self) -> Result<Token, Unsupported> {
        let radix = match (self.peek(0), self.peek(1)) {
            (b'0', b'x' | b'X') => 16,
            (b'0', b'b' | b'B') => 2,
            (b'0', b'o' | b'O') => 8,
            _ => 10,
        };
        if radix != 10 {
            self.skip(2);
        }
        let is_digit = |byte: u8| byte == b'_' || (byte as char).is_digit(radix);
        let mut length = count(self.rest(), is_digit);
        let mut is_float = false;
        if radix == 10 {
            if self.peek(length) == b'.' && self.peek(length + 1) != b'.' {
                length += 1 + count(self.from(length + 1), is_digit);
                is_float = true;
            }
            if matches!(self.peek(length), b'e' | b'E') {
                let sign = usize::from(matches!(self.peek(length + 1), b'+' | b'-'));
                let digits = count(self.from(length + 1 + sign), is_digit);
                if digits > 0 {
                    length += 1 + sign + digits;
                    is_float = true;
                }
            }
        }
        let digits = self.rest()[..length].iter().map(|byte| *byte as char);
        let digits: String = digits.filter(|digit| *digit != '_').collect();
        self.skip(length);
        let error = |lexer: &Self| lexer.error("a number that is not understood");
        if is_name(self.peek(0)) {
            return Err(error(self));
        }
        if is_float {
            return digits.parse().map(Token::Float).map_err(|_| error(self));
        }
        // "010" is octal
        let radix = if radix == 10 && digits.len() > 1 && digits.starts_with('0') {
            8
        } else {
            radix
        };
        match i64::from_str_radix(&digits, radix) {
            Ok(number) => Ok(Token::Int(number)),
            Err(_) if radix == 10 => digits.parse().map(Token::Float).map_err(|_| error(self)),
            Err(_) => Err(error(self)),
        }
    }

    fn single_quoted(&mut self) -> Result<Token, Unsupported> {
        self.skip(1);
        let mut text = Vec::new();
        loop {
            match (self.peek(0), self.peek(1)) {
                _ if self.rest().is_empty() => return Err(self.error("a string has no end")),
                (b'\'', _) => {
                    self.skip(1);
                    return Ok(Token::String(text));
                }
                (b'\\', escaped @ (b'\'' | b'\\')) => {
                    text.push(escaped);
                    self.skip(2);
                }
                (byte, _) => {
                    text.push(byte);
                    self.skip(1);
                }
            }
        }
    }

    fn double_quoted(&mut self) -> Result<Token, Unsupported> {
        self.skip(1);
        let mut end = self.at;
        while self.source.get(end).is_some_and(|byte| *byte != b'"') {
            end += if self.source[end] == b'\\' { 2 } else { 1 };
        }
        if end >= self.source.len() {
            return Err(self.error("a string has no end"));
        }
        let style = Style {
            quote: Some(b'"'),
            is_raw: false,
            indentation: 0,
        };
        let token = self.template(end, style)?;
        self.skip(1);
        Ok(token)
    }

    /// A string up to `end`.
    fn template(&mut self, end: usize, style: Style) -> Result<Token, Unsupported> {
        let mut parts = Vec::new();
        let mut text = Vec::new();
        let start = self.at;
        while self.at < end {
            if style.indentation > 0 && (self.at == start || self.source[self.at - 1] == b'\n') {
                let line = &self.source[self.at..end];
                let spaces = count(line, |byte| matches!(byte, b' ' | b'\t'));
                let is_empty = line
                    .get(spaces)
                    .is_none_or(|byte| matches!(byte, b'\n' | b'\r'));
                if spaces < style.indentation && !is_empty {
                    return Err(self.error("a line of the heredoc has less indentation"));
                }
                self.skip(spaces.min(style.indentation));
                if self.at >= end {
                    break;
                }
            }
            let (first, second) = (self.peek(0), self.peek(1));
            let is_variable = !style.is_raw && first == b'$' && is_name_start(second);
            let is_code = !style.is_raw && first == b'{' && second == b'$';
            if is_variable || is_code {
                if !text.is_empty() {
                    parts.push(Part::Text(std::mem::take(&mut text)));
                }
                parts.push(Part::Code(if is_variable {
                    self.simple_variable()?
                } else {
                    self.code(end)?
                }));
            } else if !style.is_raw && first == b'$' && second == b'{' {
                return Err(self.error("no counterpart for \"${…}\" in a string"));
            } else if !style.is_raw && first == b'\\' && self.at + 1 < end {
                self.escape(&mut text, style.quote)?;
            } else {
                text.push(first);
                self.skip(1);
            }
        }
        if parts.is_empty() {
            return Ok(Token::String(text));
        }
        if !text.is_empty() {
            parts.push(Part::Text(text));
        }
        Ok(Token::Template(parts))
    }

    /// `$name` in a string.
    fn simple_variable(&mut self) -> Result<Vec<(Token, Span)>, Unsupported> {
        let (start, line) = (self.at, self.line);
        self.skip(1);
        let name = self.word()?;
        let rest = self.rest();
        if rest.starts_with(b"[")
            || rest.starts_with(b"->") && is_name_start(self.peek(2))
            || rest.starts_with(b"?->") && is_name_start(self.peek(3))
        {
            return Err(self.error("no counterpart for an element without braces in a string"));
        }
        let span = self.span(start, line);
        Ok(vec![(Token::Variable(name), span), (Token::End, span)])
    }

    /// `{$…}` in a string.
    fn code(&mut self, end: usize) -> Result<Vec<(Token, Span)>, Unsupported> {
        self.skip(1);
        let mut tokens = Vec::new();
        let mut depth = 0;
        while self.at < end {
            let count = tokens.len();
            self.next(&mut tokens)?;
            match tokens.last() {
                _ if tokens.len() == count => {}
                Some((Token::Symbol("{"), _)) => depth += 1,
                Some((Token::Symbol("}"), span)) if depth == 0 => {
                    let span = *span;
                    tokens.pop();
                    tokens.push((Token::End, span));
                    return Ok(tokens);
                }
                Some((Token::Symbol("}"), _)) => depth -= 1,
                _ => {}
            }
        }
        Err(self.error("an expression in a string has no end"))
    }

    fn escape(&mut self, text: &mut Vec<u8>, quote: Option<u8>) -> Result<(), Unsupported> {
        let escaped = self.peek(1);
        let simple = match escaped {
            b'n' => Some(b'\n'),
            b't' => Some(b'\t'),
            b'r' => Some(b'\r'),
            b'v' => Some(0x0B),
            b'e' => Some(0x1B),
            b'f' => Some(0x0C),
            b'\\' | b'$' => Some(escaped),
            _ if Some(escaped) == quote => Some(escaped),
            _ => None,
        };
        if let Some(byte) = simple {
            text.push(byte);
            self.skip(2);
            return Ok(());
        }
        let digits = |from: usize, most: usize, radix: u32| -> String {
            let digits = self.from(from).iter().take(most).map(|byte| *byte as char);
            digits.take_while(|digit| digit.is_digit(radix)).collect()
        };
        let (octal, hexadecimal, unicode) = (digits(1, 3, 8), digits(2, 2, 16), digits(3, 8, 16));
        if !octal.is_empty() {
            // "\400" is "\000"
            text.push(u32::from_str_radix(&octal, 8).expect("octal digits") as u8);
            self.skip(1 + octal.len());
        } else if escaped == b'x' && !hexadecimal.is_empty() {
            text.push(u8::from_str_radix(&hexadecimal, 16).expect("two digits"));
            self.skip(2 + hexadecimal.len());
        } else if escaped == b'u' && self.peek(2) == b'{' {
            let character = u32::from_str_radix(&unicode, 16)
                .ok()
                .and_then(char::from_u32);
            let character = character
                .filter(|_| self.peek(3 + unicode.len()) == b'}')
                .ok_or_else(|| self.error("an escape sequence that is not understood"))?;
            text.extend(character.to_string().bytes());
            self.skip(4 + unicode.len());
        } else {
            text.push(b'\\');
            self.skip(1);
        }
        Ok(())
    }

    fn heredoc(&mut self) -> Result<Token, Unsupported> {
        self.skip(3);
        self.skip(count(self.rest(), |byte| matches!(byte, b' ' | b'\t')));
        let quote = Some(self.peek(0)).filter(|byte| matches!(byte, b'\'' | b'"'));
        self.skip(usize::from(quote.is_some()));
        let label = self.word()?;
        let is_closed = quote.is_none_or(|quote| self.peek(0) == quote);
        self.skip(usize::from(quote.is_some()));
        self.skip(usize::from(self.peek(0) == b'\r'));
        if label.is_empty() || !is_closed || self.peek(0) != b'\n' {
            return Err(self.error("a string that is not understood"));
        }
        self.skip(1);
        // The end is the label at the start of a line, after spaces
        let mut line_start = self.at;
        let indentation = loop {
            let line = &self.source[line_start..];
            let spaces = count(line, |byte| matches!(byte, b' ' | b'\t'));
            let after = line[spaces..].strip_prefix(label.as_bytes());
            if after.is_some_and(|after| !after.first().is_some_and(|byte| is_name(*byte))) {
                break spaces;
            }
            let length = count(line, |byte| byte != b'\n');
            if length == line.len() {
                return Err(self.error("a string has no end"));
            }
            line_start += length + 1;
        };
        // The last line break belongs to the end
        let text = &self.source[self.at..line_start];
        let text = text.strip_suffix(b"\n").unwrap_or(text);
        let text = text.strip_suffix(b"\r").unwrap_or(text);
        let style = Style {
            quote: None,
            is_raw: quote == Some(b'\''),
            indentation,
        };
        let token = self.template(self.at + text.len(), style)?;
        self.skip(line_start + indentation + label.len() - self.at);
        Ok(token)
    }
}
