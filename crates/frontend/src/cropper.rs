//! `TextCropper` and `HtmlCropper` of `typo3/sysext/core`.

use std::sync::OnceLock;

use crate::Error;
use crate::php::{self, preg::Regex};

/// `TextCropper::crop()`.
pub fn crop_text(
    content: &str,
    number_of_chars: i64,
    replacement: &str,
    crop_to_space: bool,
) -> String {
    if number_of_chars == 0 || php::mb_strlen(content) <= number_of_chars.abs() {
        return content.to_string();
    }
    if number_of_chars < 0 {
        let content = php::mb_substr(content, number_of_chars, None);
        let position = if crop_to_space {
            php::mb_strpos(&content, " ", false)
        } else {
            None
        };
        return match position {
            Some(p) if p > 0 => format!("{replacement}{}", php::mb_substr(&content, p, None)),
            _ => format!("{replacement}{content}"),
        };
    }
    let content = php::mb_substr(content, 0, Some(number_of_chars));
    let position = if crop_to_space {
        php::mb_strpos(&content, " ", true)
    } else {
        None
    };
    match position {
        Some(p) if p > 0 => format!("{}{replacement}", php::mb_substr(&content, 0, Some(p))),
        _ => format!("{content}{replacement}"),
    }
}

const TAGS: &str = "a|abbr|address|area|article|aside|audio|b|bdi|bdo|blockquote|body|br|button|caption|cite|code|col|colgroup|data|datalist|dd|del|dfn|div|dl|dt|em|embed|fieldset|figcaption|figure|font|footer|form|h1|h2|h3|h4|h5|h6|header|hr|i|iframe|img|input|ins|kbd|keygen|label|legend|li|link|main|map|mark|meter|nav|object|ol|optgroup|option|output|p|param|pre|progress|q|rb|rp|rt|rtc|ruby|s|samp|section|select|small|source|span|strong|sub|sup|table|tbody|td|textarea|tfoot|th|thead|time|tr|track|u|ul|ut|var|video|wbr";

const TAGS_REG_EXP: &str = r#"
        (
            (?:
                <!--.*?-->					# a comment
                |
                <canvas[^>]*>.*?</canvas>   # a canvas tag
                |
                <script[^>]*>.*?</script>   # a script tag
                |
                <noscript[^>]*>.*?</noscript> # a noscript tag
                |
                <template[^>]*>.*?</template> # a template tag
            )
            |
            </?(?:TAGS)+			# opening tag ('<tag') or closing tag ('</tag')
            (?:
                (?:
                    (?:
                        \s+\w[\w-]*		# EITHER spaces, followed by attribute names
                        (?:
                            \s*=?\s*		# equals
                            (?>
                                ".*?"		# attribute values in double-quotes
                                |
                                '.*?'		# attribute values in single-quotes
                                |
                                [^'">\s]+	# plain attribute values
                            )
                        )?
                    )
                    |						# OR a single dash (for TYPO3 link tag)
                    (?:
                        \s+-
                    )
                )+\s*
                |							# OR only spaces
                \s*
            )
            /?>								# closing the tag with '>' or '/>'
        )"#;

fn regex(cell: &'static OnceLock<Regex>, pattern: impl FnOnce() -> String) -> &'static Regex {
    cell.get_or_init(|| Regex::new(&pattern()).expect("valid pattern"))
}

static SPLIT: OnceLock<Regex> = OnceLock::new();
static ENTITY: OnceLock<Regex> = OnceLock::new();
static DOLLAR: OnceLock<Regex> = OnceLock::new();
static OPENING: OnceLock<Regex> = OnceLock::new();
static CLOSING: OnceLock<Regex> = OnceLock::new();

fn pcre_error() -> Error {
    Error::unsupported("PCRE match limit")
}

fn to_string(bytes: Vec<u8>) -> Result<String, Error> {
    String::from_utf8(bytes).map_err(|_| Error::NotUtf8)
}

/// `HtmlCropper::crop()`.
pub fn crop_html(
    content: &str,
    number_of_chars: i64,
    replacement: &str,
    crop_to_space: bool,
) -> Result<String, Error> {
    let crop_from_right = number_of_chars < 0;
    let split = regex(&SPLIT, || {
        format!("%{}%xs", TAGS_REG_EXP.replace("TAGS", TAGS))
    });
    let mut sections: Vec<String> = split
        .split(content.as_bytes(), None, true)
        .map_err(|_| pcre_error())?
        .into_iter()
        .map(|section| to_string(section.to_vec()))
        .collect::<Result<_, _>>()?;
    if crop_from_right {
        sections.reverse();
    }
    let mut previous_length = 0;
    let mut cropped_offset = None;
    let mut processed: Vec<String> = Vec::new();
    for (offset, slot) in sections.iter_mut().enumerate().step_by(2) {
        let section = slot.clone();
        let length = php::mb_strlen(&php::html::html_entity_decode_compat(&section));
        if previous_length + length > number_of_chars.abs() {
            cropped_offset = Some(offset);
            let position =
                crop_position(&section, number_of_chars, previous_length, crop_from_right)?;
            let section = if crop_from_right {
                php::mb_substr(&section, -position - 1, None)
            } else {
                php::mb_substr(&section, 0, Some(position + 1))
            };
            *slot = crop_section_to_next_space(section, &processed, crop_to_space, crop_from_right);
            break;
        }
        previous_length += length;
        if !section.is_empty() {
            processed.push(section);
        }
    }
    let mut sections = close_cropped_tags(sections, cropped_offset, number_of_chars, replacement)?;
    if number_of_chars < 0 {
        sections.reverse();
    }
    Ok(sections.concat())
}

fn crop_position(
    section: &str,
    number_of_chars: i64,
    previous_length: i64,
    crop_from_right: bool,
) -> Result<i64, Error> {
    let mut position = number_of_chars.abs() - previous_length;
    let entity = regex(&ENTITY, || r"/&[^&\s;]{2,8};/".to_string());
    let entities: Vec<Vec<u8>> = entity
        .find_all(section.as_bytes(), None)
        .map_err(|_| pcre_error())?
        .iter()
        .map(|captures| php::preg::group(section.as_bytes(), captures, 0).to_vec())
        .collect();
    if entities.is_empty() {
        return Ok(position);
    }
    let escaped = section.replace('$', " ");
    let replaced = to_string(
        entity
            .replace(escaped.as_bytes(), b"$", None)
            .map_err(|_| pcre_error())?,
    )?;
    let cropped = if crop_from_right {
        php::mb_substr(&replaced, number_of_chars, Some(position))
    } else {
        php::mb_substr(&replaced, 0, Some(position))
    };
    let mut cropped = cropped.into_bytes();
    let mut entities = entities;
    if crop_from_right {
        cropped.reverse();
        entities.reverse();
    }
    let dollar = regex(&DOLLAR, || r"/\$/".to_string());
    for entity in &entities {
        cropped = dollar
            .replace(&cropped, entity, Some(1))
            .map_err(|_| pcre_error())?;
    }
    position = php::mb_strlen_bytes(&cropped);
    Ok(position)
}

fn close_cropped_tags(
    mut sections: Vec<String>,
    cropped_offset: Option<usize>,
    number_of_chars: i64,
    replacement: &str,
) -> Result<Vec<String>, Error> {
    let mut closing_tags = Vec::new();
    if let Some(cropped_offset) = cropped_offset {
        let opening = regex(&OPENING, || r"#^<(\w+)(?:\s|>)#".to_string());
        let closing = regex(&CLOSING, || r"#^</(\w+)(?:\s|>)#".to_string());
        let (seek_from, seek_to) = if number_of_chars < 0 {
            (closing, opening)
        } else {
            (opening, closing)
        };
        let tag_name = |regex: &Regex, section: &str| -> Result<Option<Vec<u8>>, Error> {
            let captures = regex
                .captures(section.as_bytes())
                .map_err(|_| pcre_error())?;
            Ok(captures.map(|c| php::preg::group(section.as_bytes(), &c, 1).to_vec()))
        };
        let mut offset = cropped_offset as i64 - 1;
        while offset >= 0 {
            let section = &sections[offset as usize];
            if !section.ends_with("/>")
                && let Some(name) = tag_name(seek_from, section)?
            {
                let mut seeking = offset as usize + 2;
                while seeking < sections.len() {
                    if tag_name(seek_to, &sections[seeking])?.as_ref() == Some(&name) {
                        if seeking > cropped_offset {
                            closing_tags.push(sections[seeking].clone());
                        }
                        break;
                    }
                    seeking += 2;
                }
            }
            offset -= 2;
        }
        sections.truncate(cropped_offset + 1);
    }
    sections.push(if cropped_offset.is_some() {
        typo3_core::php::trim(replacement).to_string()
    } else {
        String::new()
    });
    sections.extend(closing_tags);
    Ok(sections)
}

fn crop_section_to_next_space(
    section: String,
    processed: &[String],
    crop_to_space: bool,
    crop_from_right: bool,
) -> String {
    let mut section = section;
    let mut applied = false;
    if crop_to_space {
        let mut exploded: Vec<String> = section.split(' ').map(str::to_string).collect();
        if crop_from_right {
            exploded.extend(processed.iter().cloned());
        } else {
            let mut with_processed = processed.to_vec();
            with_processed.extend(exploded);
            exploded = with_processed;
        }
        if exploded.len() > 1 {
            if !crop_from_right && exploded[exploded.len() - 1] != " " {
                exploded.pop();
                applied = true;
            } else if exploded[0] != " " {
                exploded.remove(0);
                applied = true;
            }
        }
        exploded.retain(|part| !processed.contains(part));
        section = exploded.join(" ");
    }
    if !applied {
        section = if crop_from_right {
            php::mb_substr(&section, 1, None)
        } else {
            php::mb_substr(&section, 0, Some(-1))
        };
    }
    section
}
