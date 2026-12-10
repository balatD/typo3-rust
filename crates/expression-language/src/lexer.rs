//! `Lexer` and `TokenStream`.

use crate::php::{self, Number};
use crate::{Error, Value};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    Eof,
    Name,
    Number,
    String,
    Operator,
    Punctuation,
}

impl Kind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Kind::Eof => "end of expression",
            Kind::Name => "name",
            Kind::Number => "number",
            Kind::String => "string",
            Kind::Operator => "operator",
            Kind::Punctuation => "punctuation",
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Token {
    pub kind: Kind,
    /// Text of names, strings, operators and punctuation; empty for numbers and the end.
    pub text: Vec<u8>,
    pub number: Option<Number>,
    /// One-based byte position.
    pub cursor: usize,
}

impl Token {
    fn new(kind: Kind, text: &[u8], cursor: usize) -> Self {
        Self {
            kind,
            text: text.to_vec(),
            number: None,
            cursor,
        }
    }

    /// The value as `sprintf('%s')` prints it.
    pub(crate) fn display(&self) -> Vec<u8> {
        match self.number {
            Some(Number::Int(i)) => php::int_to_string(i),
            Some(Number::Float(f)) => php::float_to_string(f).into_bytes(),
            None => self.text.clone(),
        }
    }

    pub(crate) fn value(&self) -> Value {
        match self.number {
            Some(number) => number.into_value(),
            None => Value::String(self.text.clone()),
        }
    }

    /// `Token::test()`. Values compare as strings: tested values are never numeric.
    pub(crate) fn test(&self, kind: Kind, value: Option<&str>) -> bool {
        self.kind == kind
            && value.is_none_or(|v| self.number.is_none() && self.text == v.as_bytes())
    }
}

/// The alternatives of Symfony's operator regex, in its order. Words need a whitespace or `(`
/// on both sides.
const OPERATORS: [(&str, bool); 34] = [
    ("starts with", true),
    ("ends with", true),
    ("contains", true),
    ("matches", true),
    ("not in", true),
    ("not", true),
    ("xor", true),
    ("and", true),
    ("===", false),
    ("!==", false),
    ("or", true),
    ("||", false),
    ("&&", false),
    ("==", false),
    ("!=", false),
    (">=", false),
    ("<=", false),
    ("in", true),
    ("..", false),
    ("**", false),
    ("<<", false),
    (">>", false),
    ("!", false),
    ("|", false),
    ("^", false),
    ("&", false),
    ("<", false),
    (">", false),
    ("+", false),
    ("-", false),
    ("~", false),
    ("*", false),
    ("/", false),
    ("%", false),
];

fn is_regex_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

fn is_name_start(c: u8) -> bool {
    c.is_ascii_alphabetic() || c == b'_' || c >= 0x7f
}

fn is_name_char(c: u8) -> bool {
    is_name_start(c) || c.is_ascii_digit()
}

/// Whether a token text matches `/[a-zA-Z_\x7f-\xff][a-zA-Z0-9_\x7f-\xff]*/A`.
pub(crate) fn starts_like_name(text: &[u8]) -> bool {
    text.first().is_some_and(|&c| is_name_start(c))
}

fn operator_at(s: &[u8], cursor: usize) -> Option<&'static str> {
    let word_boundary_before = cursor == 0 || {
        let c = s[cursor - 1];
        is_regex_space(c) || c == b'('
    };
    OPERATORS.iter().find_map(|&(operator, word)| {
        let end = cursor + operator.len();
        let matches = s[cursor..].starts_with(operator.as_bytes())
            && (!word
                || (word_boundary_before
                    && s.get(end).is_some_and(|&c| is_regex_space(c) || c == b'(')));
        matches.then_some(operator)
    })
}

/// `[0-9]+(_[0-9]+)*`, returns the end.
fn decimal_digits(s: &[u8], start: usize) -> Option<usize> {
    let digits = |from: usize| {
        s[from.min(s.len())..]
            .iter()
            .take_while(|c| c.is_ascii_digit())
            .count()
    };
    let first = digits(start);
    if first == 0 {
        return None;
    }
    let mut end = start + first;
    while s.get(end) == Some(&b'_') {
        let more = digits(end + 1);
        if more == 0 {
            break;
        }
        end += 1 + more;
    }
    Some(end)
}

fn number_at(s: &[u8], cursor: usize) -> Option<usize> {
    let mut end = if s[cursor] == b'.' {
        decimal_digits(s, cursor + 1)?
    } else {
        let mut end = decimal_digits(s, cursor)?;
        if s.get(end) == Some(&b'.') && s.get(end + 1) != Some(&b'.') {
            end += 1;
            if let Some(fraction) = decimal_digits(s, end) {
                end = fraction;
            }
        }
        end
    };
    if matches!(s.get(end), Some(b'e' | b'E')) {
        let mut exponent = end + 1;
        if matches!(s.get(exponent), Some(b'+' | b'-')) {
            exponent += 1;
        }
        if let Some(exponent_end) = decimal_digits(s, exponent) {
            end = exponent_end;
        }
    }
    Some(end)
}

fn string_at(s: &[u8], cursor: usize) -> Option<usize> {
    let quote = s[cursor];
    if quote != b'"' && quote != b'\'' {
        return None;
    }
    let mut i = cursor + 1;
    while i < s.len() {
        match s[i] {
            c if c == quote => return Some(i + 1),
            b'\\' if i + 1 < s.len() => i += 2,
            b'\\' => return None,
            _ => i += 1,
        }
    }
    None
}

/// `Lexer::tokenize()`.
pub(crate) fn tokenize(expression: &[u8]) -> Result<TokenStream, Error> {
    let s: Vec<u8> = expression
        .iter()
        .map(|&c| {
            if matches!(c, b'\r' | b'\n' | b'\t' | 0x0b | 0x0c) {
                b' '
            } else {
                c
            }
        })
        .collect();
    let syntax = |message: &[u8], cursor: usize| Error::syntax(message, cursor, &s, None);
    let mut cursor = 0;
    let mut tokens = Vec::new();
    let mut brackets: Vec<(u8, usize)> = Vec::new();
    while cursor < s.len() {
        let c = s[cursor];
        if c == b' ' {
            cursor += 1;
        } else if let Some(end) = number_at(&s, cursor) {
            let text: Vec<u8> = s[cursor..end]
                .iter()
                .copied()
                .filter(|&c| c != b'_')
                .collect();
            let number = php::is_numeric(&text).unwrap_or(Number::Int(0));
            tokens.push(Token {
                kind: Kind::Number,
                text: Vec::new(),
                number: Some(number),
                cursor: cursor + 1,
            });
            cursor = end;
        } else if b"([{".contains(&c) {
            brackets.push((c, cursor));
            tokens.push(Token::new(Kind::Punctuation, &[c], cursor + 1));
            cursor += 1;
        } else if b")]}".contains(&c) {
            let Some((open, position)) = brackets.pop() else {
                return Err(syntax(
                    &[b"Unexpected \"".as_slice(), &[c], b"\"."].concat(),
                    cursor,
                ));
            };
            let expected = match open {
                b'(' => b')',
                b'[' => b']',
                _ => b'}',
            };
            if c != expected {
                return Err(syntax(
                    &[b"Unclosed \"".as_slice(), &[open], b"\"."].concat(),
                    position,
                ));
            }
            tokens.push(Token::new(Kind::Punctuation, &[c], cursor + 1));
            cursor += 1;
        } else if let Some(end) = string_at(&s, cursor) {
            let value = php::strip_c_slashes(&s[cursor + 1..end - 1]);
            tokens.push(Token::new(Kind::String, &value, cursor + 1));
            cursor = end;
        } else if s[cursor..].starts_with(b"/*") {
            let Some(offset) = s[cursor + 2..].windows(2).position(|w| w == b"*/") else {
                return Err(syntax(b"Unclosed comment.", cursor));
            };
            cursor += 2 + offset + 2;
        } else if let Some(operator) = operator_at(&s, cursor) {
            tokens.push(Token::new(Kind::Operator, operator.as_bytes(), cursor + 1));
            cursor += operator.len();
        } else if s[cursor..].starts_with(b"?.") || s[cursor..].starts_with(b"??") {
            tokens.push(Token::new(
                Kind::Punctuation,
                &s[cursor..cursor + 2],
                cursor + 1,
            ));
            cursor += 2;
        } else if b".,?:".contains(&c) {
            tokens.push(Token::new(Kind::Punctuation, &[c], cursor + 1));
            cursor += 1;
        } else if is_name_start(c) {
            let length = s[cursor..].iter().take_while(|&&c| is_name_char(c)).count();
            tokens.push(Token::new(
                Kind::Name,
                &s[cursor..cursor + length],
                cursor + 1,
            ));
            cursor += length;
        } else {
            return Err(syntax(
                &[b"Unexpected character \"".as_slice(), &[c], b"\"."].concat(),
                cursor,
            ));
        }
    }
    tokens.push(Token::new(Kind::Eof, b"", cursor + 1));
    if let Some((open, position)) = brackets.pop() {
        return Err(syntax(
            &[b"Unclosed \"".as_slice(), &[open], b"\"."].concat(),
            position,
        ));
    }
    Ok(TokenStream {
        tokens,
        position: 0,
        expression: s,
    })
}

pub(crate) struct TokenStream {
    tokens: Vec<Token>,
    position: usize,
    pub(crate) expression: Vec<u8>,
}

impl TokenStream {
    pub(crate) fn current(&self) -> &Token {
        &self.tokens[self.position]
    }

    pub(crate) fn next(&mut self) -> Result<(), Error> {
        if self.position + 1 >= self.tokens.len() {
            return Err(Error::syntax(
                b"Unexpected end of expression.",
                self.current().cursor,
                &self.expression,
                None,
            ));
        }
        self.position += 1;
        Ok(())
    }

    pub(crate) fn expect(
        &mut self,
        kind: Kind,
        value: Option<&str>,
        message: Option<&str>,
    ) -> Result<(), Error> {
        if !self.current().test(kind, value) {
            return Err(self.unexpected(kind, value, message));
        }
        self.next()
    }

    #[cold]
    #[inline(never)]
    fn unexpected(&self, kind: Kind, value: Option<&str>, message: Option<&str>) -> Error {
        let token = self.current();
        let mut text = Vec::new();
        if let Some(message) = message {
            text.extend_from_slice(message.as_bytes());
            text.extend_from_slice(b". ");
        }
        text.extend_from_slice(b"Unexpected token \"");
        text.extend_from_slice(token.kind.as_str().as_bytes());
        text.extend_from_slice(b"\" of value \"");
        text.extend_from_slice(&token.display());
        text.extend_from_slice(format!("\" (\"{}\" expected", kind.as_str()).as_bytes());
        if let Some(value) = value {
            text.extend_from_slice(format!(" with value \"{value}\"").as_bytes());
        }
        text.extend_from_slice(b").");
        Error::syntax(&text, token.cursor, &self.expression, None)
    }

    pub(crate) fn is_eof(&self) -> bool {
        self.current().kind == Kind::Eof
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_operators_need_boundaries() {
        assert_eq!(operator_at(b"a in b", 2), Some("in"));
        assert_eq!(operator_at(b"a in[b]", 2), None);
        assert_eq!(operator_at(b"a.not b", 2), None);
        assert_eq!(operator_at(b"not", 0), None);
        assert_eq!(operator_at(b"not in(a)", 0), Some("not in"));
    }
}
