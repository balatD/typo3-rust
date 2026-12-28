//! `Configuration\FlexForm\FlexFormTools`, the flex parts of `Schema\FlexFormSchemaFactory`,
//! `DataHandler` and `Database\ReferenceIndex`, and the XML conversion of `GeneralUtility`
//! (`xml2array()`, `array2xml()`).
//!
//! `xml2array()` reads documents with PHP's `xml_parse_into_struct()`, which runs on the expat
//! compatibility layer of `ext/xml` over libxml2. Its results, including the error codes and line
//! numbers of malformed documents, are those of libxml2 2.13 (the version of the TYPO3 testing
//! images), so the push parser paths it takes are ported here instead of using an XML crate.

use std::path::PathBuf;

use typo3_php::{Array, Key, Value, Warnings};

use crate::Error;
use crate::context::{Ctx, FileResolver};
use crate::php::{self, get};
use crate::relation::Item;
use crate::schema::{Field, Schema};
use crate::softref::Element;

const INVALID_IDENTIFIER: &str =
    "TYPO3\\CMS\\Core\\Configuration\\FlexForm\\Exception\\InvalidIdentifierException";
const INVALID_DATA_STRUCTURE: &str =
    "TYPO3\\CMS\\Core\\Configuration\\FlexForm\\Exception\\InvalidDataStructureException";
const INVALID_TCA: &str =
    "TYPO3\\CMS\\Core\\Configuration\\FlexForm\\Exception\\InvalidTcaException";
const INVALID_TCA_SCHEMA: &str =
    "TYPO3\\CMS\\Core\\Configuration\\FlexForm\\Exception\\InvalidTcaSchemaException";
const UNDEFINED_SCHEMA: &str = "TYPO3\\CMS\\Core\\Schema\\Exception\\UndefinedSchemaException";
const UNDEFINED_FIELD: &str = "TYPO3\\CMS\\Core\\Schema\\Exception\\UndefinedFieldException";
const INVALID_SCHEMA_TYPE: &str = "TYPO3\\CMS\\Core\\Schema\\Exception\\InvalidSchemaTypeException";

/// `$GLOBALS['TYPO3_CONF_VARS']` file extension lists of `DefaultConfiguration.php`, which replace
/// the `common-*-types` placeholders of file fields.
const IMAGEFILE_EXT: &str = "gif,jpg,jpeg,tif,tiff,bmp,pcx,tga,png,pdf,ai,svg,webp,avif";
const TEXTFILE_EXT: &str =
    "css,csv,htm,html,js,json,md,rst,rtf,sql,srt,tmpl,ts,txt,typoscript,xlf,xml,yaml,yml";
const MEDIAFILE_EXT: &str = "3gp,aac,ai,aif,avif,bmp,flac,gif,heic,ico,jpeg,jpg,m4a,m4v,mov,mp3,mp4,ogg,opus,pdf,png,psd,svg,vimeo,wav,webm,webp,youtube";

// ---------------------------------------------------------------------------------------------
// GeneralUtility::xml2array()
// ---------------------------------------------------------------------------------------------

/// `GeneralUtility::xml2array()`: the content of the document element as array, or the string
/// upstream returns instead, the parse error ("Line 3: Mismatched tag") or the text of a document
/// element without children. Where upstream throws, the message ends up in `Err` as well; see
/// [`xml2array_checked()`].
pub fn xml2array(xml: &str) -> Result<Array, String> {
    match xml2array_checked(xml.as_bytes()) {
        Ok(result) => result,
        Err(error) => Err(error.to_string()),
    }
}

/// `GeneralUtility::xml2array()` of a PHP string. The outer `Err` is what upstream throws (an
/// unsupported target encoding, a typed document element) or what the port does not support
/// (DTD internal subsets, encodings other than UTF-8, ISO-8859-1 and ASCII).
pub fn xml2array_checked(xml: &[u8]) -> Result<Result<Array, String>, Error> {
    Ok(match xml2array_process(xml, b"", false)? {
        Value::Array(array) => Ok(array),
        other => Err(php::string(&other)),
    })
}

/// `GeneralUtility::xml2arrayProcess()`: an array or a string; other values end in the `TypeError`
/// of the declared return type.
pub fn xml2array_process(
    xml: &[u8],
    ns_prefix: &[u8],
    report_doc_tag: bool,
) -> Result<Value, Error> {
    let string = typo3_php::string::trim(xml);
    let charset = declared_charset(&string[..string.len().min(200)]).unwrap_or(b"utf-8");
    let target = Target::from_name(charset).ok_or_else(|| {
        Error::exception(
            "ValueError",
            0,
            "xml_parser_set_option(): Argument #3 ($value) is not a supported target encoding",
        )
    })?;
    let parsed = parse_into_struct(string, target)?;
    if let Some((code, line)) = parsed.error {
        return Ok(Value::from(format!("Line {line}: {}", error_string(code))));
    }
    // `$stack` keeps its entries when the pointer moves down, like the PHP array does.
    let mut stack: Vec<Array> = vec![Array::new()];
    let mut stack_top = 0;
    let mut current = Array::new();
    let mut tag_name = Key::from("");
    let mut document_tag: Vec<u8> = Vec::new();
    for val in &parsed.vals {
        let mut name: &[u8] = &val.tag;
        if document_tag.is_empty() || document_tag == b"0" {
            document_tag = name.to_vec();
        }
        if !ns_prefix.is_empty() && name.starts_with(ns_prefix) {
            name = &name[ns_prefix.len()..];
        }
        tag_name = match name.split_first() {
            Some((b'n', number)) if is_integer_bytes(number) => Key::Int(
                std::str::from_utf8(number)
                    .ok()
                    .and_then(|n| n.parse().ok())
                    .unwrap_or(0),
            ),
            _ => Key::from_bytes(name),
        };
        if let Some(index) = val.attribute(b"index").filter(|index| !index.is_empty()) {
            tag_name = Key::from_bytes(index);
        }
        match val.kind {
            ValKind::Open => {
                current.insert(tag_name.clone(), Array::new());
                let pushed = std::mem::take(&mut current);
                match stack.get_mut(stack_top) {
                    Some(slot) => *slot = pushed,
                    None => stack.push(pushed),
                }
                stack_top += 1;
            }
            ValKind::Close => {
                let closed = std::mem::take(&mut current);
                if stack_top == 0 {
                    return Err(Error::exception(
                        "TypeError",
                        0,
                        "end(): Argument #1 ($array) must be of type array, null given",
                    ));
                }
                stack_top -= 1;
                current = stack[stack_top].clone();
                // The placeholder is the last key only if the tag name was new on this level.
                let last = current
                    .iter()
                    .last()
                    .map_or_else(|| Key::from(""), |(key, _)| key.clone());
                current.insert(last, closed);
            }
            ValKind::Complete => {
                let value = if val
                    .attribute(b"base64")
                    .is_some_and(|flag| !flag.is_empty() && flag != b"0")
                {
                    match &val.value {
                        Some(encoded) => Value::String(base64_decode(encoded)),
                        None => {
                            return Err(Error::exception(
                                "TypeError",
                                0,
                                "base64_decode(): Argument #1 ($string) must be of type string, null given",
                            ));
                        }
                    }
                } else {
                    let text = Value::String(val.value.clone().unwrap_or_default());
                    match val.attribute(b"type").unwrap_or(b"") {
                        b"integer" => Value::Int(php::int(&text)),
                        b"double" => Value::Float(php::float(&text)),
                        b"boolean" => Value::Bool(text.to_bool()),
                        b"NULL" => Value::Null,
                        b"array" => Value::Array(Array::new()),
                        _ => text,
                    }
                };
                current.insert(tag_name.clone(), value);
            }
            ValKind::Cdata => {}
        }
    }
    if report_doc_tag {
        let mut content = match current.get(&tag_name) {
            Some(Value::Array(content)) => content.clone(),
            None | Some(Value::Null) => Array::new(),
            Some(_) => {
                return Err(Error::unsupported(
                    "_DOCUMENT_TAG of a document without elements",
                ));
            }
        };
        content.insert("_DOCUMENT_TAG", Value::String(document_tag));
        current.insert(tag_name.clone(), content);
    }
    match current.get(&tag_name) {
        Some(value @ (Value::Array(_) | Value::String(_))) => Ok(value.clone()),
        other => Err(Error::exception(
            "TypeError",
            0,
            format!(
                "TYPO3\\CMS\\Core\\Utility\\GeneralUtility::xml2arrayProcess(): Return value must be of type array|string, {} returned",
                match other {
                    Some(Value::Int(_)) => "int",
                    Some(Value::Float(_)) => "float",
                    Some(Value::Bool(_)) => "bool",
                    _ => "null",
                }
            ),
        )),
    }
}

/// The charset of `preg_match('/^[[:space:]]*<\?xml[^>]*encoding[[:space:]]*=[[:space:]]*"([^"]*)"/')`.
fn declared_charset(s: &[u8]) -> Option<&[u8]> {
    let is_space = |c: u8| matches!(c, b' ' | b'\t' | b'\n' | 0x0B | 0x0C | b'\r');
    let start = s.iter().position(|&c| !is_space(c))?;
    if !s[start..].starts_with(b"<?xml") {
        return None;
    }
    let declaration = start + 5;
    let gt = s[declaration..]
        .iter()
        .position(|&c| c == b'>')
        .map_or(s.len(), |position| declaration + position);
    let last = gt.checked_sub(8).filter(|&last| last >= declaration)?;
    for position in (declaration..=last).rev() {
        if !s[position..].starts_with(b"encoding") {
            continue;
        }
        let mut i = position + 8;
        while i < s.len() && is_space(s[i]) {
            i += 1;
        }
        if s.get(i) != Some(&b'=') {
            continue;
        }
        i += 1;
        while i < s.len() && is_space(s[i]) {
            i += 1;
        }
        if s.get(i) != Some(&b'"') {
            continue;
        }
        if let Some(length) = s[i + 1..].iter().position(|&c| c == b'"') {
            return Some(&s[i + 1..i + 1 + length]);
        }
    }
    None
}

/// `MathUtility::canBeInterpretedAsInteger()` of a string.
fn is_integer_bytes(value: &[u8]) -> bool {
    std::str::from_utf8(value).is_ok_and(php::is_integer_string)
}

/// PHP's `base64_decode()` in non-strict mode: unknown characters and padding are skipped.
fn base64_decode(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut bits = 0u32;
    let mut count = 0usize;
    for &c in input {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        bits = (bits << 6) | u32::from(value);
        count += 1;
        if count.is_multiple_of(4) {
            out.extend_from_slice(&[(bits >> 16) as u8, (bits >> 8) as u8, bits as u8]);
            bits = 0;
        }
    }
    match count % 4 {
        2 => out.push((bits >> 4) as u8),
        3 => out.extend_from_slice(&[(bits >> 10) as u8, (bits >> 2) as u8]),
        _ => {}
    }
    out
}

/// `chunk_split(base64_encode($value))`.
fn base64_chunks(input: &[u8]) -> Vec<u8> {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut encoded = Vec::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let bytes = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let bits = (u32::from(bytes[0]) << 16) | (u32::from(bytes[1]) << 8) | u32::from(bytes[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                encoded.push(ALPHABET[((bits >> (18 - 6 * i)) & 0x3F) as usize]);
            } else {
                encoded.push(b'=');
            }
        }
    }
    let mut out = Vec::with_capacity(encoded.len() + encoded.len() / 76 * 2 + 2);
    for line in encoded.chunks(76) {
        out.extend_from_slice(line);
        out.extend_from_slice(b"\r\n");
    }
    out
}

// ---------------------------------------------------------------------------------------------
// ext/xml: xml_parse_into_struct() with case folding and white space skipping disabled
// ---------------------------------------------------------------------------------------------

/// `XML_OPTION_TARGET_ENCODING`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    Utf8,
    Latin1,
    Ascii,
}

impl Target {
    fn from_name(name: &[u8]) -> Option<Self> {
        let name = &name[..name.iter().position(|&c| c == 0).unwrap_or(name.len())];
        if name.eq_ignore_ascii_case(b"UTF-8") {
            Some(Target::Utf8)
        } else if name.eq_ignore_ascii_case(b"ISO-8859-1") {
            Some(Target::Latin1)
        } else if name.eq_ignore_ascii_case(b"US-ASCII") {
            Some(Target::Ascii)
        } else {
            None
        }
    }

    /// `xml_utf8_decode()`: libxml2 hands UTF-8 to the handlers.
    fn decode(self, s: &[u8]) -> Vec<u8> {
        let limit = match self {
            Target::Utf8 => return s.to_vec(),
            Target::Latin1 => 0xFF,
            Target::Ascii => 0x7F,
        };
        let mut out = Vec::with_capacity(s.len());
        for chunk in s.utf8_chunks() {
            for c in chunk.valid().chars() {
                out.push(if u32::from(c) > limit { b'?' } else { c as u8 });
            }
            if !chunk.invalid().is_empty() {
                out.push(b'?');
            }
        }
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ValKind {
    Open,
    Complete,
    Close,
    Cdata,
}

/// An entry of `$vals`.
#[derive(Debug, Clone)]
struct Val {
    tag: Vec<u8>,
    kind: ValKind,
    attributes: Vec<(Vec<u8>, Vec<u8>)>,
    value: Option<Vec<u8>>,
}

impl Val {
    fn attribute(&self, name: &[u8]) -> Option<&[u8]> {
        self.attributes
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_slice())
    }
}

/// `XML_MAXLEVEL` of `ext/xml`.
const MAX_LEVEL: usize = 255;

/// The handlers `xml_parse_into_struct()` installs (`_xml_startElementHandler()` and friends).
struct Collector {
    target: Target,
    data: Vec<Val>,
    level: usize,
    ltags: Vec<Option<Vec<u8>>>,
    last_was_open: bool,
    ctag: Option<usize>,
}

impl Collector {
    fn new(target: Target) -> Self {
        Self {
            target,
            data: Vec::new(),
            level: 0,
            ltags: vec![None; MAX_LEVEL],
            last_was_open: false,
            ctag: None,
        }
    }

    fn start_element(&mut self, name: &[u8], attributes: &[(Vec<u8>, Vec<u8>)]) {
        self.level += 1;
        let tag = self.target.decode(name);
        if self.level <= MAX_LEVEL {
            let attributes = attributes
                .iter()
                .map(|(key, value)| (self.target.decode(key), self.target.decode(value)))
                .collect();
            self.data.push(Val {
                tag: tag.clone(),
                kind: ValKind::Open,
                attributes,
                value: None,
            });
            self.ltags[self.level - 1] = Some(tag);
            self.last_was_open = true;
            self.ctag = Some(self.data.len() - 1);
        }
    }

    fn end_element(&mut self, name: &[u8]) {
        let tag = self.target.decode(name);
        if self.last_was_open {
            if let Some(ctag) = self.ctag {
                self.data[ctag].kind = ValKind::Complete;
            }
        } else {
            self.data.push(Val {
                tag,
                kind: ValKind::Close,
                attributes: Vec::new(),
                value: None,
            });
        }
        self.last_was_open = false;
        if (1..=MAX_LEVEL).contains(&self.level) {
            self.ltags[self.level - 1] = None;
        }
        self.level = self.level.saturating_sub(1);
    }

    fn characters(&mut self, s: &[u8]) {
        let decoded = self.target.decode(s);
        if self.last_was_open {
            if let Some(ctag) = self.ctag {
                self.data[ctag]
                    .value
                    .get_or_insert_with(Vec::new)
                    .extend_from_slice(&decoded);
            }
            return;
        }
        if let Some(last) = self.data.last_mut()
            && last.kind == ValKind::Cdata
            && let Some(value) = &mut last.value
        {
            value.extend_from_slice(&decoded);
            return;
        }
        if self.level <= MAX_LEVEL && self.level > 0 {
            self.data.push(Val {
                tag: self.ltags[self.level - 1].clone().unwrap_or_default(),
                kind: ValKind::Cdata,
                attributes: Vec::new(),
                value: Some(decoded),
            });
        }
    }
}

/// `$vals` and, if the parser failed, its error code and current line.
struct Parsed {
    vals: Vec<Val>,
    error: Option<(i32, i64)>,
}

fn parse_into_struct(data: &[u8], target: Target) -> Result<Parsed, Error> {
    let mut collector = Collector::new(target);
    let mut parser = PushParser::new(data, &mut collector);
    parser.run()?;
    parser.finish();
    let error = (parser.err_no != 0).then_some((parser.err_no, parser.line));
    Ok(Parsed {
        vals: collector.data,
        error,
    })
}

/// `xml_error_string()` of the expat compatibility layer, indexed by libxml2 error codes.
fn error_string(code: i32) -> &'static str {
    const STRINGS: [&str; 102] = [
        "No error",
        "No memory",
        "Invalid document start",
        "Empty document",
        "Not well-formed (invalid token)",
        "Invalid document end",
        "Invalid hexadecimal character reference",
        "Invalid decimal character reference",
        "Invalid character reference",
        "Invalid character",
        "XML_ERR_CHARREF_AT_EOF",
        "XML_ERR_CHARREF_IN_PROLOG",
        "XML_ERR_CHARREF_IN_EPILOG",
        "XML_ERR_CHARREF_IN_DTD",
        "XML_ERR_ENTITYREF_AT_EOF",
        "XML_ERR_ENTITYREF_IN_PROLOG",
        "XML_ERR_ENTITYREF_IN_EPILOG",
        "XML_ERR_ENTITYREF_IN_DTD",
        "PEReference at end of document",
        "PEReference in prolog",
        "PEReference in epilog",
        "PEReference: forbidden within markup decl in internal subset",
        "XML_ERR_ENTITYREF_NO_NAME",
        "EntityRef: expecting ';'",
        "PEReference: no name",
        "PEReference: expecting ';'",
        "Undeclared entity error",
        "Undeclared entity warning",
        "Unparsed Entity",
        "XML_ERR_ENTITY_IS_EXTERNAL",
        "XML_ERR_ENTITY_IS_PARAMETER",
        "Unknown encoding",
        "Unsupported encoding",
        "String not started expecting ' or \"",
        "String not closed expecting \" or '",
        "Namespace declaration error",
        "EntityValue: \" or ' expected",
        "EntityValue: \" or ' expected",
        "< in attribute",
        "Attribute not started",
        "Attribute not finished",
        "Attribute without value",
        "Attribute redefined",
        "SystemLiteral \" or ' expected",
        "SystemLiteral \" or ' expected",
        "Comment not finished",
        "Processing Instruction not started",
        "Processing Instruction not finished",
        "NOTATION: Name expected here",
        "'>' required to close NOTATION declaration",
        "'(' required to start ATTLIST enumeration",
        "'(' required to start ATTLIST enumeration",
        "MixedContentDecl : '|' or ')*' expected",
        "XML_ERR_MIXED_NOT_FINISHED",
        "ELEMENT in DTD not started",
        "ELEMENT in DTD not finished",
        "XML declaration not started",
        "XML declaration not finished",
        "XML_ERR_CONDSEC_NOT_STARTED",
        "XML conditional section not closed",
        "Content error in the external subset",
        "DOCTYPE not finished",
        "Sequence ']]>' not allowed in content",
        "CDATA not finished",
        "Reserved XML Name",
        "Space required",
        "XML_ERR_SEPARATOR_REQUIRED",
        "NmToken expected in ATTLIST enumeration",
        "XML_ERR_NAME_REQUIRED",
        "MixedContentDecl : '#PCDATA' expected",
        "SYSTEM or PUBLIC, the URI is missing",
        "PUBLIC, the Public Identifier is missing",
        "< required",
        "> required",
        "</ required",
        "= required",
        "Mismatched tag",
        "Tag not finished",
        "standalone accepts only 'yes' or 'no'",
        "Invalid XML encoding name",
        "Comment must not contain '--' (double-hyphen)",
        "Invalid encoding",
        "external parsed entities cannot be standalone",
        "XML conditional section '[' expected",
        "Entity value required",
        "chunk is not well balanced",
        "extra content at the end of well balanced chunk",
        "XML_ERR_ENTITY_CHAR_ERROR",
        "PEReferences forbidden in internal subset",
        "Detected an entity reference loop",
        "XML_ERR_ENTITY_BOUNDARY",
        "Invalid URI",
        "Fragment not allowed",
        "XML_WAR_CATALOG_PI",
        "XML_ERR_NO_DTD",
        "conditional section INCLUDE or IGNORE keyword expected",
        "Version in XML Declaration missing",
        "XML_WAR_UNKNOWN_VERSION",
        "XML_WAR_LANG_VALUE",
        "XML_WAR_NS_URI",
        "XML_WAR_NS_URI_RELATIVE",
        "Missing encoding in text declaration",
    ];
    usize::try_from(code)
        .ok()
        .and_then(|code| STRINGS.get(code))
        .copied()
        .unwrap_or("Unknown")
}

/// libxml2 error codes (`xmlParserErrors`).
mod code {
    pub const DOCUMENT_EMPTY: i32 = 4;
    pub const DOCUMENT_END: i32 = 5;
    pub const INVALID_HEX_CHARREF: i32 = 6;
    pub const INVALID_DEC_CHARREF: i32 = 7;
    pub const INVALID_CHARREF: i32 = 8;
    pub const INVALID_CHAR: i32 = 9;
    pub const ENTITYREF_SEMICOL_MISSING: i32 = 23;
    pub const UNDECLARED_ENTITY: i32 = 26;
    pub const WAR_UNDECLARED_ENTITY: i32 = 27;
    pub const UNSUPPORTED_ENCODING: i32 = 32;
    pub const STRING_NOT_STARTED: i32 = 33;
    pub const STRING_NOT_CLOSED: i32 = 34;
    pub const LT_IN_ATTRIBUTE: i32 = 38;
    pub const ATTRIBUTE_NOT_STARTED: i32 = 39;
    pub const ATTRIBUTE_NOT_FINISHED: i32 = 40;
    pub const ATTRIBUTE_WITHOUT_VALUE: i32 = 41;
    pub const ATTRIBUTE_REDEFINED: i32 = 42;
    pub const LITERAL_NOT_STARTED: i32 = 43;
    pub const LITERAL_NOT_FINISHED: i32 = 44;
    pub const COMMENT_NOT_FINISHED: i32 = 45;
    pub const PI_NOT_STARTED: i32 = 46;
    pub const PI_NOT_FINISHED: i32 = 47;
    pub const XMLDECL_NOT_FINISHED: i32 = 57;
    pub const DOCTYPE_NOT_FINISHED: i32 = 61;
    pub const MISPLACED_CDATA_END: i32 = 62;
    pub const RESERVED_XML_NAME: i32 = 64;
    pub const SPACE_REQUIRED: i32 = 65;
    pub const NAME_REQUIRED: i32 = 68;
    pub const URI_REQUIRED: i32 = 70;
    pub const PUBID_REQUIRED: i32 = 71;
    pub const GT_REQUIRED: i32 = 73;
    pub const EQUAL_REQUIRED: i32 = 75;
    pub const TAG_NAME_MISMATCH: i32 = 76;
    pub const TAG_NOT_FINISHED: i32 = 77;
    pub const STANDALONE_VALUE: i32 = 78;
    pub const ENCODING_NAME: i32 = 79;
    pub const HYPHEN_IN_COMMENT: i32 = 80;
    pub const INVALID_ENCODING: i32 = 81;
    pub const VERSION_MISSING: i32 = 96;
    pub const UNKNOWN_VERSION: i32 = 108;
    pub const NAME_TOO_LONG: i32 = 110;
    pub const RESOURCE_LIMIT: i32 = 114;
    pub const NS_ERR_COLON: i32 = 205;
}

/// `XML_MAX_NAME_LENGTH`.
const MAX_NAME_LENGTH: usize = 50_000;
/// `XML_MAX_LOOKUP_LIMIT`: the push parser gives up on documents larger than this.
const MAX_LOOKUP_LIMIT: usize = 10_000_000;
/// `XML_PARSER_BIG_BUFFER_SIZE`.
const BIG_BUFFER_SIZE: usize = 300;
/// NUL bytes after the input, like the terminated buffers libxml2 looks ahead in.
const PADDING: usize = 8;

/// `xmlParserInputState` of the push parser.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Start,
    XmlDecl,
    Misc,
    Prolog,
    Epilog,
    StartTag,
    Content,
    EndTag,
    CdataSection,
    Eof,
}

/// The input encodings of an XML declaration.
enum DeclaredEncoding {
    Utf8,
    Latin1,
    Ascii,
    /// Neither libxml2 nor iconv know the encoding.
    Unknown,
    /// Converted by iconv, not ported.
    Other,
}

/// The encoding handler `xmlOpenCharEncodingHandler()` finds: the handlers libxml2 has built in,
/// then the charsets of the musl iconv of the TYPO3 testing images, then the canonical names of
/// `xmlParseCharEncoding()`.
fn classify_encoding(name: &[u8]) -> DeclaredEncoding {
    const MUSL_CHARSETS: [(&str, u8); 68] = [
        ("utf8", 0),
        ("char", 0),
        ("ascii", 2),
        ("usascii", 2),
        ("iso646", 2),
        ("iso646us", 2),
        ("iso88591", 1),
        ("latin1", 1),
        ("wchart", 3),
        ("ucs2be", 3),
        ("ucs2le", 3),
        ("utf16be", 3),
        ("utf16le", 3),
        ("ucs4be", 3),
        ("utf32be", 3),
        ("ucs4le", 3),
        ("utf32le", 3),
        ("utf16", 3),
        ("ucs4", 3),
        ("utf32", 3),
        ("ucs2", 3),
        ("eucjp", 3),
        ("shiftjis", 3),
        ("sjis", 3),
        ("cp932", 3),
        ("iso2022jp", 3),
        ("gb18030", 3),
        ("euckr", 3),
        ("ksc5601", 3),
        ("ksx1001", 3),
        ("cp949", 3),
        ("iso88592", 3),
        ("iso88593", 3),
        ("iso88594", 3),
        ("iso88595", 3),
        ("iso88596", 3),
        ("iso88597", 3),
        ("iso88598", 3),
        ("iso88599", 3),
        ("iso885910", 3),
        ("iso885911", 3),
        ("tis620", 3),
        ("iso885913", 3),
        ("iso885914", 3),
        ("iso885915", 3),
        ("latin9", 3),
        ("iso885916", 3),
        ("cp1250", 3),
        ("windows1250", 3),
        ("cp1251", 3),
        ("windows1251", 3),
        ("cp1252", 3),
        ("windows1252", 3),
        ("cp1253", 3),
        ("windows1253", 3),
        ("cp1254", 3),
        ("windows1254", 3),
        ("cp1255", 3),
        ("windows1255", 3),
        ("cp1256", 3),
        ("windows1256", 3),
        ("cp1257", 3),
        ("windows1257", 3),
        ("cp1258", 3),
        ("windows1258", 3),
        ("koi8r", 3),
        ("koi8u", 3),
        ("cp850", 3),
    ];
    let upper = name.to_ascii_uppercase();
    match upper.as_slice() {
        b"UTF-8" => return DeclaredEncoding::Utf8,
        b"ISO-8859-1" => return DeclaredEncoding::Latin1,
        b"ASCII" | b"US-ASCII" => return DeclaredEncoding::Ascii,
        b"UTF-16" | b"UTF16" | b"UTF-16LE" | b"UTF-16BE" => return DeclaredEncoding::Other,
        _ => {}
    }
    if let Some((_, class)) = MUSL_CHARSETS
        .iter()
        .find(|(charset, _)| musl_charset_matches(name, charset.as_bytes()))
    {
        return match class {
            0 => DeclaredEncoding::Utf8,
            1 => DeclaredEncoding::Latin1,
            2 => DeclaredEncoding::Ascii,
            _ => DeclaredEncoding::Other,
        };
    }
    match upper.as_slice() {
        b"UTF8" => DeclaredEncoding::Utf8,
        b"ISO-LATIN-1" => DeclaredEncoding::Latin1,
        b"ISO-10646-UCS-2" | b"UCS-2" | b"UCS2" | b"ISO-10646-UCS-4" | b"UCS-4" | b"UCS4"
        | b"ISO-8859-2" | b"ISO-LATIN-2" | b"ISO-8859-3" | b"ISO-8859-4" | b"ISO-8859-5"
        | b"ISO-8859-6" | b"ISO-8859-7" | b"ISO-8859-8" | b"ISO-8859-9" | b"ISO-2022-JP"
        | b"SHIFT_JIS" | b"EUC-JP" => DeclaredEncoding::Other,
        _ => DeclaredEncoding::Unknown,
    }
}

/// `fuzzycmp()` of musl's iconv: characters other than letters and digits are skipped before a
/// compared character, but not at the end.
fn musl_charset_matches(name: &[u8], charset: &[u8]) -> bool {
    let (mut a, mut b) = (0, 0);
    let at = |s: &[u8], i: usize| s.get(i).copied().unwrap_or(0);
    while at(name, a) != 0 && at(charset, b) != 0 {
        while at(name, a) != 0
            && u32::from(at(name, a) | 32).wrapping_sub(u32::from(b'a')) > 26
            && u32::from(at(name, a)).wrapping_sub(u32::from(b'0')) > 10
        {
            a += 1;
        }
        if (at(name, a) | 32) != at(charset, b) {
            return false;
        }
        a += 1;
        b += 1;
    }
    at(name, a) == at(charset, b)
}

fn is_blank_ch(c: u8) -> bool {
    matches!(c, 0x20 | 0x09 | 0x0A | 0x0D)
}

fn is_byte_char(c: u8) -> bool {
    matches!(c, 0x09 | 0x0A | 0x0D) || c >= 0x20
}

fn is_char(c: u32) -> bool {
    if c < 0x100 {
        matches!(c, 0x09 | 0x0A | 0x0D) || c >= 0x20
    } else {
        (0x100..=0xD7FF).contains(&c)
            || (0xE000..=0xFFFD).contains(&c)
            || (0x10000..=0x10FFFF).contains(&c)
    }
}

fn is_pubid_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || b" \r\n-'()+,./:=?;!*#@$_%".contains(&c)
}

fn is_name_start_char(c: u32) -> bool {
    matches!(c, 0x61..=0x7A | 0x41..=0x5A | 0x5F | 0x3A
        | 0xC0..=0xD6 | 0xD8..=0xF6 | 0xF8..=0x2FF | 0x370..=0x37D | 0x37F..=0x1FFF
        | 0x200C..=0x200D | 0x2070..=0x218F | 0x2C00..=0x2FEF | 0x3001..=0xD7FF
        | 0xF900..=0xFDCF | 0xFDF0..=0xFFFD | 0x10000..=0xEFFFF)
}

fn is_name_char(c: u32) -> bool {
    is_name_start_char(c)
        || matches!(c, 0x30..=0x39 | 0x2D | 0x2E | 0xB7 | 0x300..=0x36F | 0x203F..=0x2040)
}

fn push_utf8(out: &mut Vec<u8>, c: u32) {
    match char::from_u32(c) {
        Some(c) => {
            let mut buffer = [0; 4];
            out.extend_from_slice(c.encode_utf8(&mut buffer).as_bytes());
        }
        // Surrogates, as xmlCopyCharMultiByte() writes them.
        None => out.extend_from_slice(&[
            0xE0 | (c >> 12) as u8,
            0x80 | ((c >> 6) & 0x3F) as u8,
            0x80 | (c & 0x3F) as u8,
        ]),
    }
}

fn predefined_entity(name: &[u8]) -> Option<&'static [u8]> {
    match name {
        b"lt" => Some(b"<"),
        b"gt" => Some(b">"),
        b"amp" => Some(b"&"),
        b"apos" => Some(b"'"),
        b"quot" => Some(b"\""),
        _ => None,
    }
}

/// `xmlCheckCdataPush()`: the number of valid bytes, or the negated offset of an invalid one.
fn check_cdata_push(utf: &[u8], complete: bool) -> isize {
    let len = utf.len();
    let mut ix = 0;
    while ix < len {
        let c = utf[ix];
        let (size, codepoint) = if c & 0x80 == 0 {
            if c >= 0x20 || matches!(c, 0x0A | 0x0D | 0x09) {
                ix += 1;
                continue;
            }
            return -(ix as isize);
        } else if c & 0xE0 == 0xC0 {
            (2, u32::from(c & 0x1F))
        } else if c & 0xF0 == 0xE0 {
            (3, u32::from(c & 0x0F))
        } else if c & 0xF8 == 0xF0 {
            (4, u32::from(c & 0x07))
        } else {
            return -(ix as isize);
        };
        if ix + size > len {
            return if complete {
                -(ix as isize)
            } else {
                ix as isize
            };
        }
        let mut codepoint = codepoint;
        for &byte in &utf[ix + 1..ix + size] {
            if byte & 0xC0 != 0x80 {
                return -(ix as isize);
            }
            codepoint = (codepoint << 6) | u32::from(byte & 0x3F);
        }
        if !is_char(codepoint) {
            return -(ix as isize);
        }
        ix += size;
    }
    ix as isize
}

/// The libxml2 2.13 push parser (`xmlParseChunk()` of the whole document with `terminate` set)
/// in SAX1 mode with the options of the expat compatibility layer (`XML_PARSE_OLDSAX`,
/// `XML_PARSE_NOENT`, `wellFormed` reset to 0).
struct PushParser<'c> {
    buf: Vec<u8>,
    end: usize,
    cur: usize,
    /// The start of the input buffer, moved by an encoding switch.
    base: usize,
    line: i64,
    err_no: i32,
    /// 0, 1 after a fatal error, 2 once stopped.
    disable_sax: u8,
    state: State,
    names: Vec<Vec<u8>>,
    standalone: i32,
    has_external_subset: bool,
    encoding_error: bool,
    /// A byte order mark fixed the encoding; a declaration cannot change it anymore.
    has_encoding: bool,
    /// Bytes the declared encoding could not convert.
    raw_left: bool,
    sink: &'c mut Collector,
}

impl<'c> PushParser<'c> {
    fn new(data: &[u8], sink: &'c mut Collector) -> Self {
        let mut buf = Vec::with_capacity(data.len() + PADDING);
        buf.extend_from_slice(data);
        buf.extend_from_slice(&[0; PADDING]);
        Self {
            buf,
            end: data.len(),
            cur: 0,
            base: 0,
            line: 1,
            err_no: 0,
            disable_sax: 0,
            state: State::Start,
            names: Vec::new(),
            standalone: -1,
            has_external_subset: false,
            encoding_error: false,
            has_encoding: false,
            raw_left: false,
            sink,
        }
    }

    fn b(&self, i: usize) -> u8 {
        self.buf.get(i).copied().unwrap_or(0)
    }

    fn raw(&self) -> u8 {
        self.b(self.cur)
    }

    fn nxt(&self, n: usize) -> u8 {
        self.b(self.cur + n)
    }

    fn looking_at(&self, offset: usize, s: &[u8]) -> bool {
        self.buf
            .get(self.cur + offset..)
            .is_some_and(|rest| rest.starts_with(s))
    }

    fn stopped(&self) -> bool {
        self.disable_sax > 1
    }

    fn fatal(&mut self, code: i32) {
        if self.stopped() {
            return;
        }
        self.err_no = code;
        self.disable_sax = 1;
    }

    /// An error of level `XML_ERR_ERROR`: recorded, but parsing goes on.
    fn error(&mut self, code: i32) {
        if !self.stopped() {
            self.err_no = code;
        }
    }

    fn encoding_error_once(&mut self) {
        if !self.encoding_error {
            self.fatal(code::INVALID_ENCODING);
            self.encoding_error = true;
        }
    }

    fn skip(&mut self, n: usize) {
        self.cur += n;
    }

    fn skipl(&mut self, n: usize) {
        for _ in 0..n {
            if self.raw() == b'\n' {
                self.line += 1;
            }
            self.cur += 1;
        }
    }

    fn nextl(&mut self, l: usize) {
        if self.raw() == b'\n' {
            self.line += 1;
        }
        self.cur += l;
    }

    /// `xmlNextChar()`; unlike [`Self::nextl()`] it counts a CR as line break.
    fn next(&mut self) {
        if self.cur >= self.end {
            return;
        }
        let c = self.raw();
        if c < 0x80 {
            match c {
                b'\n' => {
                    self.cur += 1;
                    self.line += 1;
                }
                b'\r' => {
                    self.cur += if self.nxt(1) == b'\n' { 2 } else { 1 };
                    self.line += 1;
                }
                _ => self.cur += 1,
            }
            return;
        }
        let avail = self.end - self.cur;
        let c1 = self.nxt(1);
        let length = 'length: {
            if avail < 2 || c1 & 0xC0 != 0x80 {
                break 'length None;
            }
            if c < 0xE0 {
                break 'length (c >= 0xC2).then_some(2);
            }
            let val = (u32::from(c) << 8) | u32::from(c1);
            if avail < 3 || self.nxt(2) & 0xC0 != 0x80 {
                break 'length None;
            }
            if c < 0xF0 {
                break 'length (val >= 0xE0A0 && !(0xEDA0..0xEE00).contains(&val)).then_some(3);
            }
            if avail < 4 || self.nxt(3) & 0xC0 != 0x80 {
                break 'length None;
            }
            (0xF090..0xF490).contains(&val).then_some(4)
        };
        match length {
            Some(length) => self.cur += length,
            None => {
                self.encoding_error_once();
                self.cur += 1;
            }
        }
    }

    /// `xmlCurrentChar()`: the character and its length; a CR LF pair moves to the LF.
    fn current_char(&mut self) -> (u32, usize) {
        let avail = self.end.saturating_sub(self.cur);
        let c = self.raw();
        if c < 0x80 {
            if c == b'\r' {
                if self.nxt(1) == b'\n' {
                    self.cur += 1;
                }
                return (u32::from(b'\n'), 1);
            }
            if c == 0 {
                if self.cur >= self.end {
                    return (0, 0);
                }
                self.fatal(code::INVALID_CHAR);
                return (0, 1);
            }
            return (u32::from(c), 1);
        }
        if avail < 2 {
            return (0, 0);
        }
        let c1 = self.nxt(1);
        if c1 & 0xC0 != 0x80 {
            return self.replacement_char();
        }
        if c < 0xE0 {
            if c < 0xC2 {
                return self.replacement_char();
            }
            return ((u32::from(c & 0x1F) << 6) | u32::from(c1 & 0x3F), 2);
        }
        if avail < 3 {
            return (0, 0);
        }
        let c2 = self.nxt(2);
        if c2 & 0xC0 != 0x80 {
            return self.replacement_char();
        }
        if c < 0xF0 {
            let val =
                (u32::from(c & 0x0F) << 12) | (u32::from(c1 & 0x3F) << 6) | u32::from(c2 & 0x3F);
            if val < 0x800 || (0xD800..0xE000).contains(&val) {
                return self.replacement_char();
            }
            return (val, 3);
        }
        if avail < 4 {
            return (0, 0);
        }
        let c3 = self.nxt(3);
        if c3 & 0xC0 != 0x80 {
            return self.replacement_char();
        }
        let val = (u32::from(c & 0x0F) << 18)
            | (u32::from(c1 & 0x3F) << 12)
            | (u32::from(c2 & 0x3F) << 6)
            | u32::from(c3 & 0x3F);
        if !(0x10000..0x110000).contains(&val) {
            return self.replacement_char();
        }
        (val, 4)
    }

    fn replacement_char(&mut self) -> (u32, usize) {
        self.encoding_error_once();
        (0xFFFD, 1)
    }

    /// `xmlUTF8MultibyteLen()`: 0 for an encoding error.
    fn utf8_multibyte_len(&mut self) -> usize {
        let c = self.raw();
        let c1 = self.nxt(1);
        let length = 'length: {
            if c1 & 0xC0 != 0x80 {
                break 'length 0;
            }
            if c < 0xE0 {
                break 'length if c < 0xC2 { 0 } else { 2 };
            }
            let c2 = self.nxt(2);
            if c2 & 0xC0 != 0x80 {
                break 'length 0;
            }
            if c < 0xF0 {
                if (c == 0xE0 && c1 < 0xA0) || (c == 0xED && c1 >= 0xA0) {
                    break 'length 0;
                }
                if c == 0xEF && c1 == 0xBF && c2 >= 0xBE {
                    self.fatal(code::INVALID_CHAR);
                }
                break 'length 3;
            }
            if self.nxt(3) & 0xC0 != 0x80
                || (c == 0xF0 && c1 < 0x90)
                || (c >= 0xF4 && (c > 0xF4 || c1 >= 0x90))
            {
                break 'length 0;
            }
            4
        };
        if length == 0 {
            self.encoding_error_once();
        }
        length
    }

    fn skip_blanks(&mut self) -> usize {
        let mut count = 0;
        while is_blank_ch(self.raw()) {
            if self.raw() == b'\n' {
                self.line += 1;
            }
            self.cur += 1;
            count += 1;
        }
        count
    }

    /// `xmlParseTryOrFinish()`.
    fn run(&mut self) -> Result<(), Error> {
        while self.disable_sax == 0 {
            if self.cur >= self.end {
                break;
            }
            match self.state {
                State::Eof => break,
                State::Start => {
                    self.detect_encoding()?;
                    self.state = State::XmlDecl;
                }
                State::XmlDecl => {
                    if self.raw() == b'<'
                        && self.nxt(1) == b'?'
                        && self.looking_at(2, b"xml")
                        && is_blank_ch(self.nxt(5))
                    {
                        self.parse_xml_decl()?;
                    }
                    self.state = State::Misc;
                }
                State::StartTag => {
                    if self.raw() != b'<' {
                        self.fatal(code::DOCUMENT_EMPTY);
                        self.state = State::Eof;
                        break;
                    }
                    let Some(name) = self.parse_start_tag() else {
                        self.state = State::Eof;
                        break;
                    };
                    if self.raw() == b'/' && self.nxt(1) == b'>' {
                        self.skip(2);
                        if self.disable_sax == 0 {
                            self.sink.end_element(&name);
                        }
                    } else if self.raw() == b'>' {
                        self.next();
                        self.names.push(name);
                    } else {
                        self.fatal(code::GT_REQUIRED);
                    }
                    self.state = if self.names.is_empty() {
                        State::Epilog
                    } else {
                        State::Content
                    };
                }
                State::Content => {
                    let c = self.raw();
                    if c == b'<' {
                        let next = self.nxt(1);
                        if next == b'/' {
                            self.state = State::EndTag;
                            continue;
                        }
                        if next == b'?' {
                            self.parse_pi();
                            continue;
                        }
                        if next == b'!' {
                            if self.nxt(2) == b'-' {
                                if self.nxt(3) == b'-' {
                                    self.parse_comment();
                                    continue;
                                }
                            } else if self.looking_at(2, b"[CDATA[") {
                                self.skip(9);
                                self.state = State::CdataSection;
                                continue;
                            }
                        }
                        self.state = State::StartTag;
                    } else if c == b'&' {
                        self.parse_reference();
                    } else {
                        self.parse_char_data();
                    }
                }
                State::EndTag => {
                    self.parse_end_tag();
                    self.state = if self.names.is_empty() {
                        State::Epilog
                    } else {
                        State::Content
                    };
                }
                State::CdataSection => {
                    if !self.cdata_section() {
                        return Ok(());
                    }
                }
                State::Misc | State::Prolog | State::Epilog => {
                    self.skip_blanks();
                    if self.cur >= self.end {
                        break;
                    }
                    if self.raw() == b'<' {
                        let next = self.nxt(1);
                        if next == b'?' {
                            self.parse_pi();
                            continue;
                        }
                        if next == b'!' {
                            if self.nxt(2) == b'-' {
                                if self.nxt(3) == b'-' {
                                    self.parse_comment();
                                    continue;
                                }
                            } else if self.state == State::Misc && self.looking_at(2, b"DOCTYPE") {
                                self.parse_doctype_decl();
                                if self.raw() == b'[' {
                                    return Err(Error::unsupported(
                                        "XML documents with an internal DTD subset",
                                    ));
                                }
                                self.state = State::Prolog;
                                continue;
                            }
                        }
                    }
                    if self.state == State::Epilog {
                        if self.err_no == 0 {
                            self.fatal(code::DOCUMENT_END);
                        }
                        self.state = State::Eof;
                    } else {
                        self.state = State::StartTag;
                    }
                }
            }
        }
        Ok(())
    }

    /// The termination checks of `xmlParseChunk()`.
    fn finish(&mut self) {
        if self.cur - self.base > MAX_LOOKUP_LIMIT {
            self.fatal(code::RESOURCE_LIMIT);
            self.state = State::Eof;
            self.disable_sax = 2;
        }
        if self.err_no != 0 && self.disable_sax != 0 {
            return;
        }
        if self.state != State::Eof && self.state != State::Epilog {
            if self.names.is_empty() {
                self.fatal(code::DOCUMENT_EMPTY);
            } else {
                self.fatal(code::TAG_NOT_FINISHED);
            }
        } else if self.raw_left {
            self.fatal(code::INVALID_CHAR);
        }
    }

    /// `xmlDetectEncoding()`.
    fn detect_encoding(&mut self) -> Result<(), Error> {
        if self.end - self.cur < 4 {
            return Ok(());
        }
        let start = [self.raw(), self.nxt(1), self.nxt(2), self.nxt(3)];
        match start {
            [0xEF, 0xBB, 0xBF, _] => {
                self.cur += 3;
                self.has_encoding = true;
            }
            [0x00, 0x00, 0x00, 0x3C]
            | [0x00, 0x3C, 0x00, 0x3F]
            | [0x3C, 0x00, 0x00, 0x00]
            | [0x3C, 0x00, 0x3F, 0x00]
            | [0x4C, 0x6F, 0xA7, 0x94]
            | [0xFE, 0xFF, _, _]
            | [0xFF, 0xFE, _, _] => {
                return Err(Error::unsupported(
                    "XML documents in UTF-16, UCS-4 or EBCDIC",
                ));
            }
            _ => {}
        }
        Ok(())
    }

    /// `xmlParseXMLDecl()`.
    fn parse_xml_decl(&mut self) -> Result<(), Error> {
        self.standalone = -2;
        self.skip(5);
        if !is_blank_ch(self.raw()) {
            self.fatal(code::SPACE_REQUIRED);
        }
        self.skip_blanks();
        match self.parse_version_info() {
            None => self.fatal(code::VERSION_MISSING),
            Some(version) => {
                if version != b"1.0" && version.first() != Some(&b'1') {
                    self.fatal(code::UNKNOWN_VERSION);
                }
            }
        }
        if !is_blank_ch(self.raw()) {
            if self.raw() == b'?' && self.nxt(1) == b'>' {
                self.skip(2);
                return Ok(());
            }
            self.fatal(code::SPACE_REQUIRED);
        }
        let encoding = self.parse_encoding_decl()?;
        if encoding && !is_blank_ch(self.raw()) {
            if self.raw() == b'?' && self.nxt(1) == b'>' {
                self.skip(2);
                return Ok(());
            }
            self.fatal(code::SPACE_REQUIRED);
        }
        self.skip_blanks();
        self.standalone = self.parse_sd_decl();
        self.skip_blanks();
        if self.raw() == b'?' && self.nxt(1) == b'>' {
            self.skip(2);
        } else if self.raw() == b'>' {
            self.fatal(code::XMLDECL_NOT_FINISHED);
            self.next();
        } else {
            self.fatal(code::XMLDECL_NOT_FINISHED);
            while !self.stopped() {
                let c = self.raw();
                if c == 0 {
                    break;
                }
                self.next();
                if c == b'>' {
                    break;
                }
            }
        }
        Ok(())
    }

    /// `xmlParseVersionInfo()`.
    fn parse_version_info(&mut self) -> Option<Vec<u8>> {
        if !self.looking_at(0, b"version") {
            return None;
        }
        self.skip(7);
        self.skip_blanks();
        if self.raw() != b'=' {
            self.fatal(code::EQUAL_REQUIRED);
            return None;
        }
        self.next();
        self.skip_blanks();
        let quote = self.raw();
        if quote != b'"' && quote != b'\'' {
            self.fatal(code::STRING_NOT_STARTED);
            return None;
        }
        self.next();
        let version = self.parse_version_num();
        if self.raw() != quote {
            self.fatal(code::STRING_NOT_CLOSED);
        } else {
            self.next();
        }
        version
    }

    /// `xmlParseVersionNum()`.
    fn parse_version_num(&mut self) -> Option<Vec<u8>> {
        let mut version = Vec::new();
        if !self.raw().is_ascii_digit() {
            return None;
        }
        version.push(self.raw());
        self.next();
        if self.raw() != b'.' {
            return None;
        }
        version.push(b'.');
        self.next();
        while self.raw().is_ascii_digit() {
            version.push(self.raw());
            self.next();
        }
        Some(version)
    }

    /// `xmlParseEncodingDecl()`: whether the parser has an encoding afterwards.
    fn parse_encoding_decl(&mut self) -> Result<bool, Error> {
        self.skip_blanks();
        if !self.looking_at(0, b"encoding") {
            return Ok(false);
        }
        self.skip(8);
        self.skip_blanks();
        if self.raw() != b'=' {
            self.fatal(code::EQUAL_REQUIRED);
            return Ok(false);
        }
        self.next();
        self.skip_blanks();
        let quote = self.raw();
        if quote != b'"' && quote != b'\'' {
            self.fatal(code::STRING_NOT_STARTED);
            return Ok(false);
        }
        self.next();
        let encoding = self.parse_enc_name();
        if self.raw() != quote {
            self.fatal(code::STRING_NOT_CLOSED);
            return Ok(false);
        }
        self.next();
        match encoding {
            Some(encoding) => self.set_declared_encoding(&encoding),
            None => Ok(false),
        }
    }

    /// `xmlParseEncName()`.
    fn parse_enc_name(&mut self) -> Option<Vec<u8>> {
        if !self.raw().is_ascii_alphabetic() {
            self.fatal(code::ENCODING_NAME);
            return None;
        }
        let mut name = vec![self.raw()];
        self.next();
        while self.raw().is_ascii_alphanumeric() || matches!(self.raw(), b'.' | b'_' | b'-') {
            name.push(self.raw());
            if name.len() > MAX_NAME_LENGTH {
                self.fatal(code::NAME_TOO_LONG);
                return None;
            }
            self.next();
        }
        Some(name)
    }

    /// `xmlSetDeclaredEncoding()`: the not yet parsed input is converted to UTF-8.
    fn set_declared_encoding(&mut self, name: &[u8]) -> Result<bool, Error> {
        if self.has_encoding {
            return Ok(true);
        }
        match classify_encoding(name) {
            DeclaredEncoding::Utf8 => {}
            DeclaredEncoding::Latin1 => {
                let mut converted = self.buf[..self.cur].to_vec();
                for &byte in &self.buf[self.cur..self.end] {
                    push_utf8(&mut converted, u32::from(byte));
                }
                self.end = converted.len();
                converted.extend_from_slice(&[0; PADDING]);
                self.buf = converted;
                self.base = self.cur;
            }
            DeclaredEncoding::Ascii => {
                if let Some(position) = self.buf[self.cur..self.end].iter().position(|&c| c >= 0x80)
                {
                    // Nothing converted is an error, a partial conversion is not.
                    if position == 0 {
                        self.fatal(code::INVALID_ENCODING);
                        self.state = State::Eof;
                        self.disable_sax = 2;
                        return Ok(false);
                    }
                    self.end = self.cur + position;
                    self.buf.truncate(self.end);
                    self.buf.extend_from_slice(&[0; PADDING]);
                    self.raw_left = true;
                }
                self.base = self.cur;
            }
            DeclaredEncoding::Unknown => {
                self.fatal(code::UNSUPPORTED_ENCODING);
                return Ok(false);
            }
            DeclaredEncoding::Other => {
                return Err(Error::unsupported(format!(
                    "XML documents in encoding {}",
                    String::from_utf8_lossy(name)
                )));
            }
        }
        Ok(true)
    }

    /// `xmlParseSDDecl()`.
    fn parse_sd_decl(&mut self) -> i32 {
        self.skip_blanks();
        if !self.looking_at(0, b"standalone") {
            return -2;
        }
        self.skip(10);
        self.skip_blanks();
        if self.raw() != b'=' {
            self.fatal(code::EQUAL_REQUIRED);
            return -2;
        }
        self.next();
        self.skip_blanks();
        let quote = self.raw();
        if quote != b'"' && quote != b'\'' {
            self.fatal(code::STRING_NOT_STARTED);
            return -2;
        }
        self.next();
        let mut standalone = -2;
        if self.looking_at(0, b"no") {
            standalone = 0;
            self.skip(2);
        } else if self.looking_at(0, b"yes") {
            standalone = 1;
            self.skip(3);
        } else {
            self.fatal(code::STANDALONE_VALUE);
        }
        if self.raw() != quote {
            self.fatal(code::STRING_NOT_CLOSED);
        } else {
            self.next();
        }
        standalone
    }

    /// `xmlParseDocTypeDecl()` up to the internal subset.
    fn parse_doctype_decl(&mut self) {
        self.skip(9);
        self.skip_blanks();
        if self.parse_name().is_none() {
            self.fatal(code::NAME_REQUIRED);
        }
        self.skip_blanks();
        if self.parse_external_id() {
            self.has_external_subset = true;
        }
        self.skip_blanks();
        if self.raw() == b'[' {
            return;
        }
        if self.raw() != b'>' {
            self.fatal(code::DOCTYPE_NOT_FINISHED);
        }
        self.next();
    }

    /// `xmlParseExternalID()` in strict mode: whether a system or public id was found.
    fn parse_external_id(&mut self) -> bool {
        let mut found = false;
        if self.looking_at(0, b"SYSTEM") {
            self.skip(6);
            if self.skip_blanks() == 0 {
                self.fatal(code::SPACE_REQUIRED);
            }
            if self.parse_system_literal() {
                found = true;
            } else {
                self.fatal(code::URI_REQUIRED);
            }
        } else if self.looking_at(0, b"PUBLIC") {
            self.skip(6);
            if self.skip_blanks() == 0 {
                self.fatal(code::SPACE_REQUIRED);
            }
            if self.parse_pubid_literal() {
                found = true;
            } else {
                self.fatal(code::PUBID_REQUIRED);
            }
            if self.skip_blanks() == 0 {
                self.fatal(code::SPACE_REQUIRED);
            }
            if self.parse_system_literal() {
                found = true;
            } else {
                self.fatal(code::URI_REQUIRED);
            }
        }
        found
    }

    /// `xmlParseSystemLiteral()`.
    fn parse_system_literal(&mut self) -> bool {
        let stop = self.raw();
        if stop != b'"' && stop != b'\'' {
            self.fatal(code::LITERAL_NOT_STARTED);
            return false;
        }
        self.next();
        let mut length = 0;
        let (mut c, mut l) = self.current_char();
        while is_char(c) && c != u32::from(stop) {
            length += l;
            if length > MAX_NAME_LENGTH {
                self.fatal(code::NAME_TOO_LONG);
                return false;
            }
            self.nextl(l);
            (c, l) = self.current_char();
        }
        if !is_char(c) {
            self.fatal(code::LITERAL_NOT_FINISHED);
        } else {
            self.next();
        }
        true
    }

    /// `xmlParsePubidLiteral()`.
    fn parse_pubid_literal(&mut self) -> bool {
        let stop = self.raw();
        if stop != b'"' && stop != b'\'' {
            self.fatal(code::LITERAL_NOT_STARTED);
            return false;
        }
        self.next();
        let mut length = 0;
        while is_pubid_char(self.raw()) && self.raw() != stop && !self.stopped() {
            length += 1;
            if length > MAX_NAME_LENGTH {
                self.fatal(code::NAME_TOO_LONG);
                return false;
            }
            self.next();
        }
        if self.raw() != stop {
            self.fatal(code::LITERAL_NOT_FINISHED);
        } else {
            self.nextl(1);
        }
        true
    }

    /// `xmlParseName()`.
    fn parse_name(&mut self) -> Option<Vec<u8>> {
        let start = self.cur;
        let c = self.raw();
        if c.is_ascii_alphabetic() || c == b'_' || c == b':' {
            let mut i = start + 1;
            while {
                let c = self.b(i);
                c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b':' | b'.')
            } {
                i += 1;
            }
            let c = self.b(i);
            if c > 0 && c < 0x80 {
                if i - start > MAX_NAME_LENGTH {
                    self.fatal(code::NAME_TOO_LONG);
                    return None;
                }
                self.cur = i;
                return Some(self.buf[start..i].to_vec());
            }
        }
        self.parse_name_complex()
    }

    /// `xmlParseNameComplex()`.
    fn parse_name_complex(&mut self) -> Option<Vec<u8>> {
        let (mut c, mut l) = self.current_char();
        if c == u32::from(b' ')
            || c == u32::from(b'>')
            || c == u32::from(b'/')
            || !is_name_start_char(c)
        {
            return None;
        }
        let mut length = l;
        self.nextl(l);
        (c, l) = self.current_char();
        while c != u32::from(b' ')
            && c != u32::from(b'>')
            && c != u32::from(b'/')
            && is_name_char(c)
        {
            length += l;
            self.nextl(l);
            (c, l) = self.current_char();
        }
        if length > MAX_NAME_LENGTH {
            self.fatal(code::NAME_TOO_LONG);
            return None;
        }
        let end = if self.raw() == b'\n' && self.cur > 0 && self.b(self.cur - 1) == b'\r' {
            self.cur - 1
        } else {
            self.cur
        };
        Some(self.buf[end - length..end].to_vec())
    }

    /// `xmlParsePI()`.
    fn parse_pi(&mut self) {
        if self.raw() != b'<' || self.nxt(1) != b'?' {
            return;
        }
        self.skip(2);
        if self.parse_pi_target().is_none() {
            self.fatal(code::PI_NOT_STARTED);
            return;
        }
        if self.raw() == b'?' && self.nxt(1) == b'>' {
            self.skip(2);
            return;
        }
        if self.skip_blanks() == 0 {
            self.fatal(code::SPACE_REQUIRED);
        }
        let (mut c, mut l) = self.current_char();
        while is_char(c) && (c != u32::from(b'?') || self.nxt(1) != b'>') {
            self.nextl(l);
            (c, l) = self.current_char();
        }
        if c != u32::from(b'?') {
            self.fatal(code::PI_NOT_FINISHED);
        } else {
            self.skip(2);
        }
    }

    /// `xmlParsePITarget()`.
    fn parse_pi_target(&mut self) -> Option<Vec<u8>> {
        let name = self.parse_name()?;
        if name.len() >= 3 && name[..3].eq_ignore_ascii_case(b"xml") {
            if name.len() == 3 {
                self.fatal(code::RESERVED_XML_NAME);
                return Some(name);
            }
            if name == b"xml-stylesheet" || name == b"xml-model" {
                return Some(name);
            }
        }
        if name.contains(&b':') {
            self.error(code::NS_ERR_COLON);
        }
        Some(name)
    }

    /// `xmlParseComment()`.
    fn parse_comment(&mut self) {
        if self.raw() != b'<' || self.nxt(1) != b'!' {
            return;
        }
        self.skip(2);
        if self.raw() != b'-' || self.nxt(1) != b'-' {
            return;
        }
        self.skip(2);
        let fast = |c: u8| (c > b'-' && c <= 0x7F) || (0x20..b'-').contains(&c) || c == 0x09;
        let mut i = self.cur;
        loop {
            while self.b(i) == b'\n' {
                self.line += 1;
                i += 1;
            }
            loop {
                while fast(self.b(i)) {
                    i += 1;
                }
                if self.b(i) == b'\n' {
                    while self.b(i) == b'\n' {
                        self.line += 1;
                        i += 1;
                    }
                    continue;
                }
                self.cur = i;
                if self.b(i) == b'\r' && self.b(i + 1) == b'\n' {
                    self.cur = i + 1;
                    i += 2;
                    self.line += 1;
                    continue;
                }
                i = self.cur;
                if self.b(i) == b'-' {
                    if self.b(i + 1) == b'-' {
                        if self.b(i + 2) == b'>' {
                            self.skip(3);
                            return;
                        }
                        self.fatal(code::HYPHEN_IN_COMMENT);
                        i += 1;
                    }
                    i += 1;
                    continue;
                }
                break;
            }
            let c = self.b(i);
            if !((0x20..=0x7F).contains(&c) || c == 0x09 || c == 0x0A) {
                break;
            }
        }
        self.parse_comment_complex();
    }

    /// `xmlParseCommentComplex()`.
    fn parse_comment_complex(&mut self) {
        let (q, ql) = self.current_char();
        if q == 0 {
            self.fatal(code::COMMENT_NOT_FINISHED);
            return;
        }
        if !is_char(q) {
            self.fatal(code::INVALID_CHAR);
            return;
        }
        self.nextl(ql);
        let (r, rl) = self.current_char();
        if r == 0 {
            self.fatal(code::COMMENT_NOT_FINISHED);
            return;
        }
        if !is_char(r) {
            self.fatal(code::INVALID_CHAR);
            return;
        }
        self.nextl(rl);
        let (mut q, mut r) = (q, r);
        let (mut c, mut l) = self.current_char();
        if c == 0 {
            self.fatal(code::COMMENT_NOT_FINISHED);
            return;
        }
        let hyphen = u32::from(b'-');
        while is_char(c) && (c != u32::from(b'>') || r != hyphen || q != hyphen) {
            if r == hyphen && q == hyphen {
                self.fatal(code::HYPHEN_IN_COMMENT);
            }
            q = r;
            r = c;
            self.nextl(l);
            (c, l) = self.current_char();
        }
        if c == 0 {
            self.fatal(code::COMMENT_NOT_FINISHED);
        } else if !is_char(c) {
            self.fatal(code::INVALID_CHAR);
        } else {
            self.next();
        }
    }

    /// `xmlParseStartTag()` (SAX1): the element name, `None` if there is none.
    fn parse_start_tag(&mut self) -> Option<Vec<u8>> {
        if self.raw() != b'<' {
            return None;
        }
        self.cur += 1;
        let Some(name) = self.parse_name() else {
            self.fatal(code::NAME_REQUIRED);
            return None;
        };
        self.skip_blanks();
        let mut attributes: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
        while self.raw() != b'>'
            && (self.raw() != b'/' || self.nxt(1) != b'>')
            && is_byte_char(self.raw())
            && !self.stopped()
        {
            let Some((attribute, value)) = self.parse_attribute() else {
                break;
            };
            if let Some(value) = value {
                if attributes
                    .iter()
                    .any(|(existing, _)| *existing == attribute)
                {
                    self.fatal(code::ATTRIBUTE_REDEFINED);
                } else {
                    attributes.push((attribute, value));
                }
            }
            if self.raw() == b'>' || (self.raw() == b'/' && self.nxt(1) == b'>') {
                break;
            }
            if self.skip_blanks() == 0 {
                self.fatal(code::SPACE_REQUIRED);
            }
        }
        if self.disable_sax == 0 {
            self.sink.start_element(&name, &attributes);
        }
        Some(name)
    }

    /// `xmlParseAttribute()`.
    fn parse_attribute(&mut self) -> Option<(Vec<u8>, Option<Vec<u8>>)> {
        let Some(name) = self.parse_name() else {
            self.fatal(code::NAME_REQUIRED);
            return None;
        };
        self.skip_blanks();
        if self.raw() != b'=' {
            self.fatal(code::ATTRIBUTE_WITHOUT_VALUE);
            return Some((name, None));
        }
        self.next();
        self.skip_blanks();
        let value = self.parse_att_value();
        Some((name, value))
    }

    /// `xmlParseAttValueInternal()` without normalization; entities are replaced.
    fn parse_att_value(&mut self) -> Option<Vec<u8>> {
        let quote = self.raw();
        if quote != b'"' && quote != b'\'' {
            self.fatal(code::ATTRIBUTE_NOT_STARTED);
            return None;
        }
        self.nextl(1);
        let mut value = Vec::new();
        loop {
            if self.stopped() {
                return None;
            }
            if self.cur >= self.end {
                self.fatal(code::ATTRIBUTE_NOT_FINISHED);
                return None;
            }
            let c = self.raw();
            if c >= 0x80 {
                let length = self.utf8_multibyte_len();
                if length == 0 {
                    value.extend_from_slice("\u{FFFD}".as_bytes());
                    self.nextl(1);
                } else {
                    value.extend_from_slice(&self.buf[self.cur..self.cur + length]);
                    self.nextl(length);
                }
            } else if c != b'&' {
                if c > 0x20 {
                    if c == quote {
                        break;
                    }
                    if c == b'<' {
                        self.fatal(code::LT_IN_ATTRIBUTE);
                    }
                    value.push(c);
                } else if !is_byte_char(c) {
                    self.fatal(code::INVALID_CHAR);
                    value.extend_from_slice("\u{FFFD}".as_bytes());
                } else {
                    value.push(b' ');
                    if c == b'\r' && self.nxt(1) == b'\n' {
                        self.cur += 1;
                    }
                }
                self.nextl(1);
            } else if self.nxt(1) == b'#' {
                let val = self.parse_char_ref();
                if val == 0 {
                    return None;
                }
                push_utf8(&mut value, val);
            } else {
                let Some(name) = self.parse_entity_ref() else {
                    continue;
                };
                if let Some(content) = self.lookup_entity(&name) {
                    value.extend_from_slice(content);
                }
            }
        }
        self.nextl(1);
        Some(value)
    }

    /// `xmlParseCharRef()`: the code point, 0 for an error.
    fn parse_char_ref(&mut self) -> u32 {
        let mut val: u32 = 0;
        let mut count = 0;
        if self.raw() == b'&' && self.nxt(1) == b'#' && self.nxt(2) == b'x' {
            self.skip(3);
            while self.raw() != b';' && !self.stopped() {
                if count > 20 {
                    count = 0;
                } else {
                    count += 1;
                }
                let c = self.raw();
                if c.is_ascii_digit() {
                    val = val * 16 + u32::from(c - b'0');
                } else if (b'a'..=b'f').contains(&c) && count < 20 {
                    val = val * 16 + u32::from(c - b'a') + 10;
                } else if (b'A'..=b'F').contains(&c) && count < 20 {
                    val = val * 16 + u32::from(c - b'A') + 10;
                } else {
                    self.fatal(code::INVALID_HEX_CHARREF);
                    val = 0;
                    break;
                }
                val = val.min(0x110000);
                self.next();
                count += 1;
            }
            if self.raw() == b';' {
                self.cur += 1;
            }
        } else if self.raw() == b'&' && self.nxt(1) == b'#' {
            self.skip(2);
            while self.raw() != b';' {
                let c = self.raw();
                if c.is_ascii_digit() {
                    val = val * 10 + u32::from(c - b'0');
                } else {
                    self.fatal(code::INVALID_DEC_CHARREF);
                    val = 0;
                    break;
                }
                val = val.min(0x110000);
                self.next();
            }
            if self.raw() == b';' {
                self.cur += 1;
            }
        } else {
            if self.raw() == b'&' {
                self.skip(1);
            }
            self.fatal(code::INVALID_CHARREF);
        }
        if val >= 0x110000 {
            self.fatal(code::INVALID_CHAR);
            val = 0xFFFD;
        } else if !is_char(val) {
            self.fatal(code::INVALID_CHAR);
        }
        val
    }

    /// `xmlParseEntityRefInternal()`.
    fn parse_entity_ref(&mut self) -> Option<Vec<u8>> {
        if self.raw() != b'&' {
            return None;
        }
        self.next();
        let Some(name) = self.parse_name() else {
            self.fatal(code::NAME_REQUIRED);
            return None;
        };
        if self.raw() != b';' {
            self.fatal(code::ENTITYREF_SEMICOL_MISSING);
            return None;
        }
        self.next();
        Some(name)
    }

    /// `xmlLookupGeneralEntity()` with the `getEntity` handler of the compatibility layer, which
    /// hands predefined entities in content to the character handler itself.
    fn lookup_entity(&mut self, name: &[u8]) -> Option<&'static [u8]> {
        let entity = predefined_entity(name);
        match entity {
            Some(content) => {
                if self.state == State::Content {
                    self.sink.characters(content);
                }
            }
            None => {
                if self.standalone == 1 || !self.has_external_subset {
                    self.fatal(code::UNDECLARED_ENTITY);
                } else {
                    self.error(code::WAR_UNDECLARED_ENTITY);
                }
            }
        }
        entity
    }

    /// `xmlParseReference()`.
    fn parse_reference(&mut self) {
        if self.raw() != b'&' {
            return;
        }
        if self.nxt(1) == b'#' {
            let value = self.parse_char_ref();
            if value == 0 {
                return;
            }
            let mut out = Vec::new();
            push_utf8(&mut out, value);
            if self.disable_sax == 0 {
                self.sink.characters(&out);
            }
            return;
        }
        if let Some(name) = self.parse_entity_ref() {
            self.lookup_entity(&name);
        }
    }

    /// `xmlParseCharDataInternal()`.
    fn parse_char_data(&mut self) {
        let test_char_data =
            |c: u8| c == 0x09 || ((0x20..=0x7F).contains(&c) && !matches!(c, b'&' | b'<' | b']'));
        let mut line = self.line;
        let mut i = self.cur;
        loop {
            'body: {
                loop {
                    while self.b(i) == b' ' {
                        i += 1;
                    }
                    if self.b(i) != b'\n' {
                        break;
                    }
                    while self.b(i) == b'\n' {
                        self.line += 1;
                        i += 1;
                    }
                }
                if self.b(i) == b'<' {
                    if i > self.cur {
                        let start = self.cur;
                        self.cur = i;
                        if self.disable_sax == 0 {
                            self.sink.characters(&self.buf[start..i]);
                        }
                    }
                    return;
                }
                loop {
                    while test_char_data(self.b(i)) {
                        i += 1;
                    }
                    if self.b(i) == b'\n' {
                        while self.b(i) == b'\n' {
                            self.line += 1;
                            i += 1;
                        }
                        continue;
                    }
                    if self.b(i) == b']' {
                        if self.b(i + 1) == b']' && self.b(i + 2) == b'>' {
                            self.fatal(code::MISPLACED_CDATA_END);
                            self.cur = i + 1;
                            return;
                        }
                        i += 1;
                        continue;
                    }
                    break;
                }
                if i > self.cur && self.disable_sax == 0 {
                    self.sink.characters(&self.buf[self.cur..i]);
                    line = self.line;
                }
                self.cur = i;
                if self.b(i) == b'\r' && self.b(i + 1) == b'\n' {
                    self.cur = i + 1;
                    i += 2;
                    self.line += 1;
                    break 'body;
                }
                if self.b(i) == b'<' || self.b(i) == b'&' {
                    return;
                }
                i = self.cur;
            }
            let c = self.b(i);
            if !((0x20..=0x7F).contains(&c) || c == 0x09 || c == 0x0A) {
                break;
            }
        }
        self.line = line;
        self.parse_char_data_complex();
    }

    /// `xmlParseCharDataComplex()`.
    fn parse_char_data_complex(&mut self) {
        let mut out = Vec::new();
        let (mut c, mut l) = self.current_char();
        while c != u32::from(b'<') && c != u32::from(b'&') && is_char(c) {
            if c == u32::from(b']') && self.nxt(1) == b']' && self.nxt(2) == b'>' {
                self.fatal(code::MISPLACED_CDATA_END);
            }
            push_utf8(&mut out, c);
            self.nextl(l);
            if out.len() >= BIG_BUFFER_SIZE {
                if self.disable_sax == 0 {
                    self.sink.characters(&out);
                }
                out.clear();
            }
            (c, l) = self.current_char();
        }
        if !out.is_empty() && self.disable_sax == 0 {
            self.sink.characters(&out);
        }
        if self.cur < self.end {
            if c == 0 && self.raw() != 0 {
                self.fatal(code::INVALID_CHAR);
                self.nextl(1);
            } else if c != u32::from(b'<') && c != u32::from(b'&') {
                self.fatal(code::INVALID_CHAR);
                self.nextl(l);
            }
        }
    }

    /// The CDATA section state of the push parser; `false` after an encoding error, which ends
    /// parsing.
    fn cdata_section(&mut self) -> bool {
        let rest = &self.buf[self.cur..];
        let content = &rest[..rest.iter().position(|&c| c == 0).unwrap_or(rest.len())];
        match content.windows(3).position(|window| window == b"]]>") {
            None => {
                let size = self.end - self.cur;
                let valid = check_cdata_push(&self.buf[self.cur..self.cur + size], false);
                if valid <= 0 {
                    self.cur += valid.unsigned_abs();
                    self.encoding_error_once();
                    return false;
                }
                let valid = valid.unsigned_abs();
                if self.disable_sax == 0 {
                    self.sink.characters(&self.buf[self.cur..self.cur + valid]);
                }
                self.skipl(valid);
            }
            Some(base) => {
                let valid = check_cdata_push(&self.buf[self.cur..self.cur + base], true);
                if valid < 0 || valid.unsigned_abs() != base {
                    self.cur += valid.unsigned_abs();
                    self.encoding_error_once();
                    return false;
                }
                if base == 0 {
                    if self.disable_sax == 0
                        && self.cur >= self.base + 9
                        && &self.buf[self.cur - 9..self.cur] == b"<![CDATA["
                    {
                        self.sink.characters(b"");
                    }
                } else if self.disable_sax == 0 {
                    self.sink.characters(&self.buf[self.cur..self.cur + base]);
                }
                self.skipl(base + 3);
                self.state = State::Content;
            }
        }
        true
    }

    /// `xmlParseEndTag1()`.
    fn parse_end_tag(&mut self) {
        self.skip(2);
        let name = self.names.last().cloned().unwrap_or_default();
        let matched = self.parse_name_and_compare(&name);
        self.skip_blanks();
        if self.raw() != b'>' {
            self.fatal(code::GT_REQUIRED);
        } else {
            self.cur += 1;
        }
        if !matched {
            self.fatal(code::TAG_NAME_MISMATCH);
        }
        if self.disable_sax == 0 {
            self.sink.end_element(&name);
        }
        self.names.pop();
    }

    /// `xmlParseNameAndCompare()`: whether the name equals the open element.
    fn parse_name_and_compare(&mut self, other: &[u8]) -> bool {
        let mut i = self.cur;
        let mut matched = 0;
        while self.b(i) != 0 && matched < other.len() && self.b(i) == other[matched] {
            i += 1;
            matched += 1;
        }
        if matched == other.len() && (self.b(i) == b'>' || is_blank_ch(self.b(i))) {
            self.cur = i;
            return true;
        }
        self.parse_name().is_some_and(|name| name == other)
    }
}

// ---------------------------------------------------------------------------------------------
// GeneralUtility::array2xml() and FlexFormTools::flexArray2Xml()
// ---------------------------------------------------------------------------------------------

/// `FlexFormTools::flexArray2Xml()`: the XML of a flex form value, with the XML declaration.
pub fn flex_array_to_xml(array: &Array) -> String {
    let parent_tag_map: Array = [
        ("data", "sheet"),
        ("sheet", "language"),
        ("language", "field"),
        ("el", "field"),
        ("field", "value"),
        ("field:el", "el"),
        ("el:_IS_NUM", "section"),
        ("section", "itemType"),
    ]
    .into_iter()
    .collect();
    let mut options = Array::new();
    options.insert("parentTagMap", parent_tag_map);
    options.insert("disableTypeAttrib", 2);
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\" standalone=\"yes\" ?>\n{}",
        array2xml(array, "", "T3FlexForms", 4, &options)
    )
}

/// `GeneralUtility::array2xml($array, $NSprefix, 0, $docTag, $spaceInd, $options)`.
pub fn array2xml(
    array: &Array,
    ns_prefix: &str,
    doc_tag: &str,
    space_ind: i64,
    options: &Array,
) -> String {
    let xml = array2xml_level(
        array,
        ns_prefix.as_bytes(),
        0,
        doc_tag.as_bytes(),
        space_ind,
        options,
        &StackData::default(),
    );
    String::from_utf8_lossy(&xml).into_owned()
}

/// `$stackData` of `array2xml()`; `None` where the key is not set.
#[derive(Default)]
struct StackData {
    parent_tag_name: Option<Vec<u8>>,
    grand_parent_tag_name: Option<Vec<u8>>,
    path: Option<Vec<u8>>,
}

/// `isset($array[$a][$b]...)`: the value along a path of keys, if not null.
fn isset_in<'a>(array: &'a Array, keys: &[Key]) -> Option<&'a Value> {
    let (first, rest) = keys.split_first()?;
    let mut value = array.get(first)?;
    for key in rest {
        match value {
            Value::Array(inner) => value = inner.get(key)?,
            _ => return None,
        }
    }
    (!value.is_null()).then_some(value)
}

fn concat(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

fn array2xml_level(
    array: &Array,
    ns_prefix: &[u8],
    level: usize,
    doc_tag: &[u8],
    space_ind: i64,
    options: &Array,
    stack_data: &StackData,
) -> Vec<u8> {
    const BINARY_CHARS: &[u8] = b"\0\x01\x02\x03\x04\x05\x06\x07\x08\x0B\x0C\x0E\x0F\x10\x11\x12\x13\x14\x15\x16\x17\x18\x19\x1A\x1B\x1C\x1D\x1E\x1F";
    let indent_char = if space_ind != 0 { b' ' } else { b'\t' };
    let indent_n = if space_ind > 0 { space_ind as usize } else { 1 };
    let nl: &[u8] = if space_ind >= 0 { b"\n" } else { b"" };
    let indent = |level: usize| -> Vec<u8> {
        if space_ind >= 0 {
            vec![indent_char; (level + 1) * indent_n]
        } else {
            Vec::new()
        }
    };
    let option = |keys: &[&[u8]]| {
        isset_in(
            options,
            &keys
                .iter()
                .map(|key| Key::from_bytes(key))
                .collect::<Vec<_>>(),
        )
        .cloned()
    };
    let parent = stack_data.parent_tag_name.as_deref();
    let mut output = Vec::new();
    for (key, value) in array.iter() {
        let mut attr: Vec<u8> = Vec::new();
        let mut tag_name: Vec<u8> = php::key_string(key).into_bytes();
        let index_attr = |tag: &[u8]| concat(&[b" index=\"", &escape(tag), b"\""]);
        let grand_parent_tag = match (&stack_data.grand_parent_tag_name, parent) {
            (Some(grand_parent), Some(parent)) => {
                option(&[b"grandParentTagMap", &concat(&[grand_parent, b"/", parent])])
            }
            _ => None,
        };
        if let Some(mapped) = grand_parent_tag {
            attr.extend(index_attr(&tag_name));
            tag_name = php::bytes(&mapped);
        } else if let Some(mapped) = parent
            .and_then(|parent| option(&[b"parentTagMap", &concat(&[parent, b":_IS_NUM"])]))
            .filter(|_| is_integer_bytes(&tag_name))
        {
            attr.extend(index_attr(&tag_name));
            tag_name = php::bytes(&mapped);
        } else if let Some(mapped) = parent
            .and_then(|parent| option(&[b"parentTagMap", &concat(&[parent, b":", &tag_name])]))
        {
            attr.extend(index_attr(&tag_name));
            tag_name = php::bytes(&mapped);
        } else if let Some(mapped) = parent.and_then(|parent| option(&[b"parentTagMap", parent])) {
            attr.extend(index_attr(&tag_name));
            tag_name = php::bytes(&mapped);
        } else if is_integer_bytes(&tag_name) {
            if option(&[b"useNindex"]).is_some_and(|flag| flag.to_bool()) {
                tag_name = concat(&[b"n", &tag_name]);
            } else {
                attr.extend(concat(&[b" index=\"", &tag_name, b"\""]));
                tag_name = match option(&[b"useIndexTagForNum"]) {
                    Some(tag) if tag.to_bool() => php::bytes(&tag),
                    _ => b"numIndex".to_vec(),
                };
            }
        } else if let Some(tag) = option(&[b"useIndexTagForAssoc"]).filter(Value::to_bool) {
            attr.extend(index_attr(&tag_name));
            tag_name = php::bytes(&tag);
        }
        tag_name.retain(|&c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-');
        tag_name.truncate(100);
        let content = if let Value::Array(inner) = value {
            let path = concat(&[stack_data.path.as_deref().unwrap_or(b""), b"/", &tag_name]);
            let alternative = option(&[b"alt_options"])
                .and_then(|_| option(&[b"alt_options", &path]))
                .filter(Value::to_bool);
            let (sub_options, clear_stack_path) = match &alternative {
                Some(Value::Array(sub_options)) => (
                    sub_options.clone(),
                    get(sub_options, "clearStackPath").is_some_and(Value::to_bool),
                ),
                Some(_) => (Array::new(), false),
                None => (options.clone(), false),
            };
            let content = if inner.is_empty() {
                Vec::new()
            } else {
                let child_stack = StackData {
                    parent_tag_name: Some(tag_name.clone()),
                    grand_parent_tag_name: Some(parent.unwrap_or(b"").to_vec()),
                    path: Some(if clear_stack_path { Vec::new() } else { path }),
                };
                concat(&[
                    nl,
                    &array2xml_level(
                        inner,
                        ns_prefix,
                        level + 1,
                        b"",
                        space_ind,
                        &sub_options,
                        &child_stack,
                    ),
                    &indent(level),
                ])
            };
            if option(&[b"disableTypeAttrib"]).is_none_or(|flag| php::int(&flag) != 2) {
                attr.extend_from_slice(b" type=\"array\"");
            }
            content
        } else {
            let string_value = php::bytes(value);
            if !string_value.is_empty() && string_value.iter().any(|c| BINARY_CHARS.contains(c)) {
                attr.extend_from_slice(b" base64=\"1\"");
                concat(&[nl, &base64_chunks(&string_value)])
            } else {
                let type_name = match value {
                    Value::Null => Some("NULL"),
                    Value::Bool(_) => Some("boolean"),
                    Value::Int(_) => Some("integer"),
                    Value::Float(_) => Some("double"),
                    Value::String(_) => None,
                    _ => Some("object"),
                };
                if let Some(type_name) = type_name
                    && !option(&[b"disableTypeAttrib"]).is_some_and(|flag| flag.to_bool())
                {
                    attr.extend(concat(&[b" type=\"", type_name.as_bytes(), b"\""]));
                }
                escape(&string_value)
            }
        };
        if !tag_name.is_empty() {
            output.extend(concat(&[
                &indent(level),
                b"<",
                ns_prefix,
                &tag_name,
                &attr,
                b">",
                &content,
                b"</",
                ns_prefix,
                &tag_name,
                b">",
                nl,
            ]));
        }
    }
    if level == 0 {
        output = concat(&[b"<", doc_tag, b">", nl, &output, b"</", doc_tag, b">"]);
    }
    output
}

/// `htmlspecialchars()` with the default flags.
fn escape(value: &[u8]) -> Vec<u8> {
    typo3_php::string::htmlspecialchars(
        value,
        typo3_php::string::ENT_QUOTES | typo3_php::string::ENT_SUBSTITUTE,
        b"UTF-8",
        true,
        &mut Warnings(&mut Vec::new()),
    )
}

// ---------------------------------------------------------------------------------------------
// FlexFormTools: data structure identifier and parsing
// ---------------------------------------------------------------------------------------------

/// The data structure of a flex field for a record: `FlexFormTools::getDataStructureIdentifier()`
/// and `parseDataStructureByIdentifier()` with the TCA schema of the table. `None` where upstream
/// throws `InvalidIdentifierException` (no or an unreadable data structure). `field_config` is what
/// upstream hands to the identifier events, whose listeners do not get it here.
pub fn data_structure(
    ctx: &Ctx<'_>,
    table: &str,
    field: &str,
    _field_config: &Array,
    row: &Array,
) -> Result<Option<Array>, Error> {
    resolve_data_structure(
        ctx.db.schema(table).map(|schema| &**schema),
        ctx.env.files,
        table,
        field,
        row,
    )
}

/// `FlexFormTools::getDataStructureIdentifier()`; `None` where upstream finds no data structure
/// in the TCA (`InvalidTcaException`).
pub fn data_structure_identifier(
    ctx: &Ctx<'_>,
    table: &str,
    field: &str,
    row: &Array,
) -> Result<Option<String>, Error> {
    let Some(schema) = ctx.db.schema(table) else {
        return Ok(None);
    };
    match identifier_of(schema, ctx.env.files, table, field, row) {
        Ok(identifier) => Ok(php::json_encode(&Value::Array(identifier))),
        Err(Error::Exception { class, .. }) if class == INVALID_TCA => Ok(None),
        Err(error) => Err(error),
    }
}

/// The identifier after the listeners.
fn identifier_of(
    schema: &Schema,
    files: &dyn FileResolver,
    table: &str,
    field: &str,
    row: &Array,
) -> Result<Array, Error> {
    let key = data_structure_key(schema, table, field, row)?;
    let identifier: Array = [
        ("type", "tca"),
        ("tableName", table),
        ("fieldName", field),
        ("dataStructureKey", key.as_str()),
    ]
    .into_iter()
    .map(|(name, value)| (Key::from(name), Value::from(value)))
    .collect();
    files.modify_data_structure_identifier(table, field, row, identifier)
}

/// `FlexFormTools::parseDataStructureByIdentifier()` of identifiers of the type `tca`; `None`
/// where upstream throws `InvalidIdentifierException` or `InvalidDataStructureException`.
pub fn data_structure_by_identifier(
    ctx: &Ctx<'_>,
    identifier: &str,
) -> Result<Option<Array>, Error> {
    let Some(Value::Array(identifier)) = php::json_decode(identifier) else {
        return Ok(None);
    };
    if php::string_at(&identifier, "type") != "tca" {
        return Err(Error::unsupported(
            "data structures that are not defined in the TCA",
        ));
    }
    let table = php::string_at(&identifier, "tableName");
    let Some(schema) = ctx.db.schema(&table) else {
        return Ok(None);
    };
    match parsed_data_structure(schema, ctx.env.files, &identifier) {
        Err(error) if is_invalid_data_structure(&error) => Ok(None),
        parsed => parsed,
    }
}

/// [`data_structure()`] with the schema of the table and the file resolver.
fn resolve_data_structure(
    schema: Option<&Schema>,
    files: &dyn FileResolver,
    table: &str,
    field: &str,
    row: &Array,
) -> Result<Option<Array>, Error> {
    let Some(schema) = schema else {
        return Err(Error::exception(
            UNDEFINED_SCHEMA,
            1661540376,
            format!("No TCA schema exists for the name \"{table}\"."),
        ));
    };
    let identifier = identifier_of(schema, files, table, field, row)?;
    parsed_data_structure(schema, files, &identifier)
}

/// The data structure of a flex field by its identifier, after the listeners.
fn parsed_data_structure(
    schema: &Schema,
    files: &dyn FileResolver,
    identifier: &Array,
) -> Result<Option<Array>, Error> {
    let field = php::string_at(identifier, "fieldName");
    let key = php::string_at(identifier, "dataStructureKey");
    let data_structure = data_structure_for_key(schema, &field, &key);
    if data_structure.is_empty() {
        return Ok(None);
    }
    let Some(data_structure) = data_structure_to_array(files, &data_structure)? else {
        return Ok(None);
    };
    let data_structure = ensure_default_sheet(data_structure)?;
    let data_structure = resolve_file_directives(files, data_structure)?;
    let data_structure = check_migrate_prepare_flex_tca(data_structure)?;
    files
        .modify_data_structure(data_structure, identifier)
        .map(Some)
}

/// `FlexFormFieldType::getDataStructure()`.
fn field_data_structure(field: &Field) -> Option<String> {
    if field.field_type() != "flex" {
        return None;
    }
    Some(match get(&field.config, "ds") {
        Some(Value::String(ds)) => String::from_utf8_lossy(ds).into_owned(),
        _ => String::new(),
    })
}

/// `getDataStructureIdentifierFromTcaSchema()`: the `dataStructureKey` of the identifier.
fn data_structure_key(
    schema: &Schema,
    table: &str,
    field: &str,
    row: &Array,
) -> Result<String, Error> {
    if schema.supports_sub_schema() {
        let type_field = sub_schema_type_field(schema)?;
        let record_type = php::string_at(row, &type_field);
        if !record_type.is_empty()
            && let Some(sub_schema) = schema.sub_schema(&record_type)
            && let Some(sub_field) = sub_schema.field(field)
        {
            if field_data_structure(sub_field).is_some_and(|ds| !ds.is_empty()) {
                return Ok(record_type);
            }
            return Err(Error::exception(
                INVALID_TCA,
                1751796940,
                format!(
                    "TCA misconfiguration in table \"{table}\" field \"{field}\" with record type \"{record_type}\" The field is either not configured as type=\"flex\" or no valid data structure is defined for this record type."
                ),
            ));
        }
    }
    let Some(base_field) = schema.field(field) else {
        return Err(Error::exception(
            UNDEFINED_FIELD,
            1661615151,
            format!("The field \"{field}\" is not defined for the TCA schema \"{table}\"."),
        ));
    };
    if field_data_structure(base_field).is_some_and(|ds| !ds.is_empty()) {
        return Ok("default".to_string());
    }
    Err(Error::exception(
        INVALID_TCA,
        1732198004,
        format!(
            "TCA misconfiguration in table \"{table}\" field \"{field}\" config section: The field is either not configured as type=\"flex\" or no valid data structure is defined."
        ),
    ))
}

/// The field name of `TcaSchema::getSubSchemaTypeInformation()`.
fn sub_schema_type_field(schema: &Schema) -> Result<String, Error> {
    let type_information = php::string_at(&schema.ctrl, "type");
    let invalid =
        |code: i64, message: String| Err(Error::exception(INVALID_SCHEMA_TYPE, code, message));
    if let Some((local, _)) = type_information.split_once(':') {
        let Some(local_field) = schema.field(local).filter(|field| field.is_relational()) else {
            return invalid(
                1749241444,
                format!(
                    "The schema \"{}\" defines a foreign field type \"{type_information}\" but there is either no such local field \"{local}\" or the field is no relational field.",
                    schema.name
                ),
            );
        };
        let target = match local_field.field_type().as_str() {
            "group" => local_field
                .allowed_schema_names()
                .first()
                .cloned()
                .unwrap_or_default(),
            _ => php::string_at(&local_field.config, "foreign_table"),
        };
        if target.is_empty() {
            return invalid(
                1749241445,
                format!(
                    "The schema \"{}\" defines a foreign field type \"{type_information}\" but the local field \"{local}\" does not provide a valid realtion.",
                    schema.name
                ),
            );
        }
        return Ok(local.to_string());
    }
    if !schema.has_field(&type_information) {
        return invalid(
            1749241446,
            format!(
                "The schema \"{}\" defines a field type \"{type_information}\" but there is no such field.",
                schema.name
            ),
        );
    }
    Ok(type_information)
}

/// `resolveDataStructureFromTcaSchema()`.
fn data_structure_for_key(schema: &Schema, field: &str, key: &str) -> String {
    if schema.supports_sub_schema()
        && let Some(sub_field) = schema
            .sub_schema(key)
            .and_then(|sub_schema| sub_schema.field(field))
        && let Some(ds) = field_data_structure(sub_field)
    {
        return ds;
    }
    if key == "default"
        && let Some(ds) = schema
            .field(field)
            .and_then(|field| field_data_structure(field))
    {
        return ds;
    }
    String::new()
}

/// `GeneralUtility::getFileAbsFileName()` and `is_file()`.
fn existing_file(files: &dyn FileResolver, path: &str) -> Option<PathBuf> {
    files.resolve(path).filter(|file| file.is_file())
}

/// `convertDataStructureToArray()`; `None` for `InvalidIdentifierException`.
fn data_structure_to_array(
    files: &dyn FileResolver,
    data_structure: &str,
) -> Result<Option<Array>, Error> {
    let trimmed = php::trim(data_structure);
    let content = match trimmed.strip_prefix("FILE:") {
        Some(file_name) => match existing_file(files, file_name) {
            Some(file) => std::fs::read(&file).unwrap_or_default(),
            None => return Ok(None),
        },
        None => data_structure.as_bytes().to_vec(),
    };
    Ok(xml2array_checked(&content)?.ok())
}

/// `ensureDefaultSheet()`.
fn ensure_default_sheet(mut data_structure: Array) -> Result<Array, Error> {
    let root = get(&data_structure, "ROOT")
        .filter(|root| !root.is_null())
        .cloned();
    if root.is_some() && php::isset(get(&data_structure, "sheets")) {
        return Err(Error::exception(
            "RuntimeException",
            1440676540,
            "Parsed data structure has both ROOT and sheets on top level. That is invalid.",
        ));
    }
    if let Some(root @ Value::Array(_)) = root {
        set_in(
            &mut data_structure,
            &[Key::from("sheets"), Key::from("sDEF"), Key::from("ROOT")],
            root,
        );
        data_structure.remove(&Key::from("ROOT"));
    }
    Ok(data_structure)
}

/// `resolveFileDirectives()`.
fn resolve_file_directives(
    files: &dyn FileResolver,
    mut data_structure: Array,
) -> Result<Array, Error> {
    let Some(sheets) = php::array_at(&data_structure, "sheets").cloned() else {
        return Ok(data_structure);
    };
    for (sheet_name, sheet) in sheets.iter() {
        let mut sheet = sheet.clone();
        if !matches!(sheet, Value::Array(_)) {
            let Value::String(path) = &sheet else {
                return Err(Error::exception(
                    "TypeError",
                    0,
                    format!(
                        "trim(): Argument #1 ($string) must be of type string, {} given",
                        typo3_php::php::type_name(&sheet)
                    ),
                ));
            };
            let path = String::from_utf8_lossy(path).into_owned();
            let path = php::trim(&path);
            let file = existing_file(files, path.strip_prefix("FILE:").unwrap_or(path));
            if let Some(file) = file {
                let content = std::fs::read(&file).unwrap_or_default();
                sheet = match xml2array_checked(&content)? {
                    Ok(array) => Value::Array(array),
                    Err(message) => Value::from(message),
                };
            }
        }
        set_in(
            &mut data_structure,
            &[Key::from("sheets"), sheet_name.clone()],
            sheet,
        );
    }
    Ok(data_structure)
}

/// `$array[$a][$b]... = $value`, creating missing levels.
fn set_in(array: &mut Array, keys: &[Key], value: Value) {
    let Some((first, rest)) = keys.split_first() else {
        return;
    };
    if rest.is_empty() {
        array.insert(first.clone(), value);
        return;
    }
    let mut inner = match array.get(first) {
        Some(Value::Array(inner)) => inner.clone(),
        _ => Array::new(),
    };
    set_in(&mut inner, rest, value);
    array.insert(first.clone(), Value::Array(inner));
}

/// `$value['ROOT']['el']` of a sheet in `checkMigratePrepareFlexTca()`, which throws for strings.
fn sheet_elements(sheet: &Value) -> Result<Option<&Array>, Error> {
    let string_offset = || {
        Err(Error::exception(
            "TypeError",
            0,
            "Cannot access offset of type string on string",
        ))
    };
    let root = match sheet {
        Value::Array(sheet) => get(sheet, "ROOT"),
        Value::String(_) => return string_offset(),
        _ => None,
    };
    match root {
        Some(Value::Array(root)) => Ok(match get(root, "el") {
            Some(Value::Array(elements)) => Some(elements),
            _ => None,
        }),
        Some(Value::String(_)) => string_offset(),
        _ => Ok(None),
    }
}

/// `checkMigratePrepareFlexTca()`.
fn check_migrate_prepare_flex_tca(data_structure: Array) -> Result<Array, Error> {
    let Some(sheets) = php::array_at(&data_structure, "sheets") else {
        return Ok(data_structure);
    };
    let mut new_structure = data_structure.clone();
    let is = |value: Option<&Value>, expected: &[u8]| matches!(value, Some(Value::String(s)) if s == expected);
    for (sheet_name, sheet) in sheets.iter() {
        let Some(elements) = sheet_elements(sheet)? else {
            continue;
        };
        for (element_name, element) in elements.iter() {
            let Value::Array(element) = element else {
                continue;
            };
            let element_label = php::key_string(element_name);
            let is_array_type = is(get(element, "type"), b"array");
            let is_section = is(get(element, "section"), b"1");
            if is_array_type != is_section {
                return Err(Error::exception(
                    INVALID_DATA_STRUCTURE,
                    1440685208,
                    format!(
                        "Broken data structure on field name {element_label}. section without type or vice versa is not allowed"
                    ),
                ));
            }
            let element_path = [
                Key::from("sheets"),
                sheet_name.clone(),
                Key::from("ROOT"),
                Key::from("el"),
                element_name.clone(),
            ];
            if !is_array_type {
                let prepared = prepare_flex_field(
                    &element_label,
                    migrate_flex_field(&element_label, element.clone())?,
                )?;
                set_in(&mut new_structure, &element_path, Value::Array(prepared));
                continue;
            }
            let Some(Value::Array(containers)) = get(element, "el") else {
                continue;
            };
            for (container_name, container) in containers.iter() {
                let Some(Value::Array(container_elements)) = (match container {
                    Value::Array(container) => get(container, "el"),
                    _ => None,
                }) else {
                    continue;
                };
                for (name, config) in container_elements.iter() {
                    let Value::Array(config) = config else {
                        continue;
                    };
                    let name_label = php::key_string(name);
                    let container_label = php::key_string(container_name);
                    let config_type = isset_in(config, &[Key::from("config"), Key::from("type")]);
                    let is_relation = matches!(config_type, Some(Value::String(t)) if [&b"inline"[..], b"file", b"folder", b"group", b"category"].contains(&t.as_slice()))
                        || isset_in(config, &[Key::from("config"), Key::from("MM")]).is_some()
                        || isset_in(config, &[Key::from("config"), Key::from("foreign_table")])
                            .is_some();
                    if is_relation {
                        return Err(Error::exception(
                            INVALID_DATA_STRUCTURE,
                            1458745468,
                            format!(
                                "Invalid flex form data structure on field name \"{name_label}\" with element \"{element_label}\" in section container \"{container_label}\": Nesting elements that have database relations in flex form sections is not allowed."
                            ),
                        ));
                    }
                    if is(get(config, "type"), b"array") && is(get(config, "section"), b"1") {
                        return Err(Error::exception(
                            INVALID_DATA_STRUCTURE,
                            1458745712,
                            format!(
                                "Invalid flex form data structure on field name \"{name_label}\" with element \"{element_label}\" in section container \"{container_label}\": Nesting sections in container elements sections is not allowed."
                            ),
                        ));
                    }
                    let prepared = prepare_flex_field(
                        &name_label,
                        migrate_flex_field(&name_label, config.clone())?,
                    )?;
                    let mut path = element_path.to_vec();
                    path.extend([
                        Key::from("el"),
                        container_name.clone(),
                        Key::from("el"),
                        name.clone(),
                    ]);
                    set_in(&mut new_structure, &path, Value::Array(prepared));
                }
            }
        }
    }
    Ok(new_structure)
}

/// `TcaMigration::migrate()` of one flex field: the type validation and `migrateColumnsConfig()`.
/// The migrations of deprecated configuration are not ported.
fn migrate_flex_field(name: &str, mut column: Array) -> Result<Array, Error> {
    if let Some(Value::Array(config)) = get(&column, "config")
        && php::empty(get(config, "type"))
    {
        return Err(Error::exception(
            "UnexpectedValueException",
            1482394401,
            format!("Missing \"type\" in TCA of field \"['dummyTable']['{name}']['config']\"."),
        ));
    }
    if !matches!(get(&column, "config"), Some(Value::Array(_))) && !php::isset(get(&column, "type"))
    {
        let config: Array = [("type", "none")].into_iter().collect();
        column.insert("config", config);
    }
    Ok(column)
}

/// `TcaPreparation::prepare()` of one flex field.
fn prepare_flex_field(name: &str, column: Array) -> Result<Array, Error> {
    let mut column = configure_category_relations(name, column)?;
    let Some(Value::Array(mut config)) = get(&column, "config").cloned() else {
        return Ok(column);
    };
    let field_type = match get(&config, "type") {
        Some(Value::String(field_type)) => Some(String::from_utf8_lossy(field_type).into_owned()),
        _ => None,
    };
    let field_type = field_type.as_deref();
    if field_type == Some("file") {
        let references: Array = [
            ("foreign_table", "sys_file_reference"),
            ("foreign_field", "uid_foreign"),
            ("foreign_sortby", "sorting_foreign"),
            ("foreign_table_field", "tablenames"),
            ("foreign_label", "uid_local"),
            ("foreign_selector", "uid_local"),
        ]
        .into_iter()
        .collect();
        config = php::array_replace_recursive(&config, &references);
        if isset_in(
            &config,
            &[Key::from("foreign_match_fields"), Key::from("fieldname")],
        )
        .is_none()
        {
            set_in(
                &mut config,
                &[Key::from("foreign_match_fields"), Key::from("fieldname")],
                Value::from(name),
            );
        }
        config = configure_allowed_disallowed_file_extensions(config);
    }
    if let Some(Value::Array(override_child_tca)) = get(&config, "overrideChildTca") {
        let prepared =
            configure_allowed_disallowed_in_override_child_tca(override_child_tca.clone());
        config.insert("overrideChildTca", prepared);
    }
    match field_type {
        Some("email") => config.insert("softref", "email[subst]"),
        Some("link") => config.insert("softref", "typolink"),
        _ => {}
    }
    if field_type == Some("select")
        && matches!(get(&config, "renderType"), Some(Value::String(t)) if t == b"selectSingle")
        && php::isset(get(&config, "foreign_table"))
        && !php::isset(get(&config, "relationship"))
    {
        let relationship = if php::isset(get(&config, "MM")) {
            "manyToMany"
        } else {
            "manyToOne"
        };
        config.insert("relationship", relationship);
    }
    let to_one = matches!(get(&config, "relationship"), Some(Value::String(r)) if r == b"oneToOne" || r == b"manyToOne");
    if field_type.is_some_and(|t| ["select", "inline", "group", "folder", "file"].contains(&t))
        && to_one
    {
        config.insert("maxitems", 1);
    }
    column.insert("config", config);
    Ok(column)
}

/// `TcaPreparation::configureCategoryRelations()` for flex forms.
fn configure_category_relations(name: &str, mut column: Array) -> Result<Array, Error> {
    let Some(Value::Array(mut config)) = get(&column, "config").cloned() else {
        return Ok(column);
    };
    if !matches!(get(&config, "type"), Some(Value::String(t)) if t == b"category") {
        return Ok(column);
    }
    if !php::isset(get(&column, "label")) {
        column.insert(
            "label",
            "LLL:EXT:core/Resources/Private/Language/locallang_tca.xlf:sys_category.categories",
        );
    }
    config.insert("foreign_table", "sys_category");
    if !php::isset(get(&config, "size")) {
        config.insert("size", 20);
    }
    if !php::isset(get(&config, "foreign_table_where")) {
        config.insert(
            "foreign_table_where",
            " AND {#sys_category}.{#sys_language_uid} IN (-1, 0)",
        );
    }
    if php::empty(get(&config, "relationship")) {
        config.insert("relationship", "oneToMany");
    }
    let relationship = match get(&config, "relationship") {
        Some(Value::String(relationship)) => relationship.clone(),
        _ => Vec::new(),
    };
    if relationship != b"oneToOne" && relationship != b"oneToMany" {
        return Err(Error::exception(
            "UnexpectedValueException",
            1627640208,
            format!(
                "\"relationship\" must be one of \"oneToOne\" or \"oneToMany\", \"manyToMany\" is not supported as \"relationship\" for field {name} of type \"category\" in flexform."
            ),
        ));
    }
    let maxitems = get(&config, "maxitems").cloned();
    if relationship == b"oneToOne" {
        if maxitems.as_ref().map_or(0, php::int) > 1 {
            return Err(Error::exception(
                "RuntimeException",
                1627335016,
                format!(
                    "{name} of table dummyTable is defined as type category with an oneToOne relationship. Therefore maxitems must be 1. Otherwise, use oneToMany or manyToMany as relationship instead."
                ),
            ));
        }
        config.insert("maxitems", 1);
    } else if !maxitems.as_ref().is_some_and(Value::to_bool) {
        config.insert("maxitems", 99999);
    } else if maxitems.as_ref().map_or(0, php::int) == 1 {
        return Err(Error::exception(
            "RuntimeException",
            1627335017,
            format!(
                "{name} of table dummyTable is defined as type category with a oneToMany relationship. Therefore, maxitems can not be set to 1. Use oneToOne as relationship instead."
            ),
        ));
    }
    if !php::isset(get(&config, "default")) && relationship != b"oneToMany" {
        config.insert("default", 0);
    }
    column.insert("config", config);
    Ok(column)
}

/// `TcaPreparation::configureAllowedDisallowedInOverrideChildTca()`.
fn configure_allowed_disallowed_in_override_child_tca(mut override_child_tca: Array) -> Array {
    for section in ["columns", "types"] {
        let Some(Value::Array(entries)) = get(&override_child_tca, section).cloned() else {
            continue;
        };
        let mut prepared = entries.clone();
        for (key, entry) in entries.iter() {
            if let Value::Array(entry) = entry
                && let Some(Value::Array(config)) = get(entry, "config")
            {
                let mut entry = entry.clone();
                entry.insert(
                    "config",
                    configure_allowed_disallowed_file_extensions(config.clone()),
                );
                prepared.insert(key.clone(), entry);
            }
        }
        override_child_tca.insert(section, prepared);
    }
    override_child_tca
}

/// `TcaPreparation::configureAllowedDisallowedFileExtensions()`.
fn configure_allowed_disallowed_file_extensions(mut config: Array) -> Array {
    for key in ["allowed", "disallowed"] {
        if let Some(extensions) = get(&config, key).filter(|value| value.to_bool()) {
            let prepared = prepare_file_extensions(extensions);
            config.insert(key, prepared);
        }
    }
    config
}

/// `TcaPreparation::prepareFileExtensions()`.
fn prepare_file_extensions(extensions: &Value) -> String {
    let mut list = match extensions {
        Value::Array(items) => items
            .values()
            .map(php::string)
            .collect::<Vec<_>>()
            .join(","),
        other => php::string(other),
    };
    let mut placeholders = Vec::new();
    let mut rest = list.as_str();
    while let Some(position) = rest.find("common-") {
        let candidate = &rest[position..];
        if let Some(kind) = ["image", "text", "media"].into_iter().find(|kind| {
            candidate[7..].starts_with(kind) && candidate[7 + kind.len()..].starts_with("-types")
        }) {
            placeholders.push(kind);
            rest = &candidate[7 + kind.len() + 6..];
        } else {
            rest = &candidate[7..];
        }
    }
    for kind in placeholders {
        let replacement = match kind {
            "image" => IMAGEFILE_EXT,
            "text" => TEXTFILE_EXT,
            _ => MEDIAFILE_EXT,
        };
        list = list.replace(&format!("common-{kind}-types"), replacement);
    }
    php::unique(php::trim_explode(",", &list, true)).join(",")
}

// ---------------------------------------------------------------------------------------------
// FlexFormSchemaFactory::getSchemaForRow() and DataHandler::getFlexFormSheetFieldValues()
// ---------------------------------------------------------------------------------------------

/// A field of a flex form sheet ("sheet/field") from its data structure element, as
/// `FieldTypeFactory::createFieldType()` builds it; `None` for unknown field types.
pub fn sheet_field(name: &str, element: &Array) -> Option<Field> {
    const FIELD_TYPES: [&str; 26] = [
        "category",
        "check",
        "color",
        "country",
        "datetime",
        "email",
        "file",
        "flex",
        "folder",
        "group",
        "imageManipulation",
        "inline",
        "input",
        "json",
        "language",
        "link",
        "none",
        "number",
        "passthrough",
        "password",
        "radio",
        "select",
        "slug",
        "text",
        "user",
        "uuid",
    ];
    let config = php::array_at(element, "config")?;
    let field_type = php::string_at(config, "type");
    if !FIELD_TYPES.contains(&field_type.as_str()) {
        return None;
    }
    let mut rest = element.clone();
    rest.remove(&Key::from("config"));
    Some(Field {
        name: name.to_string(),
        config: php::array_replace_recursive(config, &rest),
    })
}

/// Whether upstream throws an `AbstractInvalidDataStructureException` or an
/// `UndefinedSchemaException`, which `FlexFormSchemaFactory::getSchemaForRow()` turns into no schema.
fn is_invalid_data_structure(error: &Error) -> bool {
    matches!(error, Error::Exception { class, .. }
        if [INVALID_IDENTIFIER, INVALID_DATA_STRUCTURE, INVALID_TCA, INVALID_TCA_SCHEMA, UNDEFINED_SCHEMA].contains(&class.as_str()))
}

fn array_argument_error(function: &str, value: &Value) -> Error {
    Error::exception(
        "TypeError",
        0,
        format!(
            "{function}: Argument #4 ($fieldConfiguration) must be of type array, {} given",
            typo3_php::php::type_name(value)
        ),
    )
}

/// A sheet of a flex form schema with its fields.
type SheetFields = (Key, Vec<Field>);

/// The sheets of `FlexFormSchemaFactory::getSchemaForRow()`: per sheet its fields (section
/// containers are left out, as `FlexSheet::getFields()` does); `None` without data structure.
fn schema_sheets(
    schema: Option<&Schema>,
    files: &dyn FileResolver,
    table: &str,
    field: &str,
    row: &Array,
) -> Result<Option<Vec<SheetFields>>, Error> {
    let data_structure = match resolve_data_structure(schema, files, table, field, row) {
        Ok(Some(data_structure)) => data_structure,
        Ok(None) => return Ok(None),
        Err(error) if is_invalid_data_structure(&error) => return Ok(None),
        Err(error) => return Err(error),
    };
    let create = |name: &str, element: &Value| match element {
        Value::Array(element) => Ok(sheet_field(name, element)),
        Value::Null => Ok(None),
        other => Err(array_argument_error(
            "TYPO3\\CMS\\Core\\Schema\\FlexFormSchemaFactory::createSheetField()",
            other,
        )),
    };
    let mut sheets = Vec::new();
    let Some(Value::Array(sheet_definitions)) = get(&data_structure, "sheets") else {
        return Ok(Some(sheets));
    };
    for (sheet_name, sheet) in sheet_definitions.iter() {
        let mut fields = Vec::new();
        let elements = match sheet {
            Value::Array(sheet) => isset_in(sheet, &[Key::from("ROOT"), Key::from("el")]),
            _ => None,
        };
        if let Some(Value::Array(elements)) = elements {
            for (element_name, element) in elements.iter() {
                let identifier = format!(
                    "{}/{}",
                    php::key_string(sheet_name),
                    php::key_string(element_name)
                );
                let section = match element {
                    Value::Array(element) => {
                        matches!(get(element, "type"), Some(Value::String(t)) if t == b"array")
                            && get(element, "section").is_some_and(Value::to_bool)
                    }
                    _ => false,
                };
                if !section {
                    if let Some(field) = create(&identifier, element)? {
                        fields.push(field);
                    }
                    continue;
                }
                let Value::Array(element) = element else {
                    continue;
                };
                let Some(Value::Array(containers)) = get(element, "el") else {
                    continue;
                };
                for container in containers.values() {
                    let Value::Array(container) = container else {
                        continue;
                    };
                    if !matches!(get(container, "type"), Some(Value::String(t)) if t == b"array") {
                        continue;
                    }
                    if let Some(Value::Array(container_elements)) = get(container, "el") {
                        for (name, element) in container_elements.iter() {
                            create(&php::key_string(name), element)?;
                        }
                    }
                }
            }
        }
        sheets.push((sheet_name.clone(), fields));
    }
    Ok(Some(sheets))
}

/// `DataHandler::getFlexFormSheetFieldValues()`: the fields of all sheets ("sheet/field") with
/// their value in the flex form XML or array (`vDEF` of the default language, null if missing).
/// Nothing is returned if the data structure cannot be resolved for the row.
pub fn sheet_field_values(
    ctx: &Ctx<'_>,
    table: &str,
    field: &str,
    _field_config: &Array,
    row: &Array,
    flex_value: &Value,
) -> Result<Vec<(Field, Value)>, Error> {
    sheet_values(
        ctx.db.schema(table).map(|schema| &**schema),
        ctx.env.files,
        table,
        field,
        row,
        flex_value,
    )
}

/// [`sheet_field_values()`] with the schema of the table and the file resolver.
fn sheet_values(
    schema: Option<&Schema>,
    files: &dyn FileResolver,
    table: &str,
    field: &str,
    row: &Array,
    flex_value: &Value,
) -> Result<Vec<(Field, Value)>, Error> {
    let Some(sheets) = schema_sheets(schema, files, table, field, row)? else {
        return Ok(Vec::new());
    };
    let flex_form = match flex_value {
        Value::Array(array) => array.clone(),
        other => xml2array_checked(&php::bytes(other))?.unwrap_or_default(),
    };
    let mut values = Vec::new();
    for (sheet_name, fields) in sheets {
        let prefix_length = php::key_string(&sheet_name).len() + 1;
        for sheet_field in fields {
            let field_name = sheet_field
                .name
                .get(prefix_length..)
                .unwrap_or_default()
                .to_string();
            let value = isset_in(
                &flex_form,
                &[
                    Key::from("data"),
                    sheet_name.clone(),
                    Key::from("lDEF"),
                    Key::from(field_name.as_str()),
                    Key::from("vDEF"),
                ],
            )
            .cloned()
            .unwrap_or(Value::Null);
            values.push((sheet_field, value));
        }
    }
    Ok(values)
}

// ---------------------------------------------------------------------------------------------
// ReferenceIndex::getRelationsFromFlexData()
// ---------------------------------------------------------------------------------------------

/// Relations of a flex field for the reference index: the database relations by structure
/// path and the soft references by structure path and parser key.
pub type FlexRelations = (Vec<(String, Vec<Item>)>, SoftReferences);

/// Soft references by structure path, then by parser key, with the elements by id.
pub type SoftReferences = Vec<(String, Vec<(String, Vec<(String, Element)>)>)>;

/// `ReferenceIndex::getRelationsFromFlexData()`.
pub fn reference_index_relations(
    ctx: &Ctx<'_>,
    table: &str,
    field: &str,
    record: &Array,
    workspace: i64,
) -> Result<FlexRelations, Error> {
    let mut relations: FlexRelations = (Vec::new(), Vec::new());
    let xml = get(record, field).map(php::bytes).unwrap_or_default();
    let Ok(value_array) = xml2array_checked(&xml)? else {
        return Ok(relations);
    };
    let schema = ctx.db.schema(table).map(|schema| &**schema);
    let Some(data_structure) = resolve_data_structure(schema, ctx.env.files, table, field, record)?
    else {
        return Ok(relations);
    };
    let Some(Value::Array(sheets)) = get(&data_structure, "sheets") else {
        return Ok(relations);
    };
    let uid = php::int_at(record, "uid");
    let source = Source { table, field, uid };
    for (sheet_key, sheet) in sheets.iter() {
        let elements = match sheet {
            Value::Array(sheet) => isset_in(sheet, &[Key::from("ROOT"), Key::from("el")]),
            _ => None,
        };
        let Some(Value::Array(elements)) = elements else {
            continue;
        };
        let sheet_name = php::key_string(sheet_key);
        for (element_key, element) in elements.iter() {
            let element_name = php::key_string(element_key);
            let element = match element {
                Value::Array(element) => element.clone(),
                _ => Array::new(),
            };
            let value_path = [
                Key::from("data"),
                sheet_key.clone(),
                Key::from("lDEF"),
                element_key.clone(),
            ];
            if matches!(get(&element, "type"), Some(Value::String(t)) if t == b"array") {
                let Some(Value::Array(containers)) = get(&element, "el") else {
                    continue;
                };
                let mut path = value_path.to_vec();
                path.push(Key::from("el"));
                let Some(Value::Array(value_sections)) = isset_in(&value_array, &path) else {
                    continue;
                };
                for (section_key, section_containers) in value_sections.iter() {
                    let Value::Array(section_containers) = section_containers else {
                        continue;
                    };
                    for (container_type, container_values) in section_containers.iter() {
                        let Some(Value::Array(container_elements)) =
                            isset_in(containers, &[container_type.clone(), Key::from("el")])
                        else {
                            continue;
                        };
                        for (container_element, container_element_config) in
                            container_elements.iter()
                        {
                            let Value::Array(container_values) = container_values else {
                                continue;
                            };
                            let Some(field_value) = isset_in(
                                container_values,
                                &[
                                    Key::from("el"),
                                    container_element.clone(),
                                    Key::from("vDEF"),
                                ],
                            ) else {
                                continue;
                            };
                            let structure_path = format!(
                                "{sheet_name}/lDEF/{element_name}/el/{}/{}/el/{}/vDEF/",
                                php::key_string(section_key),
                                php::key_string(container_type),
                                php::key_string(container_element)
                            );
                            let config = match container_element_config {
                                Value::Array(config) => {
                                    php::array_at(config, "config").cloned().unwrap_or_default()
                                }
                                _ => Array::new(),
                            };
                            soft_references(
                                ctx,
                                &mut relations.1,
                                &source,
                                field_value,
                                &config,
                                structure_path,
                            )?;
                        }
                    }
                }
            } else {
                let mut path = value_path.to_vec();
                path.push(Key::from("vDEF"));
                let Some(field_value) = isset_in(&value_array, &path) else {
                    continue;
                };
                let structure_path = format!("{sheet_name}/lDEF/{element_name}/vDEF/");
                let config = match get(&element, "config") {
                    Some(Value::Array(config)) => config.clone(),
                    None | Some(Value::Null) => Array::new(),
                    Some(other) => {
                        return Err(Error::exception(
                            "TypeError",
                            0,
                            format!(
                                "TYPO3\\CMS\\Core\\Database\\ReferenceIndex::getRelationsFromRelationField(): Argument #3 ($conf) must be of type array, {} given",
                                typo3_php::php::type_name(other)
                            ),
                        ));
                    }
                };
                let items = crate::refindex::relations_from_relation_field(
                    ctx,
                    table,
                    field_value,
                    &config,
                    uid,
                    workspace,
                )?;
                if !items.is_empty() {
                    relations.0.push((structure_path.clone(), items));
                }
                soft_references(
                    ctx,
                    &mut relations.1,
                    &source,
                    field_value,
                    &config,
                    structure_path,
                )?;
            }
        }
    }
    Ok(relations)
}

/// The record whose flex field is indexed.
struct Source<'a> {
    table: &'a str,
    field: &'a str,
    uid: i64,
}

/// The soft reference part of `getRelationsFromFlexData()` for one value.
fn soft_references(
    ctx: &Ctx<'_>,
    softrefs: &mut SoftReferences,
    source: &Source<'_>,
    value: &Value,
    config: &Array,
    structure_path: String,
) -> Result<(), Error> {
    let parser_list = get(config, "softref").map(php::string).unwrap_or_default();
    if matches!(value, Value::String(s) if s.is_empty()) || parser_list.is_empty() {
        return Ok(());
    }
    let content = php::string(value);
    let mut matched: Vec<(String, Vec<(String, Element)>)> = Vec::new();
    for (key, parameters) in crate::softref::parsers(&parser_list) {
        if let Some(parsed) = crate::softref::parse_with_parameters(
            ctx,
            &key,
            &parameters,
            source.table,
            source.field,
            source.uid,
            &content,
            &structure_path,
        )? {
            match matched.iter_mut().find(|(existing, _)| *existing == key) {
                Some(entry) => entry.1 = parsed.elements,
                None => matched.push((key, parsed.elements)),
            }
        }
    }
    if !matched.is_empty() {
        softrefs.push((structure_path, matched));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    /// The data structure of `tx_test_refindex_softref.flex_1` (test extension
    /// `test_refindex_softref`) without the indentation.
    const SOFTREF_DS: &str = "<T3DataStructure><sheets><sheet_1><ROOT><el><text_1><label>text_1</label><config><type>text</type><softref>email[subst]</softref></config></text_1><email_1><label>email_1</label><config><type>email</type></config></email_1><link_1><label>link_1</label><config><type>link</type></config></link_1></el></ROOT></sheet_1><section_1><ROOT><sheetTitle>section_1</sheetTitle><type>array</type><el><section_1><title>section_1</title><type>array</type><section>1</section><el><container_1><type>array</type><title>container_1</title><el><input_1><label>text_1</label><config><type>text</type><softref>email[subst]</softref></config></input_1><email_1><label>email_1</label><config><type>email</type></config></email_1><link_1><label>link_1</label><config><type>link</type></config></link_1></el></container_1><container_2><type>array</type><title>container_2</title><el><input_1><label>text_2</label><config><type>text</type><softref>email[subst]</softref></config></input_1></el></container_2></el></section_1></el></ROOT></section_1></sheets></T3DataStructure>";

    /// Resolves the files of the test extension `test_irre_foreignfield` in the repository.
    struct TestExtensionFiles;

    impl FileResolver for TestExtensionFiles {
        fn resolve(&self, path: &str) -> Option<PathBuf> {
            let file = path.strip_prefix("EXT:test_irre_foreignfield/")?;
            Some(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../typo3/sysext/core/Tests/Functional/Fixtures/Extensions/test_irre_foreignfield")
                    .join(file),
            )
        }
    }

    fn serialized(value: &Value) -> String {
        String::from_utf8_lossy(&typo3_php::serialize::serialize(value)).into_owned()
    }

    fn process(xml: &str) -> Value {
        xml2array_process(xml.as_bytes(), b"", false).expect("no exception")
    }

    fn exception(result: Result<Value, Error>) -> (String, i64, String) {
        match result {
            Err(Error::Exception {
                class,
                code,
                message,
            }) => (class, code, message),
            other => panic!("expected an exception, got {other:?}"),
        }
    }

    /// `schema` of a table `tx_test` with the given TCA.
    fn schema_factory(table: serde_json::Value) -> crate::schema::SchemaFactory {
        let mut tables = serde_json::Map::new();
        tables.insert("tx_test".into(), table);
        crate::schema::SchemaFactory::new(&typo3_core::Tca::new(tables))
    }

    fn flex_table(ds: &str) -> serde_json::Value {
        serde_json::json!({
            "ctrl": {"title": "test"},
            "columns": {"flex": {"config": {"type": "flex", "ds": ds}}},
            "types": {"0": {"showitem": "flex"}},
        })
    }

    fn row(pairs: &[(&str, &str)]) -> Array {
        pairs.iter().map(|(key, value)| (*key, *value)).collect()
    }

    #[test]
    fn xml2array_handles_whitespaces() {
        let headers = [
            r#"<?xml version="1.0" encoding="utf-8" standalone="yes"?>"#,
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
            r#"<?xml version="1.0" standalone="yes"?>"#,
            r#"<?xml version="1.0" encoding="iso-8859-1" standalone="yes"?>"#,
            r#"<?xml version="1.0" encoding="ISO-8859-1" standalone="yes"?>"#,
        ];
        let body = "<T3FlexForms>
                        <data>
                            <field index=\"settings.persistenceIdentifier\">
                                <value index=\"vDEF\">egon</value>
                            </field>
                        </data>
                    </T3FlexForms>";
        let expected = r#"a:1:{s:4:"data";a:1:{s:30:"settings.persistenceIdentifier";a:1:{s:4:"vDEF";s:4:"egon";}}}"#;
        for header in headers {
            for (before, after) in [("", ""), ("\r ", ""), ("", "\r "), ("\r ", "\r ")] {
                let input = format!("{before}{header}{body}{after}");
                assert_eq!(serialized(&process(&input)), expected, "{input}");
            }
        }
    }

    #[test]
    fn xml2array_strips_the_namespace_prefix() {
        let inputs = [
            "<?xml version=\"1.0\" encoding=\"utf-8\" standalone=\"yes\"?>
                <T3:T3FlexForms>
                    <data>
                        <field index=\"settings.persistenceIdentifier\">
                            <value index=\"vDEF\">egon</value>
                        </field>
                    </data>
                </T3:T3FlexForms>",
            "<?xml version=\"1.0\" encoding=\"utf-8\" standalone=\"yes\"?>
                <T3FlexForms>
                    <data>
                        <T3:field index=\"settings.persistenceIdentifier\">
                            <value index=\"vDEF\">egon</value>
                        </T3:field>
                    </data>
                </T3FlexForms>",
        ];
        let expected = r#"a:1:{s:4:"data";a:1:{s:30:"settings.persistenceIdentifier";a:1:{s:4:"vDEF";s:4:"egon";}}}"#;
        for input in inputs {
            let result = xml2array_process(input.as_bytes(), b"T3:", false).unwrap();
            assert_eq!(serialized(&result), expected);
        }
        let without_prefix = process("<T3:r><T3:a>1</T3:a></T3:r>");
        assert_eq!(serialized(&without_prefix), r#"a:1:{s:4:"T3:a";s:1:"1";}"#);
    }

    #[test]
    fn xml2array_reports_the_document_tag() {
        let input = "<?xml version=\"1.0\" encoding=\"utf-8\" standalone=\"yes\"?>
                <T3:T3FlexForms>
                    <data>
                        <field index=\"settings.persistenceIdentifier\">
                            <value index=\"vDEF\">egon</value>
                        </field>
                    </data>
                </T3:T3FlexForms>";
        let result = xml2array_process(input.as_bytes(), b"", true).unwrap();
        assert_eq!(
            serialized(&result),
            r#"a:2:{s:4:"data";a:1:{s:30:"settings.persistenceIdentifier";a:1:{s:4:"vDEF";s:4:"egon";}}s:13:"_DOCUMENT_TAG";s:14:"T3:T3FlexForms";}"#
        );
    }

    #[test]
    fn xml2array_handles_big_content() {
        for size in [1024 * 1024, 5 * 1024 * 1024] {
            let value = "1".repeat(size);
            let input = format!(
                "<?xml version=\"1.0\" encoding=\"utf-8\" standalone=\"yes\"?><T3:T3FlexForms><data><field index=\"x\"><value index=\"vDEF\">{value}</value></field></data></T3:T3FlexForms>"
            );
            let Value::Array(result) = process(&input) else {
                panic!("array expected");
            };
            assert_eq!(
                php::path(&result, &["data", "x", "vDEF"]).map(php::string),
                Some(value)
            );
        }
        let too_big = format!("<r><v>{}</v></r>", "1".repeat(10 * 1024 * 1024));
        assert_eq!(serialized(&process(&too_big)), r#"s:15:"Line 1: Unknown";"#);
    }

    #[test]
    fn xml2array_casts_typed_values() {
        let cases = [
            ("", "foo bar", r#"s:7:"foo bar";"#),
            ("", "123", r#"s:3:"123";"#),
            (" type=\"integer\"", "123", "i:123;"),
            (" type=\"integer\"", "1.23", "i:1;"),
            (" type=\"double\"", "123", "d:123;"),
            (" type=\"double\"", "1.23", "d:1.23;"),
            (" type=\"boolean\"", "0", "b:0;"),
            (" type=\"boolean\"", "1", "b:1;"),
            (" type=\"boolean\"", "false", "b:1;"),
            (" type=\"NULL\"", "foo bar", "N;"),
            (" type=\"array\"", "", "a:0:{}"),
            (" base64=\"1\"", "\nYWJj\r\n", r#"s:3:"abc";"#),
        ];
        for (attributes, content, expected) in cases {
            let input = format!(
                "<?xml version=\"1.0\" encoding=\"utf-8\" standalone=\"yes\"?><T3FlexForms><field index=\"index\"><value index=\"vDEF\"{attributes}>{content}</value></field></T3FlexForms>"
            );
            let Value::Array(result) = process(&input) else {
                panic!("array expected");
            };
            assert_eq!(
                serialized(php::path(&result, &["index", "vDEF"]).unwrap()),
                expected,
                "{input}"
            );
        }
    }

    #[test]
    fn xml2array_keeps_the_quirks_of_upstream() {
        let cases = [
            // The open tag of a repeated name keeps its position, the closing one fills the last key.
            (
                "<r><x>1</x><y/><x><b/></x></r>",
                r#"a:2:{s:1:"x";a:0:{}s:1:"y";a:1:{s:1:"b";s:0:"";}}"#,
            ),
            (
                "<r><n5>a</n5><n>b</n><v index=\"\">c</v><v index=\"7\">d</v></r>",
                r#"a:4:{i:5;s:1:"a";s:1:"n";s:1:"b";s:1:"v";s:1:"c";i:7;s:1:"d";}"#,
            ),
            (
                "<a>x &amp; y &lt; &#65;&#x42; &quot;</a>",
                r#"s:12:"x & y < AB "";"#,
            ),
            ("<a><![CDATA[<b>]]> t</a>", r#"s:5:"<b> t";"#),
            ("<a>x<!-- c -->y</a>", r#"s:2:"xy";"#),
            ("<a>\r\nb\rc</a>", "s:4:\"\nb\nc\";"),
            ("<r><a></a></r><!---->", r#"a:1:{s:1:"a";s:0:"";}"#),
            ("<?xml version=\"1.1\"?><r/>", r#"s:0:"";"#),
            (
                "<!DOCTYPE r PUBLIC \"-//x//y\" \"z.dtd\"><r/>",
                r#"s:0:"";"#,
            ),
        ];
        for (input, expected) in cases {
            assert_eq!(serialized(&process(input)), expected, "{input}");
        }
    }

    #[test]
    fn xml2array_converts_declared_encodings() {
        let cases: [(&str, &[u8]); 3] = [
            (
                "<?xml version=\"1.0\" encoding=\"iso-8859-1\"?><r>ä€</r>",
                "ä€".as_bytes(),
            ),
            (
                "<?xml version=\"1.0\" encoding='iso-8859-1'?><r>ä</r>",
                "Ã¤".as_bytes(),
            ),
            (
                "\u{feff}<?xml version=\"1.0\" encoding=\"iso-8859-1\"?><r>ä</r>",
                "ä".as_bytes(),
            ),
        ];
        for (input, expected) in cases {
            assert!(
                matches!(process(input), Value::String(s) if s == expected),
                "{input}"
            );
        }
    }

    #[test]
    fn xml2array_returns_the_errors_of_libxml2() {
        let cases = [
            ("", "Line 1: Not well-formed (invalid token)"),
            (
                "<?xml version=\"1.0\" encoding=\"utf-8\" standalone=\"yes\"?>",
                "Line 1: Not well-formed (invalid token)",
            ),
            ("text<a/>", "Line 1: Not well-formed (invalid token)"),
            ("<a><b></a>", "Line 1: Mismatched tag"),
            ("<r>\n\n</x>\n", "Line 3: Mismatched tag"),
            ("<a>", "Line 1: Tag not finished"),
            ("<r><![CDATA[abc", "Line 1: Tag not finished"),
            ("<a></a><b/>", "Line 1: Invalid document end"),
            (
                "<r\n\na\n=\n'1'\n\n>\n</r>\n\n<x",
                "Line 10: Invalid document end",
            ),
            ("<r>\r\r\n\r</r>\r\n<x", "Line 3: Invalid document end"),
            ("<a x=\"<\"/>", "Line 1: < in attribute"),
            ("<a b=\"1\" b=\"2\"/>", "Line 1: Attribute redefined"),
            ("<a b c=\"1\"/>", "Line 1: Space required"),
            ("<a b=1/>", "Line 1: > required"),
            ("<1a/>", "Line 1: XML_ERR_NAME_REQUIRED"),
            (
                "<a>]]></a>",
                "Line 1: Sequence ']]>' not allowed in content",
            ),
            ("<a>&#0;</a>", "Line 1: Invalid character"),
            ("<r>&#12a;</r>", "Line 1: Invalid character"),
            ("<r>\u{1}</r>", "Line 1: Invalid character"),
            ("<r>&amp</r>", "Line 1: EntityRef: expecting ';'"),
            ("<a>&foo;</a>", "Line 1: Undeclared entity error"),
            (
                "<!DOCTYPE r SYSTEM \"x.dtd\"><r>&foo;</r>",
                "Line 1: Undeclared entity warning",
            ),
            (
                "<!DOCTYPE r SYSTEM><r/>",
                "Line 1: SYSTEM or PUBLIC, the URI is missing",
            ),
            ("<r><![CDATA[\u{1}]]></r>", "Line 1: Invalid encoding"),
            (
                "<r><!-- a -- b --></r>",
                "Line 1: Comment must not contain '--' (double-hyphen)",
            ),
            ("<r><!-- abc", "Line 1: Comment not finished"),
            ("<r><?pi abc", "Line 1: Processing Instruction not finished"),
            ("<?xml?><r/>", "Line 1: Reserved XML Name"),
            ("<?a:b x?><r/>", "Line 1: Unknown"),
            ("<?xml version=\"2.0\"?><r/>", "Line 1: Unknown"),
            (
                "<?xml version=\"1.0\" encoding=\"utf-8\" standalone=\"maybe\"?><r/>",
                "Line 1: XML declaration not finished",
            ),
            (
                "<?xml version=\"1.0\" encoding='foo'?><r/>",
                "Line 1: Unsupported encoding",
            ),
            (
                "<?xml version=\"1.0\" encoding=\"US-ASCII\"?><r>ä</r>",
                "Line 1: Tag not finished",
            ),
            (
                "<?xml version=\"1.0\" encoding=\"US-ASCII\"?><r/>\nä",
                "Line 2: Invalid character",
            ),
        ];
        for (input, expected) in cases {
            assert_eq!(xml2array(input).err().as_deref(), Some(expected), "{input}");
        }
    }

    #[test]
    fn xml2array_throws_where_upstream_throws() {
        let (class, _, message) =
            exception(xml2array_process(b"<a type=\"integer\">5</a>", b"", false));
        assert_eq!(class, "TypeError");
        assert_eq!(
            message,
            "TYPO3\\CMS\\Core\\Utility\\GeneralUtility::xml2arrayProcess(): Return value must be of type array|string, int returned"
        );
        let (class, _, _) = exception(xml2array_process(
            b"<?xml version=\"1.0\" encoding=\"utf8\"?><r/>",
            b"",
            false,
        ));
        assert_eq!(class, "ValueError");
        let (_, _, message) = exception(xml2array_process(b"<r><v base64=\"1\"/></r>", b"", false));
        assert_eq!(
            message,
            "base64_decode(): Argument #1 ($string) must be of type string, null given"
        );
        let deep = format!("{}v{}", "<a>".repeat(256), "</a>".repeat(256));
        let (_, _, message) = exception(xml2array_process(deep.as_bytes(), b"", false));
        assert_eq!(
            message,
            "end(): Argument #1 ($array) must be of type array, null given"
        );
    }

    #[test]
    fn array2xml_converts_empty_arrays_to_element_without_content() {
        let input: Array = [("el", Array::new())].into_iter().collect();
        assert_eq!(
            array2xml(&input, "", "phparray", 0, &Array::new()),
            "<phparray>\n\t<el type=\"array\"></el>\n</phparray>"
        );
    }

    #[test]
    fn flex_array_to_xml_writes_the_tags_of_flex_forms() {
        let container = |value: &str| -> Value {
            let input: Array = [("vDEF", value)].into_iter().collect();
            let elements: Array = [("input_1", input)].into_iter().collect();
            let container: Array = [("el", elements)].into_iter().collect();
            Value::Array([("container_1", container)].into_iter().collect())
        };
        let mut second = match container("") {
            Value::Array(second) => second,
            _ => unreachable!(),
        };
        second.insert("_TOGGLE", 0);
        let mut sections = Array::new();
        sections.insert(1, container("one"));
        sections.insert(7, second);
        let field =
            |value: Value| -> Value { Value::Array([("vDEF", value)].into_iter().collect()) };
        let mut fields = Array::new();
        fields.insert("settings.title", field(Value::from("Hello & <world>")));
        fields.insert("settings.count", field(Value::Int(3)));
        fields.insert("settings.flag", field(Value::Bool(true)));
        fields.insert("binary", field(Value::from("a\u{1}b")));
        fields.insert(
            "section_1",
            [("el", sections)].into_iter().collect::<Array>(),
        );
        fields.insert("empty", field(Value::Array(Array::new())));
        let mut value = Array::new();
        let sheet: Array = [("lDEF", fields)].into_iter().collect();
        value.insert("data", [("sDEF", sheet)].into_iter().collect::<Array>());
        value.insert(
            "meta",
            [("currentLangId", 0)].into_iter().collect::<Array>(),
        );
        let expected = r#"<?xml version="1.0" encoding="utf-8" standalone="yes" ?>
<T3FlexForms>
    <data>
        <sheet index="sDEF">
            <language index="lDEF">
                <field index="settings.title">
                    <value index="vDEF">Hello &amp; &lt;world&gt;</value>
                </field>
                <field index="settings.count">
                    <value index="vDEF">3</value>
                </field>
                <field index="settings.flag">
                    <value index="vDEF">1</value>
                </field>
                <field index="binary">
                    <value index="vDEF" base64="1">
YQFi
</value>
                </field>
                <field index="section_1">
                    <el index="el">
                        <section index="1">
                            <itemType index="container_1">
                                <el>
                                    <field index="input_1">
                                        <value index="vDEF">one</value>
                                    </field>
                                </el>
                            </itemType>
                        </section>
                        <section index="7">
                            <itemType index="container_1">
                                <el>
                                    <field index="input_1">
                                        <value index="vDEF"></value>
                                    </field>
                                </el>
                            </itemType>
                            <itemType index="_TOGGLE">0</itemType>
                        </section>
                    </el>
                </field>
                <field index="empty">
                    <value index="vDEF"></value>
                </field>
            </language>
        </sheet>
    </data>
    <meta>
        <currentLangId>0</currentLangId>
    </meta>
</T3FlexForms>"#
            .replace("YQFi\n", "YQFi\r\n");
        let xml = flex_array_to_xml(&value);
        assert_eq!(xml, expected);
        assert_eq!(
            serialized(&Value::Array(xml2array(&xml).unwrap())),
            r#"a:2:{s:4:"data";a:1:{s:4:"sDEF";a:1:{s:4:"lDEF";a:6:{s:14:"settings.title";a:1:{s:4:"vDEF";s:15:"Hello & <world>";}s:14:"settings.count";a:1:{s:4:"vDEF";s:1:"3";}s:13:"settings.flag";a:1:{s:4:"vDEF";s:1:"1";}s:6:"binary";a:1:{s:4:"vDEF";s:3:"ab";}s:9:"section_1";a:1:{s:2:"el";a:2:{i:1;a:1:{s:11:"container_1";a:1:{s:2:"el";a:1:{s:7:"input_1";a:1:{s:4:"vDEF";s:3:"one";}}}}i:7;a:2:{s:11:"container_1";a:1:{s:2:"el";a:1:{s:7:"input_1";a:1:{s:4:"vDEF";s:0:"";}}}s:7:"_TOGGLE";s:1:"0";}}}s:5:"empty";a:1:{s:4:"vDEF";s:0:"";}}}}s:4:"meta";a:1:{s:13:"currentLangId";s:1:"0";}}"#
                .replace("s:3:\"ab\"", "s:3:\"a\u{1}b\"")
        );
    }

    #[test]
    fn data_structure_of_a_file_is_prepared_like_upstream() {
        let schemata = schema_factory(flex_table(
            "FILE:EXT:test_irre_foreignfield/Configuration/FlexForms/tt_content_flexform.xml",
        ));
        let data_structure = resolve_data_structure(
            schemata.get("tx_test").map(|s| &**s),
            &TestExtensionFiles,
            "tx_test",
            "flex",
            &Array::new(),
        )
        .unwrap()
        .unwrap();
        let label = "\n                            LLL:EXT:test_irre_foreignfield/Resources/Private/Language/locallang_db.xlf:tt_content.tx_testirreforeignfield_flexform.hotels\n                        ";
        let expected = format!(
            "a:1:{{s:6:\"sheets\";a:1:{{s:4:\"sDEF\";a:1:{{s:4:\"ROOT\";a:2:{{s:4:\"type\";s:5:\"array\";s:2:\"el\";a:2:{{s:6:\"hotels\";a:2:{{s:5:\"label\";s:179:\"{label}\";s:6:\"config\";a:7:{{s:4:\"type\";s:6:\"inline\";s:13:\"foreign_table\";s:29:\"tx_testirreforeignfield_hotel\";s:13:\"foreign_field\";s:8:\"parentid\";s:19:\"foreign_table_field\";s:11:\"parenttable\";s:20:\"foreign_match_fields\";a:1:{{s:16:\"parentidentifier\";s:15:\"flexform.hotels\";}}s:8:\"maxitems\";s:2:\"10\";s:10:\"appearance\";a:3:{{s:23:\"showSynchronizationLink\";s:1:\"1\";s:23:\"showAllLocalizationLink\";s:1:\"1\";s:31:\"showPossibleLocalizationRecords\";s:1:\"1\";}}}}}}s:5:\"files\";a:2:{{s:5:\"label\";s:5:\"Files\";s:6:\"config\";a:10:{{s:4:\"type\";s:4:\"file\";s:8:\"maxitems\";s:2:\"10\";s:10:\"appearance\";a:3:{{s:23:\"showSynchronizationLink\";s:1:\"1\";s:23:\"showAllLocalizationLink\";s:1:\"1\";s:31:\"showPossibleLocalizationRecords\";s:1:\"1\";}}s:13:\"foreign_table\";s:18:\"sys_file_reference\";s:13:\"foreign_field\";s:11:\"uid_foreign\";s:14:\"foreign_sortby\";s:15:\"sorting_foreign\";s:19:\"foreign_table_field\";s:10:\"tablenames\";s:13:\"foreign_label\";s:9:\"uid_local\";s:16:\"foreign_selector\";s:9:\"uid_local\";s:20:\"foreign_match_fields\";a:1:{{s:9:\"fieldname\";s:5:\"files\";}}}}}}}}}}}}}}}}"
        );
        assert_eq!(serialized(&Value::Array(data_structure)), expected);

        let missing = schema_factory(flex_table("FILE:EXT:test_irre_foreignfield/missing.xml"));
        let result = resolve_data_structure(
            missing.get("tx_test").map(|s| &**s),
            &TestExtensionFiles,
            "tx_test",
            "flex",
            &Array::new(),
        );
        assert!(matches!(result, Ok(None)));
    }

    #[test]
    fn data_structure_gets_soft_references_and_a_default_sheet() {
        let schemata = schema_factory(flex_table(SOFTREF_DS));
        let data_structure = resolve_data_structure(
            schemata.get("tx_test").map(|s| &**s),
            &NoFilesResolver,
            "tx_test",
            "flex",
            &Array::new(),
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            serialized(&Value::Array(data_structure)),
            r#"a:1:{s:6:"sheets";a:2:{s:7:"sheet_1";a:1:{s:4:"ROOT";a:1:{s:2:"el";a:3:{s:6:"text_1";a:2:{s:5:"label";s:6:"text_1";s:6:"config";a:2:{s:4:"type";s:4:"text";s:7:"softref";s:12:"email[subst]";}}s:7:"email_1";a:2:{s:5:"label";s:7:"email_1";s:6:"config";a:2:{s:4:"type";s:5:"email";s:7:"softref";s:12:"email[subst]";}}s:6:"link_1";a:2:{s:5:"label";s:6:"link_1";s:6:"config";a:2:{s:4:"type";s:4:"link";s:7:"softref";s:8:"typolink";}}}}}s:9:"section_1";a:1:{s:4:"ROOT";a:3:{s:10:"sheetTitle";s:9:"section_1";s:4:"type";s:5:"array";s:2:"el";a:1:{s:9:"section_1";a:4:{s:5:"title";s:9:"section_1";s:4:"type";s:5:"array";s:7:"section";s:1:"1";s:2:"el";a:2:{s:11:"container_1";a:3:{s:4:"type";s:5:"array";s:5:"title";s:11:"container_1";s:2:"el";a:3:{s:7:"input_1";a:2:{s:5:"label";s:6:"text_1";s:6:"config";a:2:{s:4:"type";s:4:"text";s:7:"softref";s:12:"email[subst]";}}s:7:"email_1";a:2:{s:5:"label";s:7:"email_1";s:6:"config";a:2:{s:4:"type";s:5:"email";s:7:"softref";s:12:"email[subst]";}}s:6:"link_1";a:2:{s:5:"label";s:6:"link_1";s:6:"config";a:2:{s:4:"type";s:4:"link";s:7:"softref";s:8:"typolink";}}}}s:11:"container_2";a:3:{s:4:"type";s:5:"array";s:5:"title";s:11:"container_2";s:2:"el";a:1:{s:7:"input_1";a:2:{s:5:"label";s:6:"text_2";s:6:"config";a:2:{s:4:"type";s:4:"text";s:7:"softref";s:12:"email[subst]";}}}}}}}}}}}"#
        );

        let root_only = schema_factory(flex_table(
            "<T3DataStructure><ROOT><type>array</type><el><a><label>A</label></a></el></ROOT></T3DataStructure>",
        ));
        let data_structure = resolve_data_structure(
            root_only.get("tx_test").map(|s| &**s),
            &NoFilesResolver,
            "tx_test",
            "flex",
            &Array::new(),
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            serialized(&Value::Array(data_structure)),
            r#"a:1:{s:6:"sheets";a:1:{s:4:"sDEF";a:1:{s:4:"ROOT";a:2:{s:4:"type";s:5:"array";s:2:"el";a:1:{s:1:"a";a:2:{s:5:"label";s:1:"A";s:6:"config";a:1:{s:4:"type";s:4:"none";}}}}}}}"#
        );
    }

    #[test]
    fn data_structure_follows_the_record_type() {
        let schemata = schema_factory(serde_json::json!({
            "ctrl": {"title": "test", "type": "rtype"},
            "columns": {
                "rtype": {"config": {"type": "select", "renderType": "selectSingle", "items": [{"label": "a", "value": "a"}]}},
                "flex": {"config": {"type": "flex", "ds": "<T3DataStructure><ROOT><el><base><config><type>input</type></config></base></el></ROOT></T3DataStructure>"}},
            },
            "types": {
                "a": {"showitem": "rtype,--palette--;;p", "columnsOverrides": {"flex": {"config": {"ds": "<T3DataStructure><ROOT><el><typed><config><type>input</type></config></typed></el></ROOT></T3DataStructure>"}}}},
                "b": {"showitem": "rtype"},
                "c": {"showitem": "rtype,flex", "columnsOverrides": {"flex": {"config": {"ds": ""}}}},
            },
            "palettes": {"p": {"showitem": "flex"}},
        }));
        let schema = schemata.get("tx_test").map(|s| &**s);
        let element_names = |record_type: &str| {
            let data_structure = resolve_data_structure(
                schema,
                &NoFilesResolver,
                "tx_test",
                "flex",
                &row(&[("rtype", record_type)]),
            )
            .unwrap()
            .unwrap();
            php::array_path(&data_structure, &["sheets", "sDEF", "ROOT", "el"])
                .unwrap()
                .iter()
                .map(|(key, _)| php::key_string(key))
                .collect::<Vec<_>>()
        };
        assert_eq!(element_names("a"), ["typed"]);
        assert_eq!(element_names("b"), ["base"]);
        assert_eq!(element_names(""), ["base"]);
        let error = resolve_data_structure(
            schema,
            &NoFilesResolver,
            "tx_test",
            "flex",
            &row(&[("rtype", "c")]),
        )
        .unwrap_err();
        assert_eq!(error.code(), 1751796940);
        assert!(is_invalid_data_structure(&error));
    }

    #[test]
    fn data_structure_rejects_invalid_sections() {
        let cases = [
            (
                "<a><type>array</type></a>",
                INVALID_DATA_STRUCTURE,
                1440685208,
            ),
            (
                "<a><type>array</type><section>1</section><el><c><type>array</type><el><x><config><type>inline</type></config></x></el></c></el></a>",
                INVALID_DATA_STRUCTURE,
                1458745468,
            ),
            (
                "<a><type>array</type><section>1</section><el><c><type>array</type><el><x><type>array</type><section>1</section></x></el></c></el></a>",
                INVALID_DATA_STRUCTURE,
                1458745712,
            ),
            (
                "<a><config><label>no type</label></config></a>",
                "UnexpectedValueException",
                1482394401,
            ),
            (
                "<a><config><type>category</type><relationship>manyToMany</relationship></config></a>",
                "UnexpectedValueException",
                1627640208,
            ),
        ];
        for (element, class, code) in cases {
            let ds = format!(
                "<T3DataStructure><sheets><s><ROOT><el>{element}</el></ROOT></s></sheets></T3DataStructure>"
            );
            let schemata = schema_factory(flex_table(&ds));
            let result = resolve_data_structure(
                schemata.get("tx_test").map(|s| &**s),
                &NoFilesResolver,
                "tx_test",
                "flex",
                &Array::new(),
            );
            match result {
                Err(Error::Exception {
                    class: actual,
                    code: actual_code,
                    ..
                }) => {
                    assert_eq!((actual.as_str(), actual_code), (class, code), "{element}");
                }
                other => panic!("{element}: {other:?}"),
            }
        }
        let both = schema_factory(flex_table(
            "<T3DataStructure><ROOT><el/></ROOT><sheets/></T3DataStructure>",
        ));
        let error = resolve_data_structure(
            both.get("tx_test").map(|s| &**s),
            &NoFilesResolver,
            "tx_test",
            "flex",
            &Array::new(),
        )
        .unwrap_err();
        assert_eq!(error.code(), 1440676540);
        let invalid = schema_factory(flex_table("not xml"));
        let result = resolve_data_structure(
            invalid.get("tx_test").map(|s| &**s),
            &NoFilesResolver,
            "tx_test",
            "flex",
            &Array::new(),
        );
        assert!(matches!(result, Ok(None)));
    }

    #[test]
    fn sheet_field_values_yield_the_fields_of_all_sheets() {
        let schemata = schema_factory(flex_table(SOFTREF_DS));
        let value = Value::from(
            "<T3FlexForms><data><sheet index=\"sheet_1\"><language index=\"lDEF\"><field index=\"text_1\"><value index=\"vDEF\">a@example.com</value></field><field index=\"email_1\"><value index=\"vDEF\"></value></field></language></sheet></data></T3FlexForms>",
        );
        let values = sheet_values(
            schemata.get("tx_test").map(|s| &**s),
            &NoFilesResolver,
            "tx_test",
            "flex",
            &Array::new(),
            &value,
        )
        .unwrap();
        let summary: Vec<(String, String, String, Value)> = values
            .into_iter()
            .map(|(field, value)| {
                let softref = php::string_at(&field.config, "softref");
                (field.name.clone(), field.field_type(), softref, value)
            })
            .collect();
        assert_eq!(summary.len(), 3);
        assert_eq!(
            summary
                .iter()
                .map(|(name, field_type, softref, _)| (
                    name.as_str(),
                    field_type.as_str(),
                    softref.as_str()
                ))
                .collect::<Vec<_>>(),
            [
                ("sheet_1/text_1", "text", "email[subst]"),
                ("sheet_1/email_1", "email", "email[subst]"),
                ("sheet_1/link_1", "link", "typolink"),
            ]
        );
        assert_eq!(serialized(&summary[0].3), r#"s:13:"a@example.com";"#);
        assert_eq!(serialized(&summary[1].3), r#"s:0:"";"#);
        assert!(summary[2].3.is_null());

        let without_structure = schema_factory(flex_table("not xml"));
        let values = sheet_values(
            without_structure.get("tx_test").map(|s| &**s),
            &NoFilesResolver,
            "tx_test",
            "flex",
            &Array::new(),
            &value,
        )
        .unwrap();
        assert!(values.is_empty());
    }

    /// No files.
    struct NoFilesResolver;

    impl FileResolver for NoFilesResolver {
        fn resolve(&self, _path: &str) -> Option<PathBuf> {
            None
        }
    }
}
