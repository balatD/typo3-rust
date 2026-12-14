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
        let source = include_str!("../../../typo3/sysext/core/Classes/Resource/MimeTypeCollection.php");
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
    let set = |list: &mut Vec<(String, Vec<(String, String)>)>, from: &str, extension: &str, to: &str| {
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
            } else if mime.ends_with("+yaml") || (mime.starts_with("text/") && mime != "text/plain") {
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

/// `MimeTypeCompatibilityTypeGuesser::guessMimeType()`.
fn guess_compatible(fal: &Fal, mime_type: Option<String>, file_name: &str) -> Option<String> {
    let mime = mime_type.clone()?;
    let list = compatibility(fal);
    let Some((_, map)) = list.iter().find(|(from, _)| *from == mime) else {
        return mime_type;
    };
    let extension = file_name
        .rfind('.')
        .map(|position| String::from_utf8_lossy(&typo3_php::string::mb_strtolower(file_name[position + 1..].as_bytes())).into_owned())
        .unwrap_or_default();
    match map.iter().find(|(existing, _)| *existing == extension) {
        Some((_, new_mime)) => Some(new_mime.clone()),
        None => mime_type,
    }
}

/// `FileInfo::getMimeType($targetFileName)` of a local path; `None` where PHP has `false`.
pub fn file_info_mime_type(fal: &Fal, path: &str, target_file_name: &str) -> Result<Option<String>, Error> {
    let fs = fal.fs();
    let mut mime_type = None;
    if fs.is_file(path) {
        let extension = pathinfo(path).extension.unwrap_or_default().to_ascii_lowercase();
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
    let file_name = if target_file_name.is_empty() { typo3_php::standard::basename(path) } else { target_file_name };
    Ok(guess_compatible(fal, mime_type, file_name))
}

/// The MIME type libmagic (5.43, as bundled with PHP 8.2/8.3) reports for file contents, for the
/// formats this port recognizes; other binary data fails loudly.
pub fn magic_mime_type(data: &[u8]) -> Result<String, Error> {
    let starts = |prefix: &[u8]| data.starts_with(prefix);
    if data.is_empty() {
        return Ok("application/x-empty".into());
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
    } else if starts(b"8BPS") {
        "image/vnd.adobe.photoshop"
    } else if starts(&[0, 0, 1, 0]) && data.len() > 6 {
        "image/vnd.microsoft.icon"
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
            _ => return Err(Error::unsupported("MIME type detection of this ISO media file (finfo)")),
        }
    } else if starts(b"PK\x03\x04") {
        if data.get(30..38) == Some(b"mimetype") {
            return Err(Error::unsupported("MIME type detection of OpenDocument and EPUB files (finfo)"));
        }
        if contains(data, b"[Content_Types].xml") || contains(data, b"word/") || contains(data, b"xl/") || contains(data, b"ppt/") {
            return Err(Error::unsupported("MIME type detection of Office Open XML files (finfo)"));
        }
        "application/zip"
    } else if is_text(data) {
        return text_mime_type(data);
    } else {
        return Err(Error::unsupported("MIME type detection of this binary file (finfo)"));
    };
    Ok(mime.into())
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|window| window == needle)
}

/// libmagic's text test: ASCII without control characters other than whitespace, or UTF-8.
fn is_text(data: &[u8]) -> bool {
    let text_byte = |b: u8| matches!(b, 0x07..=0x0D | 0x1B | 0x20..=0x7E);
    if data.iter().all(|&b| text_byte(b)) {
        return true;
    }
    match std::str::from_utf8(data) {
        Ok(text) => text.chars().all(|c| !c.is_ascii() || text_byte(c as u8)),
        Err(_) => false,
    }
}

/// The MIME types of text files: SVG, HTML, XML, otherwise plain text. Texts libmagic would
/// classify as source code or scripts fail loudly.
fn text_mime_type(data: &[u8]) -> Result<String, Error> {
    let text = String::from_utf8_lossy(data);
    let trimmed = text.trim_start();
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("<svg") || (lower.starts_with("<?xml") && lower.contains("<svg")) {
        return Ok("image/svg+xml".into());
    }
    if lower.starts_with("<?xml") {
        return Ok("text/xml".into());
    }
    if lower.starts_with("<!doctype html") || lower.starts_with("<html") || lower.starts_with("<head") || lower.starts_with("<body") {
        return Ok("text/html".into());
    }
    if trimmed.starts_with("#!") || trimmed.starts_with("<?php") || trimmed.starts_with('{') || trimmed.starts_with('[') || trimmed.starts_with('<') {
        return Err(Error::unsupported("MIME type detection of scripts, JSON and markup (finfo)"));
    }
    Ok("text/plain".into())
}

/// `ResourceConsistencyService::validate()`.
pub fn validate_consistency(fal: &Fal, resource: Consistency<'_>, target_file_name: &str) -> Result<(), Error> {
    let mut extension = (!target_file_name.is_empty()).then(|| pathinfo(target_file_name).extension.unwrap_or_default());
    let (mime_type, size) = match resource {
        Consistency::File(file) => {
            let mime_type = file.mime_type(fal)?;
            let size = file.size(fal)?;
            extension.get_or_insert_with(|| file.extension());
            (mime_type, size)
        }
        Consistency::Path(path) => {
            let mime_type = file_info_mime_type(fal, path, target_file_name)?.unwrap_or_default();
            let size = if fal.fs().is_readable(path) { fal.fs().size(path).unwrap_or(0) } else { 0 };
            extension.get_or_insert_with(|| pathinfo(path).extension.unwrap_or_default());
            (mime_type, size)
        }
    };
    let extension = extension.unwrap_or_default();
    let mut messages = Vec::new();
    if size != 0 && !consistent(fal, &extension, &mime_type) {
        let expected = mime_types_for_file_extension(&extension);
        let expected = if expected.is_empty() { "N/A".to_string() } else { expected.join(", ") };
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
    if !fal.configuration.enforce_file_extension_mime_type_consistency {
        return true;
    }
    let lower = String::from_utf8_lossy(&typo3_php::string::mb_strtolower(extension.as_bytes())).into_owned();
    let assumed = mime_types_for_file_extension(&lower);
    assumed.is_empty() || (!mime_type.is_empty() && assumed.iter().any(|mime| mime == mime_type))
}

fn extension_allowed(fal: &Fal, extension: &str) -> bool {
    if !fal.configuration.enforce_allowed_file_extensions {
        return true;
    }
    let configuration = &fal.configuration;
    let list = format!("{},{},{}", configuration.textfile_ext, configuration.mediafile_ext, configuration.miscfile_ext);
    let lower = String::from_utf8_lossy(&typo3_php::string::mb_strtolower(extension.as_bytes())).into_owned();
    typo3_core::php::trim_explode(",", &list, true)
        .into_iter()
        .any(|allowed| String::from_utf8_lossy(&typo3_php::string::mb_strtolower(allowed.as_bytes())) == lower)
}

/// `SvgTypeCheck::forFilePath()`.
pub fn is_svg_path(fal: &Fal, path: &str) -> Result<bool, Error> {
    let extension = pathinfo(path).extension.unwrap_or_default();
    let mime = file_info_mime_type(fal, path, "")?.unwrap_or_default();
    Ok(svg_extensions().contains(&extension) || SVG_MIME_TYPES.contains(&mime.as_str()))
}

/// `SvgTypeCheck::forResource()`.
pub fn is_svg_file(fal: &Fal, file: &AnyFile) -> Result<bool, Error> {
    Ok(svg_extensions().contains(&file.extension()) || SVG_MIME_TYPES.contains(&file.mime_type(fal)?.as_str()))
}

const SVG_MIME_TYPES: [&str; 4] = ["image/svg", "image/svg+xml", "application/svg", "application/svg+xml"];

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
