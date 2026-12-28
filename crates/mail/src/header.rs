//! `Symfony\Component\Mime\Header`: folding and encoded words, and the quoted-printable encoders.

use typo3_php::pcre::{SPLIT_DELIM_CAPTURE, preg_match, preg_split};
use typo3_php::string::{replace_all, rfind};

const LINE_LENGTH: usize = 76;

/// `AbstractHeader::PHRASE_PATTERN`, written by `oracle/generate.php`.
const PHRASE_PATTERN: &str = include_str!("phrase_pattern.txt");

fn matches(pattern: &str, subject: &[u8]) -> bool {
    matches!(preg_match(pattern.as_bytes(), subject), Ok(Some(_)))
}

/// `tokenNeedsEncoding()`, for the names of a `MailboxListHeader` or other text.
fn needs_encoding(token: &str, mailbox: bool) -> bool {
    token.bytes().any(|c| {
        (c < b' ' && c != b'\t') || c >= 0x7f || (mailbox && b"()<>[]:;@,.\"".contains(&c))
    })
}

/// Pieces that start with each space or tab.
fn split_before_blank(text: &str) -> Vec<String> {
    strings(preg_split(b"~(?=[\\t ])~", text.as_bytes(), -1, 0))
}

fn strings<E>(pieces: std::result::Result<Vec<Vec<u8>>, E>) -> Vec<String> {
    pieces
        .unwrap_or_default()
        .iter()
        .map(|piece| String::from_utf8_lossy(piece).into_owned())
        .collect()
}

/// `getEncodableWordTokens()`: neighbours that need encoding are one token.
fn encodable_tokens(text: &str, mailbox: bool) -> Vec<String> {
    let needs = |token: &str| needs_encoding(token, mailbox);
    let mut tokens = Vec::new();
    let mut encoded = String::new();
    for token in split_before_blank(text) {
        if needs(&token) {
            encoded += &token;
        } else {
            if !encoded.is_empty() {
                tokens.push(std::mem::take(&mut encoded));
            }
            tokens.push(token);
        }
    }
    if !encoded.is_empty() {
        tokens.push(encoded);
    }
    let blank = |token: &String| !token.is_empty() && token.bytes().all(|c| b" \t".contains(&c));
    let mut i = 1;
    while i + 1 < tokens.len() {
        let mut j = i;
        while tokens.get(j).is_some_and(blank) {
            j += 1;
        }
        if j > i && j < tokens.len() && needs(&tokens[i - 1]) && needs(&tokens[j]) {
            let gap: String = tokens.drain(i..=j).collect();
            tokens[i - 1] += &gap;
        } else {
            i += 1;
        }
    }
    tokens
}

/// `encodeWords()`; without `used` the first line has the name of the header.
pub(crate) fn encode_words(name: &str, text: &str, used: Option<usize>, mailbox: bool) -> String {
    let mut used = used;
    let mut value = String::new();
    for token in encodable_tokens(text, mailbox) {
        if !needs_encoding(&token, mailbox) {
            value += &token;
            continue;
        }
        let word = token.strip_prefix([' ', '\t']).unwrap_or(&token);
        value += &token[..token.len() - word.len()];
        let used = *used.get_or_insert(name.len() + 2 + value.len());
        value += &encoded_word(word, used);
    }
    value
}

/// `getTokenAsEncodedWord()`.
fn encoded_word(token: &str, first_line_offset: usize) -> String {
    let offset = if first_line_offset >= 75 {
        0
    } else {
        first_line_offset
    };
    let lines = encode_header_text(token, offset, 75 - "=?utf-8?Q??=".len());
    let words: Vec<String> = lines
        .split("\r\n")
        .map(|line| format!("=?utf-8?Q?{line}?="))
        .collect();
    words.join("\r\n ")
}

/// `QpMimeHeaderEncoder::encodeString()`.
fn encode_header_text(text: &str, first_line_offset: usize, line_length: usize) -> String {
    let mut limit = line_length as i64 - first_line_offset as i64;
    let mut lines = vec![String::new()];
    let mut length = 0;
    let characters: Vec<char> = text.chars().collect();
    for characters in characters.chunks(4) {
        let mut encoded = String::new();
        for byte in characters.iter().collect::<String>().bytes() {
            if byte.is_ascii_alphanumeric() || b" !*+-/".contains(&byte) {
                encoded.push(byte.into());
            } else {
                encoded += &format!("={byte:02X}");
            }
        }
        let line_break = encoded.find("=0D=0A");
        let current = lines.last_mut().expect("there is a line");
        let new_length = length + line_break.unwrap_or(encoded.len());
        if !typo3_fluid_typo3::php::php_empty(current) && new_length as i64 >= limit {
            lines.push(encoded.clone());
            limit = line_length as i64;
            length = 0;
        } else {
            *current += &encoded;
        }
        match rfind(encoded.as_bytes(), b"=0D=0A") {
            Some(position) => length = encoded.len() - position - 6,
            None => length += encoded.len(),
        }
    }
    let text = standardize(lines.join("=\r\n").as_bytes());
    let text = replace_all(&text, b" ", b"_");
    let text = replace_all(&text, b"=20", b"_");
    let text = replace_all(&text, b"=\r\n", b"\r\n");
    String::from_utf8_lossy(&text).into_owned()
}

/// `standardize()` of both encoders.
fn standardize(text: &[u8]) -> Vec<u8> {
    let text = replace_all(text, b"\t=0D=0A", b"=09\r\n");
    let text = replace_all(&text, b" =0D=0A", b"=20\r\n");
    let mut text = replace_all(&text, b"=0D=0A", b"\r\n");
    let end: &[u8] = match text.last() {
        Some(b'\t') => b"=09",
        Some(b' ') => b"=20",
        _ => return text,
    };
    text.pop();
    text.extend(end);
    text
}

/// `createPhrase()`: the name of an address.
pub(crate) fn phrase(header: &str, name: &str, shorten: bool) -> String {
    let quoted = || format!("\"{}\"", name.replace('\\', "\\\\").replace('"', "\\\""));
    if matches(&format!("/^{PHRASE_PATTERN}$/D"), name.as_bytes()) {
        return if name.contains('(') {
            quoted()
        } else {
            name.to_owned()
        };
    }
    if name
        .bytes()
        .all(|c| c.is_ascii() && !b"\t\n\r".contains(&c))
    {
        return quoted();
    }
    let used = if shorten { header.len() + 2 } else { 0 };
    encode_words(header, name, Some(used), true)
}

/// `toString()`: the header folded at blanks.
pub(crate) fn fold(name: &str, body: &str) -> String {
    let tokens = split_before_blank(body).into_iter().flat_map(|token| {
        strings(preg_split(
            b"~(\\r\\n)~",
            token.as_bytes(),
            -1,
            SPLIT_DELIM_CAPTURE,
        ))
    });
    join_tokens(name, tokens)
}

/// `tokensToString()`.
fn join_tokens(name: &str, tokens: impl Iterator<Item = String>) -> String {
    let mut lines = vec![format!("{name}: ")];
    for (i, token) in tokens.enumerate() {
        let current = lines.last().expect("there is a line");
        let too_long = i > 0 && current.len() + token.len() > LINE_LENGTH && !current.is_empty();
        if token == "\r\n" {
            lines.push(String::new());
        } else if too_long {
            lines.push(token);
        } else {
            *lines.last_mut().expect("there is a line") += &token;
        }
    }
    lines.join("\r\n")
}

/// `[\x21\x23-\x27\x2A\x2B\x2D\x2E\x30-\x39\x41-\x5A\x5E-\x7E]+`, a token of RFC 2231.
fn is_token(value: &str) -> bool {
    let is_part = |c: u8| matches!(c, 0x21 | 0x23..=0x27 | 0x2a | 0x2b | 0x2d | 0x2e | 0x30..=0x39 | 0x41..=0x5a | 0x5e..=0x7e);
    !value.is_empty() && value.bytes().all(is_part)
}

/// `ParameterizedHeader::toString()`.
pub(crate) fn parameterized(name: &str, value: &str, parameters: &[(&str, String)]) -> String {
    let mut tokens = vec![value.to_owned()];
    for (parameter, text) in parameters {
        *tokens.last_mut().expect("the value is a token") += ";";
        let text = format!(" {}", parameter_text(name, parameter, text));
        for (i, line) in text.split("\r\n").enumerate() {
            if i > 0 {
                tokens.push("\r\n".into());
            }
            tokens.push(line.to_owned());
        }
    }
    join_tokens(name, tokens.into_iter())
}

/// `createParameter()`: other characters than those of ASCII are percent-encoded, in "Content-Type"
/// encoded words.
fn parameter_text(header: &str, name: &str, text: &str) -> String {
    let has_encoder = !header.eq_ignore_ascii_case("Content-Type");
    let is_ascii = text.bytes().all(|c| (0x20..=0x7e).contains(&c));
    let is_encoded = !is_token(text) && !is_ascii;
    let (syntax, offset) = match is_encoded {
        true => ("*N*=\"\";".len(), "utf-8''".len()),
        false => ("=*N\"\";".len(), 0),
    };
    let length = LINE_LENGTH - name.len() - syntax - 1;
    if !is_encoded && text.len() <= length {
        return format!("{name}{}", parameter_end(text, false, true));
    }
    if !has_encoder {
        return format!(
            "{name}{}",
            parameter_end(&encoded_word(text, 0), false, true)
        );
    }
    let lines = encode_rfc2231(text, offset, length);
    if let [line] = lines.as_slice() {
        return format!("{name}{}", parameter_end(line, is_encoded, true));
    }
    let lines: Vec<String> = lines
        .iter()
        .enumerate()
        .map(|(i, line)| format!("{name}*{i}{}", parameter_end(line, true, i == 0)))
        .collect();
    lines.join(";\r\n ")
}

/// `getEndOfParameterValue()`.
fn parameter_end(value: &str, is_encoded: bool, is_first: bool) -> String {
    let value = match is_token(value) {
        true => value.to_owned(),
        false => format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\"")),
    };
    match (is_encoded, is_first) {
        (true, true) => format!("*=utf-8''{value}"),
        (true, false) => format!("*={value}"),
        (false, _) => format!("={value}"),
    }
}

/// `Rfc2231Encoder::encodeString()`.
fn encode_rfc2231(text: &str, first_line_offset: usize, line_length: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    let mut limit = line_length - first_line_offset;
    let characters: Vec<char> = text.chars().collect();
    for characters in characters.chunks(4) {
        let characters: String = characters.iter().collect();
        let encoded = typo3_php::string::rawurlencode(characters.as_bytes());
        let encoded = String::from_utf8_lossy(&encoded);
        let current = lines.last_mut().expect("there is a line");
        if !current.is_empty() && current.len() + encoded.len() > limit {
            lines.push(encoded.into_owned());
            limit = line_length;
        } else {
            *current += &encoded;
        }
    }
    lines
}

/// PHP's `quoted_printable_encode()`.
fn quoted_printable_encode(text: &[u8]) -> Vec<u8> {
    const MAX: usize = 75;
    let mut out = Vec::with_capacity(text.len());
    let mut length = 0;
    let mut i = 0;
    while i < text.len() {
        let c = text[i];
        let next = text.get(i + 1).copied();
        i += 1;
        if c == b'\r' && next == Some(b'\n') {
            out.extend(b"\r\n");
            i += 1;
            length = 0;
        } else if c.is_ascii_control()
            || c >= 0x80
            || c == b'='
            || (c == b' ' && next == Some(b'\r'))
        {
            length += 3;
            // All bytes of a character stay on one line.
            let rest = match c {
                0x80..=0xdf => 3,
                0xe0..=0xef => 6,
                0xf0..=0xf4 => 9,
                _ => 0,
            };
            if length + rest > MAX && c <= 0xf4 {
                out.extend(b"=\r\n");
                length = 3;
            }
            out.extend(format!("={c:02X}").bytes());
        } else {
            length += 1;
            if length > MAX {
                out.extend(b"=\r\n");
                length = 1;
            }
            out.push(c);
        }
    }
    out
}

/// `QpContentEncoder::encodeString()`: the body of a text part.
pub(crate) fn encode_body(text: &[u8]) -> Vec<u8> {
    let encoded = quoted_printable_encode(text);
    let line_breaks =
        typo3_php::pcre::preg_replace(b"~=0D(?!=0A)|(?<!=0D)=0A~", b"=0D=0A", &encoded, -1);
    standardize(&line_breaks.unwrap_or(encoded))
}
