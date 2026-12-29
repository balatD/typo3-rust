//! MIME types: `Type\File\FileInfo::getMimeType()` with the content detection of PHP's `finfo`
//! (libmagic), `MimeTypeCollection`, `MimeTypeDetector`, `MimeTypeCompatibilityTypeGuesser` and
//! `ResourceConsistencyService`.

use std::sync::OnceLock;

use typo3_php::standard::pathinfo;

use crate::error::ResultMessage;
use crate::file::AnyFile;
use crate::storage::Consistency;
use crate::{Error, Fal};

/// `MimeTypeCollection::getMap()`, read from the upstream class.
pub fn collection() -> &'static Vec<(String, Vec<String>)> {
    static MAP: OnceLock<Vec<(String, Vec<String>)>> = OnceLock::new();
    MAP.get_or_init(|| {
        let source =
            include_str!("../../../typo3/sysext/core/Classes/Resource/MimeTypeCollection.php");
        let start = source.find("private $map = [").unwrap_or(source.len());
        let mut map = Vec::new();
        for line in source[start..].lines().skip(1) {
            let line = line.trim();
            if line == "];" {
                break;
            }
            let Some((mime, extensions)) = line.split_once("' => [") else {
                continue;
            };
            let mime = mime.trim_start_matches('\'').to_string();
            let extensions = extensions
                .trim_end_matches("],")
                .split(", ")
                .map(|extension| extension.trim_matches('\'').to_string())
                .filter(|extension| !extension.is_empty())
                .collect();
            map.push((mime, extensions));
        }
        map
    })
}

/// `MimeTypeDetector::getMimeTypesForFileExtension()`.
pub fn mime_types_for_file_extension(extension: &str) -> Vec<String> {
    let extension = extension.to_ascii_lowercase();
    collection()
        .iter()
        .filter(|(_, extensions)| extensions.contains(&extension))
        .map(|(mime, _)| mime.clone())
        .collect()
}

/// `MimeTypeDetector::getFileExtensionsForMimeType()`.
pub fn file_extensions_for_mime_type(mime_type: &str) -> Vec<String> {
    let mime_type = mime_type.to_ascii_lowercase();
    collection()
        .iter()
        .find(|(mime, _)| *mime == mime_type)
        .map(|(_, extensions)| extensions.clone())
        .unwrap_or_default()
}

/// `MimeTypeCompatibilityTypeGuesser::getMimeTypeCompatibilityList()`.
fn compatibility(fal: &Fal) -> Vec<(String, Vec<(String, String)>)> {
    let mut list: Vec<(String, Vec<(String, String)>)> = Vec::new();
    let set =
        |list: &mut Vec<(String, Vec<(String, String)>)>, from: &str, extension: &str, to: &str| {
            let index = match list.iter().position(|(mime, _)| mime == from) {
                Some(index) => index,
                None => {
                    list.push((from.to_string(), Vec::new()));
                    list.len() - 1
                }
            };
            let map = &mut list[index].1;
            match map.iter_mut().find(|(existing, _)| existing == extension) {
                Some(entry) => entry.1 = to.to_string(),
                None => map.push((extension.to_string(), to.to_string())),
            }
        };
    for (mime, extensions) in collection() {
        for extension in extensions {
            if mime.ends_with("+xml") {
                set(&mut list, "text/xml", extension, mime);
            } else if mime.ends_with("+json") {
                set(&mut list, "application/json", extension, mime);
                set(&mut list, "text/plain", extension, mime);
            } else if mime.ends_with("+yaml") || (mime.starts_with("text/") && mime != "text/plain")
            {
                set(&mut list, "text/plain", extension, mime);
            }
        }
    }
    for (mime, map) in &fal.configuration.mime_type_compatibility {
        for (extension, new_mime) in map {
            set(&mut list, mime, extension, new_mime);
        }
    }
    list
}

/// `getMimeTypeCompatibilityList()[$mimeType][$extension]`.
pub fn compatible_mime_type(fal: &Fal, mime_type: &str, extension: &str) -> Option<String> {
    let list = compatibility(fal);
    let (_, map) = list.into_iter().find(|(from, _)| from == mime_type)?;
    map.into_iter()
        .find(|(existing, _)| existing == extension)
        .map(|(_, mime)| mime)
}

/// `MimeTypeCompatibilityTypeGuesser::guessMimeType()`.
pub fn guess_compatible(fal: &Fal, mime_type: Option<String>, file_name: &str) -> Option<String> {
    let mime = mime_type.clone()?;
    let list = compatibility(fal);
    let Some((_, map)) = list.iter().find(|(from, _)| *from == mime) else {
        return mime_type;
    };
    let extension = file_name
        .rfind('.')
        .map(|position| {
            String::from_utf8_lossy(&typo3_php::string::mb_strtolower(
                &file_name.as_bytes()[position + 1..],
            ))
            .into_owned()
        })
        .unwrap_or_default();
    match map.iter().find(|(existing, _)| *existing == extension) {
        Some((_, new_mime)) => Some(new_mime.clone()),
        None => mime_type,
    }
}

/// `FileInfo::getMimeType($targetFileName)` of a local path; `None` where PHP has `false`.
pub fn file_info_mime_type(
    fal: &Fal,
    path: &str,
    target_file_name: &str,
) -> Result<Option<String>, Error> {
    let fs = fal.fs();
    let mut mime_type = None;
    if fs.is_file(path) {
        let extension = pathinfo(path)
            .extension
            .unwrap_or_default()
            .to_ascii_lowercase();
        if let Some((_, mapped)) = fal
            .configuration
            .file_extension_to_mime_type
            .iter()
            .find(|(configured, mime)| *configured == extension && !mime.is_empty() && mime != "0")
        {
            mime_type = Some(mapped.clone());
        } else {
            let data = fs.read(path).unwrap_or_default();
            mime_type = Some(magic_mime_type(&data)?);
        }
    }
    let file_name = if target_file_name.is_empty() {
        typo3_php::standard::basename(path)
    } else {
        target_file_name
    };
    Ok(guess_compatible(fal, mime_type, file_name))
}

/// The MIME type libmagic (5.43, as bundled with PHP 8.2/8.3) reports for file contents, for the
/// formats this port recognizes; other binary data fails loudly.
pub fn magic_mime_type(data: &[u8]) -> Result<String, Error> {
    let starts = |prefix: &[u8]| data.starts_with(prefix);
    if data.is_empty() {
        return Ok("application/x-empty".into());
    }
    // "very short file (no magic)"
    if data.len() == 1 {
        return Ok("application/octet-stream".into());
    }
    let mime = if starts(b"\x89PNG\r\n\x1a\n") {
        "image/png"
    } else if starts(&[0xFF, 0xD8, 0xFF]) {
        "image/jpeg"
    } else if starts(b"GIF87a") || starts(b"GIF89a") {
        "image/gif"
    } else if starts(b"RIFF") && data.get(8..12) == Some(b"WEBP") {
        "image/webp"
    } else if starts(b"RIFF") && data.get(8..12) == Some(b"WAVE") {
        "audio/x-wav"
    } else if starts(b"BM") && data.len() > 14 {
        "image/bmp"
    } else if starts(b"II*\0") || starts(b"MM\0*") {
        "image/tiff"
    } else if starts(b"%PDF-") {
        "application/pdf"
    } else if starts(b"MZ") && !is_text(data) {
        "application/x-dosexec"
    } else if starts(b"8BPS") {
        "image/vnd.adobe.photoshop"
    } else if starts(&[0, 0, 1, 0]) && data.len() > 6 {
        "image/vnd.microsoft.icon"
    } else if starts(b"id=ImageMagick") {
        "image/x-miff"
    } else if starts(&[0x1F, 0x8B]) {
        "application/gzip"
    } else if starts(b"ID3") || (data.len() > 1 && data[0] == 0xFF && data[1] & 0xE0 == 0xE0) {
        "audio/mpeg"
    } else if starts(b"OggS") {
        "audio/ogg"
    } else if starts(&[0x1A, 0x45, 0xDF, 0xA3]) {
        "video/webm"
    } else if data.get(4..8) == Some(b"ftyp") {
        match data.get(8..12) {
            Some(b"isom" | b"iso2" | b"mp41" | b"mp42" | b"avc1") => "video/mp4",
            Some(b"M4A ") => "audio/x-m4a",
            Some(b"qt  ") => "video/quicktime",
            _ => {
                return Err(Error::unsupported(
                    "MIME type detection of this ISO media file (finfo)",
                ));
            }
        }
    } else if starts(b"PK\x03\x04") {
        if data.get(30..38) == Some(b"mimetype") {
            return Err(Error::unsupported(
                "MIME type detection of OpenDocument and EPUB files (finfo)",
            ));
        }
        if contains(data, b"[Content_Types].xml")
            || contains(data, b"word/")
            || contains(data, b"xl/")
            || contains(data, b"ppt/")
        {
            return Err(Error::unsupported(
                "MIME type detection of Office Open XML files (finfo)",
            ));
        }
        "application/zip"
    } else if is_text(data) {
        return text_mime_type(data);
    } else {
        return Err(Error::unsupported(
            "MIME type detection of this binary file (finfo)",
        ));
    };
    Ok(mime.into())
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

/// libmagic's text test (`text_chars` of `encoding.c`): no byte that never appears in ASCII,
/// ISO-8859 or extended ASCII text.
fn is_text(data: &[u8]) -> bool {
    data.iter()
        .all(|&b| !matches!(b, 0x00..=0x06 | 0x0E..=0x1A | 0x1C..=0x1F | 0x7F))
}

/// `file_is_json()`: the whole buffer is one JSON object or array.
fn is_json(data: &[u8]) -> bool {
    fn whitespace(data: &[u8], mut at: usize) -> usize {
        while at < data.len() && matches!(data[at], b' ' | b'\t' | b'\n' | b'\r') {
            at += 1;
        }
        at
    }
    fn value(data: &[u8], at: usize, depth: usize) -> Option<usize> {
        let at = whitespace(data, at);
        if depth > 64 {
            return None;
        }
        match *data.get(at)? {
            b'{' => {
                let mut at = whitespace(data, at + 1);
                if data.get(at) == Some(&b'}') {
                    return Some(at + 1);
                }
                loop {
                    at = whitespace(data, at);
                    if data.get(at) != Some(&b'"') {
                        return None;
                    }
                    at = string(data, at)?;
                    at = whitespace(data, at);
                    if data.get(at) != Some(&b':') {
                        return None;
                    }
                    at = value(data, at + 1, depth + 1)?;
                    at = whitespace(data, at);
                    match data.get(at)? {
                        b',' => at += 1,
                        b'}' => return Some(at + 1),
                        _ => return None,
                    }
                }
            }
            b'[' => {
                let mut at = whitespace(data, at + 1);
                if data.get(at) == Some(&b']') {
                    return Some(at + 1);
                }
                loop {
                    at = value(data, at, depth + 1)?;
                    at = whitespace(data, at);
                    match data.get(at)? {
                        b',' => at += 1,
                        b']' => return Some(at + 1),
                        _ => return None,
                    }
                }
            }
            b'"' => string(data, at),
            b't' => data[at..].starts_with(b"true").then_some(at + 4),
            b'f' => data[at..].starts_with(b"false").then_some(at + 5),
            b'n' => data[at..].starts_with(b"null").then_some(at + 4),
            b'-' | b'0'..=b'9' => {
                let mut end = at + 1;
                while end < data.len()
                    && matches!(data[end], b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-')
                {
                    end += 1;
                }
                Some(end)
            }
            _ => None,
        }
    }
    fn string(data: &[u8], at: usize) -> Option<usize> {
        let mut at = at + 1;
        while at < data.len() {
            match data[at] {
                b'\\' => at += 2,
                b'"' => return Some(at + 1),
                _ => at += 1,
            }
        }
        None
    }
    let start = whitespace(data, 0);
    if !matches!(data.get(start), Some(b'{' | b'[')) {
        return false;
    }
    value(data, start, 0).is_some_and(|end| whitespace(data, end) == data.len())
}

/// `csv_parse()` of libmagic: consistent field counts over more than two lines.
fn is_csv(data: &[u8]) -> bool {
    let (mut fields, mut expected, mut lines) = (0usize, 0usize, 0usize);
    let mut at = 0;
    while at < data.len() {
        let c = data[at];
        at += 1;
        match c {
            b'"' => {
                let mut quote = false;
                while at < data.len() {
                    let c = data[at];
                    at += 1;
                    if c != b'"' {
                        if quote {
                            at -= 1;
                            break;
                        }
                        continue;
                    }
                    quote = !quote;
                }
            }
            b',' => fields += 1,
            b'\n' => {
                lines += 1;
                if lines == 10 {
                    return expected != 0 && expected == fields;
                }
                if expected == 0 {
                    if fields == 0 {
                        return false;
                    }
                    expected = fields;
                } else if expected != fields {
                    return false;
                }
                fields = 0;
            }
            _ => {}
        }
    }
    expected != 0 && lines > 2
}

/// The MIME types of text files by the text tests and magic patterns of libmagic this port knows:
/// JSON, CSV, PHP, shell scripts, C, SVG, XML, HTML and plain text.
fn text_mime_type(data: &[u8]) -> Result<String, Error> {
    if is_json(data) {
        return Ok("application/json".into());
    }
    if is_csv(data) {
        return Ok("text/csv".into());
    }
    // Two bytes of ASCII are no text for libmagic (two bytes of UTF-8 are)
    if data.len() == 2 && data.is_ascii() {
        return Ok("application/octet-stream".into());
    }
    let text = String::from_utf8_lossy(data);
    let head: String = text.chars().take(4096).collect();
    let lower = head.to_ascii_lowercase();
    if text.starts_with("<?php") {
        return Ok("text/x-php".into());
    }
    if let Some(shebang) = text.strip_prefix("#!") {
        let interpreter = shebang.split_whitespace().next().unwrap_or_default();
        let name = interpreter.rsplit('/').next().unwrap_or_default();
        return match name {
            "sh" | "bash" | "zsh" | "ksh" | "dash" => Ok("text/x-shellscript".into()),
            "php" => Ok("text/x-php".into()),
            _ => Err(Error::unsupported("MIME type detection of scripts (finfo)")),
        };
    }
    if text.starts_with("<?xml") {
        let is_svg = data
            .windows(4)
            .skip(19)
            .take(4097)
            .any(|part| part == b"<svg");
        return Ok(if is_svg { "image/svg+xml" } else { "text/xml" }.into());
    }
    let mut doctypes = lower.match_indices("<!doctype");
    let is_svg_doctype = doctypes.any(|(position, doctype)| {
        let name = &lower[position + doctype.len()..];
        name.starts_with(|c: char| c.is_ascii_whitespace()) && name.trim_start().starts_with("svg")
    });
    if text.starts_with("<svg") || is_svg_doctype {
        return Ok("image/svg+xml".into());
    }
    const HTML: [&str; 14] = [
        "<!doctype html",
        "<head>",
        "<head ",
        "<title>",
        "<title ",
        "<html>",
        "<html ",
        "<script>",
        "<script ",
        "<style>",
        "<style ",
        "<table>",
        "<table ",
        "<a href=",
    ];
    if HTML.iter().any(|tag| lower.contains(tag)) {
        return Ok("text/html".into());
    }
    if text.lines().any(|line| line.starts_with("#include")) {
        return Ok("text/x-c".into());
    }
    Ok("text/plain".into())
}

/// A resource `ResourceConsistencyService` does not validate once.
#[derive(Debug, Clone)]
pub struct ExceptionItem {
    pub storage: std::rc::Rc<crate::storage::ResourceStorage>,
    pub resource: ExceptionResource,
    pub target_file_name: String,
}

/// The resource of an exception item: a local path or a file object.
#[derive(Debug, Clone)]
pub enum ExceptionResource {
    Path(String),
    File(AnyFile),
}

impl ExceptionItem {
    fn matches(&self, other: &ExceptionItem) -> bool {
        std::rc::Rc::ptr_eq(&self.storage, &other.storage)
            && self.target_file_name == other.target_file_name
            && match (&self.resource, &other.resource) {
                (ExceptionResource::Path(a), ExceptionResource::Path(b)) => a == b,
                (ExceptionResource::File(a), ExceptionResource::File(b)) => a.ptr_eq(b),
                _ => false,
            }
    }
}

/// `ResourceConsistencyService::addExceptionItem()`.
pub fn add_exception_item(fal: &Fal, item: ExceptionItem) {
    let identifier = crate::driver::local::sha1_hex(fal.unique_id("").as_bytes());
    fal.state
        .borrow_mut()
        .consistency_exceptions
        .push((identifier, item));
}

/// `ResourceConsistencyService::shallValidate()`: matching exception items are consumed.
pub fn shall_validate(fal: &Fal, item: &ExceptionItem) -> bool {
    let mut state = fal.state.borrow_mut();
    let before = state.consistency_exceptions.len();
    state
        .consistency_exceptions
        .retain(|(_, exception)| !exception.matches(item));
    before == state.consistency_exceptions.len()
}

/// `ResourceConsistencyService::validate()`.
pub fn validate(
    fal: &Fal,
    storage: &std::rc::Rc<crate::storage::ResourceStorage>,
    resource: Consistency<'_>,
    target_file_name: &str,
) -> Result<(), Error> {
    let item = ExceptionItem {
        storage: storage.clone(),
        resource: match resource {
            Consistency::Path(path) => ExceptionResource::Path(path.to_string()),
            Consistency::File(file) => ExceptionResource::File(file.clone()),
        },
        target_file_name: target_file_name.to_string(),
    };
    if !shall_validate(fal, &item) {
        return Ok(());
    }
    validate_consistency(fal, resource, target_file_name)
}

/// The checks of `ResourceConsistencyService::validate()`.
pub fn validate_consistency(
    fal: &Fal,
    resource: Consistency<'_>,
    target_file_name: &str,
) -> Result<(), Error> {
    let mut extension = (!target_file_name.is_empty())
        .then(|| pathinfo(target_file_name).extension.unwrap_or_default());
    let (mime_type, size) = match resource {
        Consistency::File(file) => {
            let mime_type = file.mime_type(fal)?;
            let size = file.size(fal)?;
            extension.get_or_insert_with(|| file.extension());
            (mime_type, size)
        }
        Consistency::Path(path) => {
            let mime_type = file_info_mime_type(fal, path, target_file_name)?.unwrap_or_default();
            let size = if fal.fs().is_readable(path) {
                fal.fs().size(path).unwrap_or(0)
            } else {
                0
            };
            extension.get_or_insert_with(|| pathinfo(path).extension.unwrap_or_default());
            (mime_type, size)
        }
    };
    let extension = extension.unwrap_or_default();
    let mut messages = Vec::new();
    if size != 0 && !consistent(fal, &extension, &mime_type) {
        let expected = mime_types_for_file_extension(&extension);
        let expected = if expected.is_empty() {
            "N/A".to_string()
        } else {
            expected.join(", ")
        };
        messages.push(ResultMessage {
            message: format!("Mime-type \"{mime_type}\" not allowed for file extension \"{extension}\" (expected: {expected})."),
            label: "LLL:EXT:core/Resources/Private/Language/fileMessages.xlf:FileUtility.MimeTypeNotAllowedForFileExtensionWithExpectation".into(),
            arguments: vec![mime_type.clone(), extension.clone(), expected],
        });
    }
    if !extension_allowed(fal, &extension) {
        messages.push(ResultMessage {
            message: format!("File extension \"{extension}\" is not in the list of allowed values."),
            label: "LLL:EXT:core/Resources/Private/Language/fileMessages.xlf:FileUtility.FileExtensionIsNotAllowed".into(),
            arguments: vec![extension.clone()],
        });
    }
    if !messages.is_empty() {
        return Err(Error::Result {
            code: 1747230949,
            message: "Resource consistency check failed".into(),
            messages,
        });
    }
    Ok(())
}

fn consistent(fal: &Fal, extension: &str, mime_type: &str) -> bool {
    if !fal
        .configuration
        .enforce_file_extension_mime_type_consistency
    {
        return true;
    }
    let lower = String::from_utf8_lossy(&typo3_php::string::mb_strtolower(extension.as_bytes()))
        .into_owned();
    let assumed = mime_types_for_file_extension(&lower);
    assumed.is_empty() || (!mime_type.is_empty() && assumed.iter().any(|mime| mime == mime_type))
}

fn extension_allowed(fal: &Fal, extension: &str) -> bool {
    if !fal.configuration.enforce_allowed_file_extensions {
        return true;
    }
    let configuration = &fal.configuration;
    let list = format!(
        "{},{},{}",
        configuration.textfile_ext, configuration.mediafile_ext, configuration.miscfile_ext
    );
    let lower = String::from_utf8_lossy(&typo3_php::string::mb_strtolower(extension.as_bytes()))
        .into_owned();
    typo3_core::php::trim_explode(",", &list, true)
        .into_iter()
        .any(|allowed| {
            String::from_utf8_lossy(&typo3_php::string::mb_strtolower(allowed.as_bytes())) == lower
        })
}

/// `SvgTypeCheck::forFilePath()`.
pub fn is_svg_path(fal: &Fal, path: &str) -> Result<bool, Error> {
    let extension = pathinfo(path).extension.unwrap_or_default();
    let mime = file_info_mime_type(fal, path, "")?.unwrap_or_default();
    Ok(svg_extensions().contains(&extension) || SVG_MIME_TYPES.contains(&mime.as_str()))
}

pub fn is_svg_content(contents: &[u8]) -> bool {
    magic_mime_type(contents).is_ok_and(|mime| SVG_MIME_TYPES.contains(&mime.as_str()))
}

/// `SvgTypeCheck::forResource()`.
pub fn is_svg_file(fal: &Fal, file: &AnyFile) -> Result<bool, Error> {
    Ok(svg_extensions().contains(&file.extension())
        || SVG_MIME_TYPES.contains(&file.mime_type(fal)?.as_str()))
}

#[cfg(test)]
#[path = "mime_tests.rs"]
mod tests;

const SVG_MIME_TYPES: [&str; 4] = [
    "image/svg",
    "image/svg+xml",
    "application/svg",
    "application/svg+xml",
];

fn svg_extensions() -> Vec<String> {
    let mut extensions: Vec<String> = Vec::new();
    for mime in SVG_MIME_TYPES {
        for extension in file_extensions_for_mime_type(mime) {
            if !extensions.contains(&extension) {
                extensions.push(extension);
            }
        }
    }
    extensions
}
