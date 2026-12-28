//! Columns of texts (`Helper`, `Terminal`) and `OutputWrapper`.

use typo3_php::pcre::{preg_match, preg_replace};
use unicode_width::UnicodeWidthChar;

use crate::{Error, ErrorKind, Result};

/// `Helper::width()`: the columns of a text; a run of control characters counts as one.
pub fn width(text: &str) -> usize {
    let mut columns = 0;
    let mut after_control = false;
    for c in text.chars() {
        if c.is_control() {
            columns += usize::from(!after_control);
            after_control = true;
        } else {
            columns += c.width().unwrap_or(0);
            after_control = false;
        }
    }
    columns
}

/// `Terminal::getWidth()`.
pub fn terminal_width() -> usize {
    if let Ok(columns) = std::env::var("COLUMNS") {
        return columns.trim().parse().unwrap_or(0);
    }
    let size = std::process::Command::new("stty")
        .arg("size")
        .stdin(std::process::Stdio::inherit())
        .stderr(std::process::Stdio::null())
        .output();
    let size = size.map(|output| String::from_utf8_lossy(&output.stdout).into_owned());
    let columns = size.unwrap_or_default();
    let columns = columns.split_whitespace().nth(1);
    let columns = columns.and_then(|columns| columns.parse().ok());
    columns.filter(|columns| *columns > 0).unwrap_or(80)
}

pub(crate) fn regex_error(error: impl std::fmt::Debug) -> Error {
    Error::new(ErrorKind::Runtime, format!("{error:?}"))
}

const TAG_OPEN: &str = "[a-z](?:[^\\\\<>]++ | \\\\.)*+";
const TAG_CLOSE: &str = "[a-z][^<>]*+";
const URL: &str = "https?://\\S+";
/// Follows a wide character, so that the pattern counts two characters.
const FILLER: &str = "\u{FDD0}";

/// `OutputWrapper::wrap()`: tags take no column, URLs are not cut.
pub(crate) fn wrap(text: &str, width: usize) -> Result<String> {
    if width == 0 {
        return Ok(text.to_string());
    }
    let is_wide = |c: char| c > '\u{10FF}' && c.width() == Some(2);
    let has_wide = !text.contains(FILLER) && text.contains(is_wide);
    let mut text = text.to_string();
    if has_wide {
        text = text
            .chars()
            .flat_map(|c| [Some(c), is_wide(c).then_some('\u{FDD0}')])
            .flatten()
            .collect();
    }
    let tag = format!("(?<!\\\\<)(?:(?:{TAG_OPEN})|/(?:{TAG_CLOSE})?)>");
    let matches = |pattern: String| {
        let found = preg_match(pattern.as_bytes(), text.as_bytes()).map_err(regex_error);
        Ok(found?.is_some())
    };
    let has_tags = text.contains('<') && matches(format!("#<{tag}#imux"))?;
    let has_escapes = text.contains("\\<") || text.contains("\\>");
    let has_urls = matches(format!("#{URL}#i"))?;
    let largest = if has_tags || has_escapes || has_urls {
        900
    } else {
        65535
    };
    let width = width.min(largest);
    let char = if has_escapes { "(?&char)" } else { "." };
    let char_pattern = match has_urls {
        true => format!("(?!(?&url)){char}"),
        false => char.to_string(),
    };
    let (mut row, mut cut, word_start);
    if has_tags {
        let tag = "(?:<(?&tag))";
        row = format!("(?:(?:{tag}*+{char}){{1,{width}}}{tag}*+|{tag}++)");
        cut = format!("(?:(?:{tag}*+{char_pattern}){{1,{width}}}|{tag}++)");
        word_start = format!("{tag}*+[^\\s<]{{0,{width}}}?{tag}*+");
    } else {
        row = format!("{char}{{1,{width}}}");
        cut = match has_urls {
            true => format!("(?:{char_pattern}){{1,{width}}}"),
            false => row.clone(),
        };
        word_start = format!("[^\\s<]{{0,{width}}}?");
    }
    let url = match has_urls {
        true => format!("|{word_start}(?&url)[^\\S\\r\\n]?"),
        false => String::new(),
    };
    if has_wide {
        row = format!("{row}(?!{FILLER})");
        cut = format!("{cut}(?!{FILLER})");
    }
    let pattern = format!(
        "#(?:((?>({row})((?<=[^\\S\\r\\n])[^\\S\\r\\n]?|(?=\\r?\\n)|$|[^\\S\\r\\n])){url}|({cut}))(?:\\r?\\n)?|(?:\\r?\\n|$))(?(DEFINE)(?<tag>{tag})(?<url>{URL})(?<char>(?>\\\\[<>]|.)))#imux"
    );
    let wrapped = preg_replace(pattern.as_bytes(), b"\\1\n", text.as_bytes(), -1);
    let wrapped = String::from_utf8_lossy(&wrapped.map_err(regex_error)?).into_owned();
    let wrapped = wrapped.trim_end_matches('\n').replace(" \n", "\n");
    Ok(match has_wide {
        true => wrapped.replace(FILLER, ""),
        false => wrapped,
    })
}
