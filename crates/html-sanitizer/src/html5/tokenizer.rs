//! `Masterminds\HTML5\Parser\Tokenizer` in HTML mode, with the `rawText()` of
//! `TYPO3\HtmlSanitizer\Parser\Tokenizer`, which accepts whitespace before `>` of the end tag.
//!
//! `None` stands for PHP's `false` at EOF; comparisons keep PHP's loose semantics where the
//! upstream code uses `==`.

use super::elements;
use super::scanner::Scanner;
use super::tree_builder::TreeBuilder;
use crate::Error;

const FFFD: &[u8] = "\u{fffd}".as_bytes();

/// `$attributes` of a start tag: names in order of appearance, values `null` without `=`.
pub type Attributes = Vec<(Vec<u8>, Option<Vec<u8>>)>;

pub struct Tokenizer<'a> {
    scanner: Scanner,
    events: &'a mut TreeBuilder,
    text: Vec<u8>,
    carry_on: bool,
    text_mode: i32,
    until_tag: Option<Vec<u8>>,
}

fn is_alpha(token: Option<u8>) -> bool {
    token.is_some_and(|c| c.is_ascii_alphabetic())
}

/// `false == $token`: EOF and the string "0".
fn loosely_false(token: Option<u8>) -> bool {
    matches!(token, None | Some(b'0'))
}

impl<'a> Tokenizer<'a> {
    pub fn new(scanner: Scanner, events: &'a mut TreeBuilder) -> Self {
        Self {
            scanner,
            events,
            text: Vec::new(),
            carry_on: true,
            text_mode: 0,
            until_tag: None,
        }
    }

    pub fn parse(&mut self) -> Result<(), Error> {
        while self.carry_on {
            self.consume_data()?;
        }
        Ok(())
    }

    fn set_text_mode(&mut self, mode: i32, until_tag: Option<Vec<u8>>) {
        self.text_mode = mode & (elements::TEXT_RAW | elements::TEXT_RCDATA);
        self.until_tag = until_tag;
    }

    fn consume_data(&mut self) -> Result<(), Error> {
        let mut token = self.scanner.current();
        if token == Some(b'&') {
            let reference = self.decode_character_reference(false);
            self.text.extend_from_slice(&reference);
            token = self.scanner.current();
        }
        if token == Some(b'<') {
            self.flush_buffer()?;
            token = self.scanner.next_char();
            match token {
                None => {}
                Some(b'!') => self.markup_declaration()?,
                Some(b'/') => {
                    self.end_tag()?;
                }
                Some(b'?') => self.processing_instruction()?,
                Some(c) if c.is_ascii_alphabetic() => self.tag_name()?,
                Some(_) => {
                    self.character_data()?;
                }
            }
            token = self.scanner.current();
        }
        match token {
            None => self.eof()?,
            Some(token) => match self.text_mode {
                elements::TEXT_RAW => {
                    self.raw_text(Some(token))?;
                }
                elements::TEXT_RCDATA => {
                    self.rcdata(Some(token))?;
                }
                _ => {
                    if token == b'<' || token == b'&' {
                    } else if token == 0 {
                        self.text.push(token);
                        self.scanner.consume(1);
                    } else if let Some(chars) = self.scanner.chars_until(b"<&\0") {
                        self.text.extend_from_slice(&chars);
                    }
                }
            },
        }
        Ok(())
    }

    fn character_data(&mut self) -> Result<bool, Error> {
        let token = self.scanner.current();
        if token.is_none() {
            return Ok(false);
        }
        match self.text_mode {
            elements::TEXT_RAW => self.raw_text(token),
            elements::TEXT_RCDATA => self.rcdata(token),
            _ => {
                if matches!(token, Some(b'<' | b'&')) {
                    return Ok(false);
                }
                Ok(self.text_token(token))
            }
        }
    }

    fn text_token(&mut self, token: Option<u8>) -> bool {
        let Some(token) = token else {
            return false;
        };
        self.text.push(token);
        self.scanner.consume(1);
        true
    }

    /// `rawText()` of the TYPO3 tokenizer.
    fn raw_text(&mut self, mut token: Option<u8>) -> Result<bool, Error> {
        let Some(until_tag) = self.until_tag.clone() else {
            return Ok(self.text_token(token));
        };
        let mut sequence = b"</".to_vec();
        sequence.extend_from_slice(&until_tag);
        let mut text = Vec::new();
        let case_sensitive = !elements::is_html5_element(&until_tag);
        while let Some(c) = token {
            if c == b'<' && self.scanner.sequence_matches(&sequence, case_sensitive) {
                break;
            }
            text.push(c);
            token = self.scanner.next_char();
        }
        if token.is_none() {
            self.events.text(&text);
            self.set_text_mode(0, None);
            return Ok(false);
        }
        let mut length = sequence.len();
        self.scanner.consume(length);
        length += self.scanner.whitespace().unwrap_or(0);
        self.scanner.unconsume(length);
        self.events.text(&text);
        self.set_text_mode(0, None);
        self.end_tag()
    }

    fn rcdata(&mut self, mut token: Option<u8>) -> Result<bool, Error> {
        let Some(until_tag) = self.until_tag.clone() else {
            return Ok(self.text_token(token));
        };
        let mut sequence = b"</".to_vec();
        sequence.extend_from_slice(&until_tag);
        let mut text = Vec::new();
        let case_sensitive = !elements::is_html5_element(&until_tag);
        while let Some(c) = token {
            if c == b'<' && self.scanner.sequence_matches(&sequence, case_sensitive) {
                break;
            }
            if c == b'&' {
                text.extend_from_slice(&self.decode_character_reference(false));
                token = self.scanner.current();
            } else {
                text.push(c);
                token = self.scanner.next_char();
            }
        }
        let mut length = sequence.len();
        self.scanner.consume(length);
        length += self.scanner.whitespace().unwrap_or(0);
        self.scanner.unconsume(length);
        self.events.text(&text);
        self.set_text_mode(0, None);
        self.end_tag()
    }

    fn eof(&mut self) -> Result<(), Error> {
        self.flush_buffer()?;
        self.carry_on = false;
        Ok(())
    }

    fn markup_declaration(&mut self) -> Result<(), Error> {
        let token = self.scanner.next_char();
        if token == Some(b'-') && self.scanner.peek() == Some(b'-') {
            self.scanner.consume(2);
            return self.comment();
        } else if matches!(token, Some(b'D' | b'd')) {
            return self.doctype();
        } else if token == Some(b'[') {
            return self.cdata_section();
        }
        self.bogus_comment(b"<!")
    }

    fn end_tag(&mut self) -> Result<bool, Error> {
        if self.scanner.current() != Some(b'/') {
            return Ok(false);
        }
        let token = self.scanner.next_char();
        if !is_alpha(token) {
            if token.is_none() || token == Some(0) {
                return Ok(false);
            }
            self.bogus_comment(b"</")?;
            return Ok(true);
        }
        let name = self
            .scanner
            .chars_until(b"\n\x0c \t>")
            .unwrap_or_default()
            .to_ascii_lowercase();
        self.scanner.whitespace();
        if self.scanner.current() != Some(b'>') {
            self.scanner.chars_until(b">");
        }
        self.events.end_tag(&name)?;
        self.scanner.consume(1);
        Ok(true)
    }

    fn tag_name(&mut self) -> Result<(), Error> {
        let name = self
            .scanner
            .chars_while(b":_-0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz")
            .unwrap_or_default()
            .to_ascii_lowercase();
        let mut attributes = Attributes::new();
        let mut self_close = false;
        loop {
            self.scanner.whitespace();
            if self.attribute(&mut attributes).is_err() {
                // ParseError: a start tag inside the attributes
                self_close = false;
                break;
            }
            if self.is_tag_end(&mut self_close) {
                break;
            }
        }
        let mode = self.events.start_tag(&name, attributes, self_close)?;
        self.set_text_mode(mode, Some(name));
        self.scanner.consume(1);
        Ok(())
    }

    fn is_tag_end(&mut self, self_close: &mut bool) -> bool {
        let token = self.scanner.current();
        if token == Some(b'/') {
            self.scanner.consume(1);
            self.scanner.whitespace();
            let token = self.scanner.current();
            if token == Some(b'>') {
                *self_close = true;
                return true;
            }
            return token.is_none();
        }
        token == Some(b'>') || token.is_none()
    }

    /// `attribute()`; `Err` where upstream throws a `ParseError` for `<` in the attributes.
    fn attribute(&mut self, attributes: &mut Attributes) -> Result<bool, ()> {
        let token = self.scanner.current();
        if matches!(token, None | Some(b'/' | b'>')) {
            return Ok(false);
        }
        if token == Some(b'<') {
            self.scanner.unconsume(1);
            return Err(());
        }
        let mut name = self
            .scanner
            .chars_until(b"/>=\n\x0c\t ")
            .unwrap_or_default()
            .to_ascii_lowercase();
        if name.is_empty() {
            // Only "=" gets here
            name = self.scanner.current().map(|c| vec![c]).unwrap_or_default();
            self.scanner.consume(1);
        }
        let valid = !name.iter().any(
            |c| matches!(c, 0x01..=0x2c | b'/' | 0x3b..=0x40 | 0x5b..=0x5e | 0x60 | 0x7b..=0x7f),
        ) && !matches!(name.first(), Some(b'0'..=b'9' | b'.' | b'-'));
        self.scanner.whitespace();
        let value = self.attribute_value();
        if valid && !attributes.iter().any(|(existing, _)| *existing == name) {
            attributes.push((name, value));
        }
        Ok(true)
    }

    fn attribute_value(&mut self) -> Option<Vec<u8>> {
        if self.scanner.current() != Some(b'=') {
            return None;
        }
        self.scanner.consume(1);
        self.scanner.whitespace();
        match self.scanner.current() {
            Some(b'\n' | b'\x0c' | b' ' | b'\t') => None,
            Some(quote @ (b'"' | b'\'')) => {
                self.scanner.consume(1);
                Some(self.quoted_attribute_value(quote))
            }
            Some(b'>') => None,
            _ => Some(self.unquoted_attribute_value()),
        }
    }

    fn quoted_attribute_value(&mut self, quote: u8) -> Vec<u8> {
        let mut value = Vec::new();
        while let Some(tokens) = self.scanner.chars_until(&[quote, b'&']) {
            value.extend_from_slice(&tokens);
            if self.scanner.current() == Some(b'&') {
                value.extend_from_slice(&self.decode_character_reference(true));
                continue;
            }
            break;
        }
        self.scanner.consume(1);
        value
    }

    fn unquoted_attribute_value(&mut self) -> Vec<u8> {
        let mut value = Vec::new();
        let mut token = self.scanner.current();
        while let Some(c) = token {
            match c {
                b'\n' | b'\x0c' | b' ' | b'\t' | b'>' => break,
                b'&' => {
                    value.extend_from_slice(&self.decode_character_reference(true));
                    token = self.scanner.current();
                }
                b'\'' | b'"' | b'<' | b'=' | b'`' => {
                    value.push(c);
                    token = self.scanner.next_char();
                }
                _ => {
                    if let Some(chars) = self.scanner.chars_until(b"\t\n\x0c >&\"'<=`") {
                        value.extend_from_slice(&chars);
                    }
                    token = self.scanner.current();
                }
            }
        }
        value
    }

    fn bogus_comment(&mut self, leading: &[u8]) -> Result<(), Error> {
        let mut comment = leading.to_vec();
        if let Some(tokens) = self.scanner.chars_until(b">") {
            comment.extend_from_slice(&tokens);
        }
        if let Some(token) = self.scanner.current() {
            comment.push(token);
        }
        self.flush_buffer()?;
        self.events.comment(&comment);
        self.scanner.consume(1);
        Ok(())
    }

    fn comment(&mut self) -> Result<(), Error> {
        let mut token = self.scanner.current();
        let mut comment = Vec::new();
        if token == Some(b'>') {
            self.events.comment(b"");
            self.scanner.consume(1);
            return Ok(());
        }
        let mut replacement = None;
        if token == Some(0) {
            replacement = Some(FFFD);
            token = None;
        }
        while !self.is_comment_end() {
            if let Some(replacement) = replacement.take() {
                comment.extend_from_slice(replacement);
            } else if let Some(c) = token {
                comment.push(c);
            }
            token = self.scanner.next_char();
        }
        self.events.comment(&comment);
        self.scanner.consume(1);
        Ok(())
    }

    fn is_comment_end(&mut self) -> bool {
        let token = self.scanner.current();
        if token.is_none() {
            return true;
        }
        if token != Some(b'-') || self.scanner.peek() != Some(b'-') {
            return false;
        }
        self.scanner.consume(2);
        if self.scanner.current() == Some(b'>') {
            return true;
        }
        if self.scanner.current() == Some(b'!') && self.scanner.peek() == Some(b'>') {
            self.scanner.consume(1);
            return true;
        }
        self.scanner.unconsume(2);
        false
    }

    /// `doctype()`: the doctype event is ignored in fragments, only the input is consumed.
    fn doctype(&mut self) -> Result<(), Error> {
        if self.scanner.sequence_matches(b"DOCTYPE", false) {
            self.scanner.consume(7);
        } else {
            let chars = self
                .scanner
                .chars_while(b"DOCTYPEdoctype")
                .unwrap_or_default();
            let mut leading = b"<!".to_vec();
            leading.extend_from_slice(&chars);
            return self.bogus_comment(&leading);
        }
        self.scanner.whitespace();
        let token = self.scanner.current();
        if token.is_none() {
            self.eof()?;
            return Ok(());
        }
        let name = self.scanner.chars_until(b" \n\x0c>").unwrap_or_default();
        let token = self.scanner.current();
        if token.is_none() {
            return Ok(());
        }
        if token == Some(b'>') {
            self.scanner.consume(1);
            return Ok(());
        }
        let _ = name;
        self.scanner.whitespace();
        let public = self
            .scanner
            .get_ascii_alpha()
            .unwrap_or_default()
            .to_ascii_uppercase();
        let white = self.scanner.whitespace();
        if (public == b"PUBLIC" || public == b"SYSTEM") && white.is_some_and(|white| white > 0) {
            if !self.quoted_string(b"\0>") {
                return Ok(());
            }
            if self.scanner.current().is_none() {
                return Ok(());
            }
            self.scanner.whitespace();
            if self.scanner.current() == Some(b'>') {
                self.scanner.consume(1);
                return Ok(());
            }
            self.scanner.chars_until(b">");
            self.scanner.consume(1);
            return Ok(());
        }
        self.scanner.chars_until(b">");
        self.scanner.consume(1);
        Ok(())
    }

    /// `quotedString()`: whether there was a quoted string.
    fn quoted_string(&mut self, stop_chars: &[u8]) -> bool {
        let token = self.scanner.current();
        let Some(quote @ (b'"' | b'\'')) = token else {
            return false;
        };
        self.scanner.consume(1);
        let mut stop = vec![quote];
        stop.extend_from_slice(stop_chars);
        self.scanner.chars_until(&stop);
        if self.scanner.current() == Some(quote) {
            self.scanner.consume(1);
        }
        true
    }

    fn cdata_section(&mut self) -> Result<(), Error> {
        let mut cdata = Vec::new();
        self.scanner.consume(1);
        let chars = self.scanner.chars_while(b"CDAT");
        if chars.as_deref() != Some(b"CDATA") || self.scanner.current() != Some(b'[') {
            let mut leading = b"<![".to_vec();
            leading.extend_from_slice(&chars.unwrap_or_default());
            return self.bogus_comment(&leading);
        }
        let mut token = self.scanner.next_char();
        loop {
            let Some(c) = token else {
                let mut leading = b"<![CDATA[".to_vec();
                leading.extend_from_slice(&cdata);
                return self.bogus_comment(&leading);
            };
            cdata.push(c);
            token = self.scanner.next_char();
            if self.scanner.sequence_matches(b"]]>", true) {
                break;
            }
        }
        self.scanner.consume(3);
        self.events.cdata(&cdata);
        Ok(())
    }

    fn processing_instruction(&mut self) -> Result<(), Error> {
        if self.scanner.current() != Some(b'?') {
            return Ok(());
        }
        let token = self.scanner.next_char();
        let name = self.scanner.get_ascii_alpha();
        let white = self.scanner.whitespace();
        let name_length = name.as_ref().map_or(0, Vec::len);
        if name_length == 0 || white.unwrap_or(0) == 0 || loosely_false(self.scanner.current()) {
            let mut leading = b"<?".to_vec();
            leading.extend(token);
            leading.extend_from_slice(&name.unwrap_or_default());
            return self.bogus_comment(&leading);
        }
        let name = name.unwrap_or_default();
        let mut data = Vec::new();
        while !(self.scanner.current() == Some(b'?') && self.scanner.peek() == Some(b'>')) {
            data.extend(self.scanner.current());
            if self.scanner.next_char().is_none() {
                self.events.processing_instruction(&name, &data)?;
                return Ok(());
            }
        }
        self.scanner.consume(2);
        self.events.processing_instruction(&name, &data)?;
        Ok(())
    }

    fn flush_buffer(&mut self) -> Result<(), Error> {
        if self.text.is_empty() {
            return Ok(());
        }
        let text = std::mem::take(&mut self.text);
        self.events.text(&text);
        Ok(())
    }

    /// `decodeCharacterReference()`.
    fn decode_character_reference(&mut self, in_attribute: bool) -> Vec<u8> {
        let token = self.scanner.next_char();
        let start = self.scanner.position();
        let Some(token) = token else {
            return b"&".to_vec();
        };
        if matches!(token, b'\t' | b'\n' | b'\x0c' | b' ' | b'&' | b'<') {
            return b"&".to_vec();
        }
        let entity: Vec<u8>;
        if token == b'#' {
            let Some(token) = self.scanner.next_char() else {
                self.scanner.unconsume(1);
                return b"&".to_vec();
            };
            if token == b'x' || token == b'X' {
                self.scanner.next_char();
                let hex = self.scanner.get_hex();
                // empty(): "", "0" and false
                if hex
                    .as_deref()
                    .is_none_or(|hex| hex.is_empty() || hex == b"0")
                {
                    self.scanner.unconsume(2);
                    return b"&".to_vec();
                }
                entity = lookup_hex(&hex.unwrap_or_default());
            } else {
                let Some(numeric) = self.scanner.get_numeric() else {
                    self.scanner.unconsume(2);
                    return b"&".to_vec();
                };
                entity = lookup_decimal(&numeric);
            }
        } else if token == b'=' && in_attribute {
            return b"&".to_vec();
        } else {
            let name = self.scanner.get_ascii_alpha_num();
            match name.as_deref().and_then(lookup_name) {
                Some(found) => entity = found.as_bytes().to_vec(),
                None => {
                    let consumed = self.scanner.position() - start;
                    self.scanner.unconsume(consumed);
                    return b"&".to_vec();
                }
            }
        }
        if self.scanner.current() == Some(b';') {
            self.scanner.consume(1);
            return entity;
        }
        let consumed = self.scanner.position() - start;
        self.scanner.unconsume(consumed);
        b"&".to_vec()
    }
}

/// `CharacterReference::lookupName()`.
fn lookup_name(name: &[u8]) -> Option<&'static str> {
    let name = std::str::from_utf8(name).ok()?;
    super::entities::BY_NAME
        .binary_search_by(|(key, _)| key.cmp(&name))
        .ok()
        .map(|index| super::entities::BY_NAME[index].1)
}

/// `CharacterReference::lookupDecimal()`: `mb_decode_numericentity('&#' . $int . ';')`.
fn lookup_decimal(number: &[u8]) -> Vec<u8> {
    let mut entity = b"&#".to_vec();
    entity.extend_from_slice(number);
    entity.push(b';');
    typo3_php::mbstring::mb_decode_numericentity(&entity, &[[0, 0x2ffff, 0, 0xffff]])
}

/// `CharacterReference::lookupHex()`: `hexdec()` turned into a string.
fn lookup_hex(hex: &[u8]) -> Vec<u8> {
    let number = match typo3_php::standard::hexdec(hex) {
        typo3_php::Value::Int(number) => number.to_string(),
        typo3_php::Value::Float(number) => typo3_php::php::float_to_string(number),
        _ => String::new(),
    };
    lookup_decimal(number.as_bytes())
}
