//! `TYPO3\CMS\Core\Html\HtmlCropper`: cropping HTML to a number of visible characters,
//! closing the tags that were cut.

use typo3_php::mbstring::{mb_strlen_utf8 as mb_strlen, mb_substr_utf8 as mb_substr_signed};
use typo3_php::pcre::{preg_match, preg_match_all, preg_replace, preg_split};

use crate::Error;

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

/// `HtmlCropper`.
#[derive(Default)]
pub struct HtmlCropper;

impl HtmlCropper {
    /// `crop($content, $numberOfChars, $replacementForEllipsis, $cropToSpace)`.
    pub fn crop(
        &self,
        content: &[u8],
        number_of_chars: i64,
        replacement: &[u8],
        crop_to_space: bool,
    ) -> Result<Vec<u8>, Error> {
        let crop_from_right = number_of_chars < 0;
        let mut sections = split_content_into_sections(content, crop_from_right);
        let mut previous_length: i64 = 0;
        let mut cropped_offset = None;
        let mut processed: Vec<Vec<u8>> = Vec::new();
        let mut offset = 0;
        while offset < sections.len() {
            let section = sections[offset].clone();
            let length = mb_strlen(&typo3_php::entities::html_entity_decode(
                &section,
                typo3_php::string::ENT_COMPAT,
            )) as i64;
            if previous_length + length > number_of_chars.abs() {
                cropped_offset = Some(offset);
                let position =
                    crop_position(&section, number_of_chars, previous_length, crop_from_right)?;
                let cropped = if crop_from_right {
                    mb_substr_signed(&section, -position - 1, None)
                } else {
                    mb_substr_signed(&section, 0, Some(position + 1))
                };
                sections[offset] =
                    crop_section_to_next_space(cropped, &processed, crop_to_space, crop_from_right);
                break;
            }
            previous_length += length;
            if !section.is_empty() {
                processed.push(section);
            }
            offset += 2;
        }
        let mut sections =
            close_cropped_tags(sections, cropped_offset, number_of_chars, replacement);
        if number_of_chars < 0 {
            sections.reverse();
        }
        Ok(sections.concat())
    }
}

fn split_content_into_sections(content: &[u8], crop_from_right: bool) -> Vec<Vec<u8>> {
    let pattern = format!("%{}%xs", TAGS_REG_EXP.replace("TAGS", TAGS));
    let mut sections = preg_split(
        pattern.as_bytes(),
        content,
        -1,
        typo3_php::pcre::SPLIT_DELIM_CAPTURE,
    )
    .unwrap_or_default();
    if crop_from_right {
        sections.reverse();
    }
    sections
}

fn crop_position(
    section: &[u8],
    number_of_chars: i64,
    previous_length: i64,
    crop_from_right: bool,
) -> Result<i64, Error> {
    let mut position = number_of_chars.abs() - previous_length;
    let entity = br"/&[^&\s;]{2,8};/";
    let entities: Vec<Vec<u8>> = preg_match_all(entity, section)
        .unwrap_or_default()
        .iter()
        .map(|found| found.get(0).unwrap_or_default().to_vec())
        .collect();
    if entities.is_empty() {
        return Ok(position);
    }
    let escaped = typo3_php::string::replace_all(section, b"$", b" ");
    let replaced = preg_replace(entity, b"$", &escaped, -1).unwrap_or_default();
    let mut cropped = if crop_from_right {
        mb_substr_signed(&replaced, number_of_chars, Some(position))
    } else {
        mb_substr_signed(&replaced, 0, Some(position))
    };
    let mut entities = entities;
    if crop_from_right {
        cropped.reverse();
        entities.reverse();
    }
    for entity in &entities {
        cropped = replace_first_dollar(&cropped, entity);
    }
    position = mb_strlen(&cropped) as i64;
    Ok(position)
}

/// `preg_replace('/\$/', $entity, $content, 1)`: the replacement string is interpreted, so
/// backslashes and `$n` in the entity are references.
fn replace_first_dollar(content: &[u8], entity: &[u8]) -> Vec<u8> {
    preg_replace(br"/\$/", entity, content, 1).unwrap_or_default()
}

fn tag_name(regex: &[u8], section: &[u8]) -> Option<Vec<u8>> {
    match preg_match(regex, section) {
        Ok(Some(found)) => found.get(1).map(<[u8]>::to_vec),
        _ => None,
    }
}

fn close_cropped_tags(
    mut sections: Vec<Vec<u8>>,
    cropped_offset: Option<usize>,
    number_of_chars: i64,
    replacement: &[u8],
) -> Vec<Vec<u8>> {
    let mut closing_tags = Vec::new();
    if let Some(cropped_offset) = cropped_offset {
        let opening: &[u8] = br"#^<(\w+)(?:\s|>)#";
        let closing: &[u8] = br"#^</(\w+)(?:\s|>)#";
        let (seek_from, seek_to) = if number_of_chars < 0 {
            (closing, opening)
        } else {
            (opening, closing)
        };
        let mut offset = cropped_offset as i64 - 1;
        while offset >= 0 {
            let section = &sections[offset as usize];
            if !section.ends_with(b"/>")
                && let Some(name) = tag_name(seek_from, section)
            {
                let mut seeking = offset as usize + 2;
                while seeking < sections.len() {
                    if tag_name(seek_to, &sections[seeking]).as_ref() == Some(&name) {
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
        typo3_php::string::trim(replacement).to_vec()
    } else {
        Vec::new()
    });
    sections.extend(closing_tags);
    sections
}

fn crop_section_to_next_space(
    section: Vec<u8>,
    processed: &[Vec<u8>],
    crop_to_space: bool,
    crop_from_right: bool,
) -> Vec<u8> {
    let mut section = section;
    let mut applied = false;
    if crop_to_space {
        let mut exploded: Vec<Vec<u8>> =
            section.split(|c| *c == b' ').map(<[u8]>::to_vec).collect();
        if crop_from_right {
            exploded.extend(processed.iter().cloned());
        } else {
            let mut with_processed = processed.to_vec();
            with_processed.extend(exploded);
            exploded = with_processed;
        }
        if exploded.len() > 1 {
            if !crop_from_right && exploded[exploded.len() - 1] != b" " {
                exploded.pop();
                applied = true;
            } else if exploded[0] != b" " {
                exploded.remove(0);
                applied = true;
            }
        }
        exploded.retain(|part| !processed.contains(part));
        section = exploded.join(&b' ');
    }
    if !applied {
        section = if crop_from_right {
            mb_substr_signed(&section, 1, None)
        } else {
            mb_substr_signed(&section, 0, Some(-1))
        };
    }
    section
}
