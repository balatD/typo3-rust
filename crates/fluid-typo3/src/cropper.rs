//! `TextCropper` and `HtmlCropper` of `typo3/sysext/core` (`Text`, `Html`).

use typo3_php::pcre;
use typo3_php::string::ENT_COMPAT;

/// `mb_substr($s, $start, $length)` with negative start and length.
pub(crate) fn mb_substr(s: &str, start: i64, length: Option<i64>) -> String {
    let chars: Vec<char> = s.chars().collect();
    let count = chars.len() as i64;
    let mut from = if start < 0 {
        (count + start).max(0)
    } else {
        start.min(count)
    };
    let to = match length {
        None => count,
        Some(length) if length < 0 => (count + length).max(from),
        Some(length) => (from + length).min(count),
    };
    if from > to {
        from = to;
    }
    chars[from as usize..to as usize].iter().collect()
}

pub(crate) fn mb_strlen(s: &str) -> i64 {
    s.chars().count() as i64
}

/// `mb_strpos()`/`mb_strrpos()` of a one-character needle, in characters.
fn mb_find(s: &str, needle: char, reverse: bool) -> Option<i64> {
    let chars: Vec<char> = s.chars().collect();
    let position = if reverse {
        chars.iter().rposition(|c| *c == needle)
    } else {
        chars.iter().position(|c| *c == needle)
    };
    position.map(|p| p as i64)
}

/// `TextCropper::crop()`.
pub fn crop_text(
    content: &str,
    number_of_chars: i64,
    replacement: &str,
    crop_to_space: bool,
) -> String {
    if number_of_chars == 0 || mb_strlen(content) <= number_of_chars.abs() {
        return content.to_string();
    }
    if number_of_chars < 0 {
        let content = mb_substr(content, number_of_chars, None);
        let position = if crop_to_space {
            mb_find(&content, ' ', false)
        } else {
            None
        };
        return match position {
            Some(p) if p > 0 => format!("{replacement}{}", mb_substr(&content, p, None)),
            _ => format!("{replacement}{content}"),
        };
    }
    let content = mb_substr(content, 0, Some(number_of_chars));
    let position = if crop_to_space {
        mb_find(&content, ' ', true)
    } else {
        None
    };
    match position {
        Some(p) if p > 0 => format!("{}{replacement}", mb_substr(&content, 0, Some(p))),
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
            </?(?:%s)+			# opening tag ('<tag') or closing tag ('</tag')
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

fn lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// `HtmlCropper::crop()`.
pub fn crop_html(
    content: &str,
    number_of_chars: i64,
    replacement: &str,
    crop_to_space: bool,
) -> String {
    let crop_from_right = number_of_chars < 0;
    let pattern = format!("%{}%xs", TAGS_REG_EXP.replace("%s", TAGS));
    let mut sections: Vec<String> = pcre::preg_split(
        pattern.as_bytes(),
        content.as_bytes(),
        -1,
        pcre::SPLIT_DELIM_CAPTURE,
    )
    .map(|parts| parts.iter().map(|p| lossy(p)).collect())
    .unwrap_or_default();
    if crop_from_right {
        sections.reverse();
    }
    let mut previous_length = 0;
    let mut cropped_offset = None;
    let mut processed: Vec<String> = Vec::new();
    for offset in (0..sections.len()).step_by(2) {
        let current = sections[offset].clone();
        let length = mb_strlen(&lossy(&typo3_php::entities::html_entity_decode(
            current.as_bytes(),
            ENT_COMPAT,
        )));
        if previous_length + length > number_of_chars.abs() {
            cropped_offset = Some(offset);
            let position =
                crop_position(&current, number_of_chars, previous_length, crop_from_right);
            let current = if crop_from_right {
                mb_substr(&current, -position - 1, None)
            } else {
                mb_substr(&current, 0, Some(position + 1))
            };
            sections[offset] =
                crop_section_to_next_space(&current, &processed, crop_to_space, crop_from_right);
            break;
        }
        previous_length += length;
        if !current.is_empty() {
            processed.push(current);
        }
    }
    let mut sections = close_cropped_tags(sections, cropped_offset, number_of_chars, replacement);
    if number_of_chars < 0 {
        sections.reverse();
    }
    sections.concat()
}

fn crop_position(
    content: &str,
    number_of_chars: i64,
    previous_length: i64,
    crop_from_right: bool,
) -> i64 {
    let mut position = number_of_chars.abs() - previous_length;
    let entity_pattern: &[u8] = br"/&[^&\s;]{2,8};/";
    let entities: Vec<Vec<u8>> = pcre::preg_match_all(entity_pattern, content.as_bytes())
        .unwrap_or_default()
        .iter()
        .map(|captures| captures.get(0).unwrap_or_default().to_vec())
        .collect();
    if entities.is_empty() {
        return position;
    }
    let escaped = content.replace('$', " ");
    let replaced = lossy(
        &pcre::preg_replace(entity_pattern, b"$", escaped.as_bytes(), -1).unwrap_or_default(),
    );
    let cropped = if crop_from_right {
        mb_substr(&replaced, number_of_chars, Some(position))
    } else {
        mb_substr(&replaced, 0, Some(position))
    };
    let mut cropped = cropped.into_bytes();
    let mut entities = entities;
    if crop_from_right {
        // strrev() works on bytes
        cropped.reverse();
        entities.reverse();
    }
    for entity in entities {
        cropped = pcre::preg_replace(br"/\$/", &entity, &cropped, 1).unwrap_or_default();
    }
    position = typo3_php::string::mb_strlen(&cropped) as i64;
    position
}

fn close_cropped_tags(
    mut sections: Vec<String>,
    cropped_offset: Option<usize>,
    number_of_chars: i64,
    replacement: &str,
) -> Vec<String> {
    let mut closing_tags = Vec::new();
    if let Some(cropped) = cropped_offset {
        let opening: &[u8] = br"#^<(\w+)(?:\s|>)#";
        let closing: &[u8] = br"#^</(\w+)(?:\s|>)#";
        let tag_name = |pattern: &[u8], section: &str| -> Option<Vec<u8>> {
            pcre::preg_match(pattern, section.as_bytes())
                .ok()
                .flatten()
                .and_then(|captures| captures.get(1).map(<[u8]>::to_vec))
        };
        let mut offset = cropped as i64 - 1;
        while offset >= 0 {
            let section = &sections[offset as usize];
            if !section.ends_with("/>") {
                let pattern = if number_of_chars < 0 {
                    closing
                } else {
                    opening
                };
                if let Some(name) = tag_name(pattern, section) {
                    let mut seeking = offset as usize + 2;
                    while seeking < sections.len() {
                        let pattern = if number_of_chars < 0 {
                            opening
                        } else {
                            closing
                        };
                        if tag_name(pattern, &sections[seeking]).as_deref() == Some(name.as_slice())
                        {
                            if seeking > cropped {
                                closing_tags.push(sections[seeking].clone());
                            }
                            break;
                        }
                        seeking += 2;
                    }
                }
            }
            offset -= 2;
        }
        sections.truncate(cropped + 1);
    }
    sections.push(if cropped_offset.is_some() {
        crate::php::php_trim(replacement).to_string()
    } else {
        String::new()
    });
    sections.extend(closing_tags);
    sections
}

fn crop_section_to_next_space(
    content: &str,
    processed: &[String],
    crop_to_space: bool,
    crop_from_right: bool,
) -> String {
    let mut applied = false;
    let mut content = content.to_string();
    if crop_to_space {
        let mut exploded: Vec<String> = content.split(' ').map(str::to_string).collect();
        if crop_from_right {
            exploded.extend(processed.iter().cloned());
        } else {
            let mut list = processed.to_vec();
            list.extend(exploded);
            exploded = list;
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
        // array_diff() compares string representations
        exploded.retain(|part| !processed.contains(part));
        content = exploded.join(" ");
    }
    if !applied {
        content = if crop_from_right {
            mb_substr(&content, 1, None)
        } else {
            mb_substr(&content, 0, Some(-1))
        };
    }
    content
}
