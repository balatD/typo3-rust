//! Port of `TYPO3\CMS\Core\TypoScript\Tokenizer\LosslessTokenizer`: the line stream of the
//! backend, with comments, invalid lines and the tokens the source is put together from again.

use crate::Error;
use crate::tokenizer::{
    ERR_ASSIGNMENT_IDENTIFIER, ERR_ASSIGNMENT_VALUE, ERR_BLOCK_IDENTIFIER, ERR_COPY_IDENTIFIER,
    ERR_FUNCTION_IDENTIFIER, ERR_REFERENCE_IDENTIFIER, ERR_UNSET_IDENTIFIER, Identifier, Line,
    SourceLine, Token, TokenType, ValueToken,
};
use typo3_core::php::{ltrim, skip_chars};

pub fn tokenize(source: &str) -> Result<Vec<SourceLine>, Error> {
    let vanilla: Vec<&str> = source.split('\n').collect();
    let last = vanilla.len() - 1;
    let lines = vanilla
        .iter()
        .enumerate()
        .map(|(number, line)| {
            let length = line.chars().count();
            let line_break = match line.ends_with('\r') {
                _ if number == last => None,
                true => Some(("\r\n", length - 1)),
                false => Some(("\n", length)),
            };
            (line.trim_end_matches('\r'), line_break)
        })
        .collect();
    let mut tokenizer = Tokenizer {
        lines,
        number: 0,
        column: 0,
        current: "",
        tokens: Vec::new(),
        identifier: Identifier::default(),
        out: Vec::new(),
    };
    let mut next = 0;
    while next < tokenizer.lines.len() {
        tokenizer.go_to(next);
        tokenizer.tokens.clear();
        tokenizer.line()?;
        next = tokenizer.number + 1;
    }
    Ok(tokenizer.out)
}

struct Tokenizer<'a> {
    /// The lines with their line break and its column.
    lines: Vec<(&'a str, Option<(&'static str, usize)>)>,
    number: usize,
    column: usize,
    current: &'a str,
    tokens: Vec<Token>,
    identifier: Identifier,
    out: Vec<SourceLine>,
}

impl<'a> Tokenizer<'a> {
    fn go_to(&mut self, number: usize) {
        self.number = number;
        self.column = 0;
        self.current = self.lines[number].0;
    }

    fn token(&self, kind: TokenType, value: &str, column: usize) -> Token {
        Token {
            kind,
            value: value.to_string(),
            line: self.number,
            column,
        }
    }

    fn push(&mut self, kind: TokenType, value: &str, column: usize) {
        let token = self.token(kind, value, column);
        self.tokens.push(token);
    }

    /// Adds the first `bytes` of the line as a token of ASCII characters and skips them.
    fn take(&mut self, kind: TokenType, bytes: usize) {
        self.push(kind, &self.current[..bytes], self.column);
        self.current = &self.current[bytes..];
        self.column += bytes;
    }

    fn skip(&mut self, chars: usize) {
        self.current = skip_chars(self.current, chars);
        self.column += chars;
    }

    fn line_break(&mut self) {
        if let Some((text, column)) = self.lines[self.number].1 {
            self.push(TokenType::Newline, text, column);
        }
    }

    fn finish(&mut self, line: Line) {
        let tokens = std::mem::take(&mut self.tokens);
        self.out.push(SourceLine { line, tokens });
    }

    fn line(&mut self) -> Result<(), Error> {
        self.blanks();
        let current = self.current;
        if current.is_empty() {
            self.line_break();
            if !self.tokens.is_empty() {
                self.finish(Line::Empty);
            }
        } else if current.starts_with('#') || current.starts_with("//") || current.starts_with("/*")
        {
            self.comment();
            self.finish(Line::Comment);
        } else if current.starts_with('[') {
            self.condition();
        } else if current.starts_with('}') {
            // the token holds the whole line, the comment behind the brace is there twice
            self.push(TokenType::BlockStop, current, self.column);
            self.skip(1);
            self.comment();
            self.finish(Line::BlockClose);
        } else if current.starts_with("@import") {
            self.import();
        } else if current.starts_with("<INCLUDE_TYPOSCRIPT:") {
            self.push(TokenType::Value, current, self.column);
            self.line_break();
            self.finish(Line::Invalid);
        } else {
            self.identifier_line()?;
        }
        Ok(())
    }

    fn blanks(&mut self) {
        let is_space = |c: char| matches!(c, ' ' | '\t' | '\r' | '\x0B' | '\x0C');
        let rest = self.current.trim_start_matches(is_space);
        let length = self.current.len() - rest.len();
        if length > 0 {
            self.take(TokenType::Blank, length);
        }
    }

    /// `makeComment()`: whatever is left of the line.
    fn comment(&mut self) {
        if self.current.starts_with("/*") {
            return self.multiline_comment();
        }
        if !self.current.is_empty() {
            let kind = if self.current.starts_with("//") {
                TokenType::CommentDoubleSlash
            } else {
                TokenType::CommentHash
            };
            self.push(kind, self.current, self.column);
        }
        self.line_break();
    }

    fn multiline_comment(&mut self) {
        self.take(TokenType::CommentMultilineStart, 2);
        loop {
            if let Some(body) = self.current.strip_suffix("*/") {
                if !body.is_empty() {
                    self.push(TokenType::Value, body, self.column);
                }
                let column = self.column + body.chars().count();
                self.push(TokenType::CommentMultilineStop, "*/", column);
                self.line_break();
                return;
            }
            if !self.current.is_empty() {
                self.push(TokenType::Value, self.current, self.column);
            }
            self.line_break();
            if self.number + 1 >= self.lines.len() {
                return;
            }
            self.go_to(self.number + 1);
        }
    }

    fn rest_as_comment(&mut self, line: Line) {
        self.blanks();
        self.comment();
        self.finish(line);
    }

    fn condition(&mut self) {
        self.push(TokenType::ConditionStart, "[", self.column);
        let upper = self.current.to_ascii_uppercase();
        for (marker, kind, line) in [
            ("[ELSE]", TokenType::ConditionElse, Line::ConditionElse),
            ("[END]", TokenType::ConditionEnd, Line::ConditionStop),
            ("[GLOBAL]", TokenType::ConditionGlobal, Line::ConditionStop),
        ] {
            if upper.starts_with(marker) {
                let stop = marker.len() - 1;
                self.push(kind, &self.current[1..stop], self.column + 1);
                self.push(TokenType::ConditionStop, "]", self.column + stop);
                self.skip(marker.len());
                self.rest_as_comment(line);
                return;
            }
        }
        let mut body = String::new();
        let mut count = 0;
        let mut brackets = 1;
        for c in self.current[1..].chars() {
            if c == '[' {
                brackets += 1;
            } else if c == ']' {
                brackets -= 1;
                if brackets == 0 {
                    break;
                }
            }
            body.push(c);
            count += 1;
        }
        if count > 0 {
            self.push(TokenType::Value, &body, self.column + 1);
        }
        if brackets > 0 {
            self.line_break();
            self.finish(Line::Invalid);
            return;
        }
        self.push(TokenType::ConditionStop, "]", self.column + count + 1);
        self.skip(count + 2);
        self.rest_as_comment(if count > 0 {
            Line::Condition(body)
        } else {
            Line::Invalid
        });
    }

    fn import(&mut self) {
        self.take(TokenType::ImportKeyword, 7);
        self.blanks();
        if !self.current.starts_with(['\'', '"']) {
            self.comment();
            self.finish(Line::Invalid);
            return;
        }
        self.push(TokenType::ImportStart, &self.current[..1], self.column);
        let rest = &self.current[1..];
        let end = rest.find(['\'', '"']);
        let body = &rest[..end.unwrap_or(rest.len())];
        let line = if body.is_empty() {
            Line::Invalid
        } else {
            self.push(TokenType::Value, body, self.column + 1);
            Line::Import(body.to_string())
        };
        let Some(end) = end else {
            self.line_break();
            self.finish(line);
            return;
        };
        let count = body.chars().count();
        let column = self.column + count + 1;
        self.push(TokenType::ImportStop, &rest[end..end + 1], column);
        self.skip(count + 2);
        self.rest_as_comment(line);
    }

    fn identifier_line(&mut self) -> Result<(), Error> {
        let Some(position) = self.identifier_until_stop_char(false) else {
            self.finish(Line::Invalid);
            return Ok(());
        };
        self.skip(position);
        self.blanks();
        let current = self.current;
        if current.starts_with("=<") {
            self.copy_or_reference(true)
        } else if current.starts_with('=') {
            self.assignment()
        } else if current.starts_with('{') {
            self.block_start()
        } else if current.starts_with('>') {
            self.unset()
        } else if current.starts_with('<') {
            self.copy_or_reference(false)
        } else if current.starts_with('(') {
            self.multiline_assignment()
        } else if current.starts_with(":=") {
            self.function()
        } else {
            // other lines are lost, as upstream
            if current.is_empty()
                || current.starts_with('#')
                || current.starts_with("//")
                || current.starts_with("/*")
            {
                self.comment();
                self.finish(Line::Invalid);
            }
            Ok(())
        }
    }

    /// The length of the identifier path in characters, `None` when it ends the line.
    fn identifier_until_stop_char(&mut self, relative: bool) -> Option<usize> {
        self.identifier = Identifier {
            parts: Vec::new(),
            relative,
        };
        let chars: Vec<char> = self.current.chars().collect();
        let mut position = 0;
        let mut start = self.column;
        let mut body = String::new();
        loop {
            let c = chars.get(position).copied();
            let next = chars.get(position + 1).copied();
            let stop = match c {
                None => true,
                Some(c) => {
                    position > 0
                        && (matches!(c, ' ' | '\t' | '=' | '<' | '>' | '{' | '(')
                            || (c == ':' && next == Some('=')))
                }
            };
            if stop || (c == Some('.')) {
                if !body.is_empty() {
                    self.push(TokenType::Identifier, &body, start);
                    self.identifier.parts.push(std::mem::take(&mut body));
                }
                if c.is_none() {
                    self.line_break();
                    return None;
                }
                if stop {
                    return Some(position);
                }
                self.push(TokenType::Dot, ".", self.column + position);
                position += 1;
                start = self.column + position;
            } else if c == Some('\\') && next == Some('.') {
                body.push('.');
                position += 2;
            } else {
                body.extend(c);
                position += 1;
            }
        }
    }

    fn block_start(&mut self) -> Result<(), Error> {
        self.take(TokenType::BlockStart, 1);
        self.blanks();
        let identifier = std::mem::take(&mut self.identifier);
        let one_line = self.current.starts_with('}');
        if !one_line {
            self.comment();
        }
        if identifier.parts.is_empty() {
            return Err(ERR_BLOCK_IDENTIFIER);
        }
        self.finish(Line::BlockOpen(identifier));
        if one_line {
            self.take(TokenType::BlockStop, 1);
            self.comment();
            self.finish(Line::BlockClose);
        }
        Ok(())
    }

    fn unset(&mut self) -> Result<(), Error> {
        self.take(TokenType::OperatorUnset, 1);
        let identifier = std::mem::take(&mut self.identifier);
        if identifier.parts.is_empty() {
            return Err(ERR_UNSET_IDENTIFIER);
        }
        self.rest_as_comment(Line::Unset(identifier));
        Ok(())
    }

    fn assignment(&mut self) -> Result<(), Error> {
        self.take(TokenType::OperatorAssignment, 1);
        self.blanks();
        let mut value = Vec::new();
        self.value(&mut value, self.current, self.column);
        self.line_break();
        self.finish_assignment(value)
    }

    fn finish_assignment(&mut self, value: Vec<ValueToken>) -> Result<(), Error> {
        let identifier = std::mem::take(&mut self.identifier);
        if identifier.parts.is_empty() {
            return Err(ERR_ASSIGNMENT_IDENTIFIER);
        }
        if value.is_empty() {
            return Err(ERR_ASSIGNMENT_VALUE);
        }
        self.finish(Line::Assignment { identifier, value });
        Ok(())
    }

    fn multiline_assignment(&mut self) -> Result<(), Error> {
        self.take(TokenType::OperatorMultilineStart, 1);
        let mut value = Vec::new();
        let mut is_first_line = true;
        let mut is_second_line = false;
        let mut previous_break = None;
        loop {
            if ltrim(self.current).starts_with(')') {
                self.blanks();
                self.take(TokenType::OperatorMultilineStop, 1);
                self.blanks();
                self.comment();
                if value.is_empty() {
                    self.finish(Line::Invalid);
                    return Ok(());
                }
                return self.finish_assignment(value);
            }
            let line_break = self.lines[self.number].1.map(|(text, _)| text);
            if is_first_line && let Some(body) = self.current.strip_suffix(')') {
                if body.len() > 1 {
                    self.value(&mut value, body, self.column);
                    let column = self.column + body.chars().count();
                    self.push(TokenType::OperatorMultilineStop, ")", column);
                    self.line_break();
                    value.extend(line_break.map(ValueToken::line_break));
                    return self.finish_assignment(value);
                }
                let column = self.column + body.len();
                self.push(TokenType::OperatorMultilineStop, ")", column);
                self.line_break();
                self.finish(Line::Invalid);
                return Ok(());
            }
            let has_value = !self.current.is_empty();
            if is_first_line && has_value {
                self.value(&mut value, self.current, self.column);
                value.extend(line_break.map(ValueToken::line_break));
            }
            if !is_first_line {
                if !is_second_line {
                    value.extend(previous_break.map(ValueToken::line_break));
                }
                if has_value {
                    self.value(&mut value, self.current, self.column);
                }
            }
            previous_break = line_break;
            self.line_break();
            if self.number + 1 >= self.lines.len() {
                self.finish(Line::Invalid);
                return Ok(());
            }
            is_second_line = is_first_line;
            is_first_line = false;
            self.go_to(self.number + 1);
        }
    }

    fn copy_or_reference(&mut self, is_reference: bool) -> Result<(), Error> {
        if is_reference {
            self.take(TokenType::OperatorReference, 2);
        } else {
            self.take(TokenType::OperatorCopy, 1);
        }
        self.blanks();
        let identifier = std::mem::take(&mut self.identifier);
        self.identifier_at_end_of_line();
        let source = std::mem::take(&mut self.identifier);
        if source.parts.is_empty() {
            self.finish(Line::Invalid);
            return Ok(());
        }
        if identifier.parts.is_empty() {
            return Err(if is_reference {
                ERR_REFERENCE_IDENTIFIER
            } else {
                ERR_COPY_IDENTIFIER
            });
        }
        self.finish(if is_reference {
            Line::Reference { identifier, source }
        } else {
            Line::Copy { identifier, source }
        });
        Ok(())
    }

    fn identifier_at_end_of_line(&mut self) {
        let current = self.current;
        if current.is_empty() {
            return;
        }
        if current.starts_with('#') || current.starts_with("//") || current.starts_with("/*") {
            return self.comment();
        }
        let relative = current.starts_with('.');
        if relative {
            self.take(TokenType::Dot, 1);
            // this token has no line upstream
            self.tokens.last_mut().expect("just added").line = 0;
        }
        if let Some(position) = self.identifier_until_stop_char(relative) {
            self.skip(position);
            self.blanks();
            self.comment();
        }
    }

    fn function(&mut self) -> Result<(), Error> {
        self.take(TokenType::OperatorFunction, 2);
        self.blanks();
        let Some(name_length) = self.current.find('(') else {
            if !self.current.is_empty() {
                self.push(TokenType::FunctionName, self.current, self.column);
            }
            self.line_break();
            self.finish(Line::Invalid);
            return Ok(());
        };
        if name_length == 0 {
            self.comment();
            self.finish(Line::Invalid);
            return Ok(());
        }
        let name = &self.current[..name_length];
        self.push(TokenType::FunctionName, name, self.column);
        let name_chars = name.chars().count();
        self.push(TokenType::FunctionValueStart, "(", self.column + name_chars);
        let body_start = name_chars + 1;
        let rest = &self.current[name_length + 1..];
        let mut level = 0;
        let end = rest.char_indices().find_map(|(index, c)| {
            match c {
                '(' => level += 1,
                ')' if level == 0 => return Some(index),
                ')' => level -= 1,
                _ => {}
            }
            None
        });
        let body = &rest[..end.unwrap_or(rest.len())];
        if end.is_none() {
            if !body.is_empty() {
                self.push(TokenType::Value, body, body_start);
            }
            self.line_break();
            self.finish(Line::Invalid);
            return Ok(());
        }
        let mut argument = Vec::new();
        if !body.is_empty() {
            self.value(&mut argument, body, self.column + body_start);
        }
        let length = body_start + body.chars().count();
        self.push(TokenType::FunctionValueStop, ")", self.column + length);
        self.skip(length + 1);
        self.blanks();
        self.comment();
        let identifier = std::mem::take(&mut self.identifier);
        if identifier.parts.is_empty() {
            return Err(ERR_FUNCTION_IDENTIFIER);
        }
        self.finish(Line::Function {
            identifier,
            name: name.to_string(),
            argument,
        });
        Ok(())
    }

    /// `parseValueForConstants()`: adds the tokens to the line and to the value.
    fn value(&mut self, stream: &mut Vec<ValueToken>, value: &str, column: usize) {
        if !value.contains("{$") {
            self.push(TokenType::Value, value, column);
            stream.push(ValueToken::Value(value.to_string()));
            return;
        }
        let chars: Vec<char> = value.chars().collect();
        let mut in_constant = false;
        let mut position = 0;
        let mut last_end = 0;
        let mut current = String::new();
        // not reset when a constant starts, see the lossy tokenizer
        let mut length = 0;
        while let Some(&c) = chars.get(position) {
            if c == '{' && chars.get(position + 1) == Some(&'$') {
                in_constant = true;
                if length > 0 {
                    self.push(TokenType::Value, &current, column + last_end);
                    stream.push(ValueToken::Value(current));
                    last_end = position;
                }
                current = "{$".to_string();
                position += 2;
            } else if in_constant && c == '}' {
                current.push('}');
                self.push(TokenType::Constant, &current, column + last_end);
                stream.push(ValueToken::Constant(std::mem::take(&mut current)));
                position += 1;
                length = 0;
                last_end = position;
                in_constant = false;
            } else {
                position += 1;
                length += 1;
                current.push(c);
            }
        }
        if length > 0 {
            self.push(TokenType::Value, &current, column + last_end);
            stream.push(ValueToken::Value(current));
        }
    }
}
