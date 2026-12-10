//! The "preview" sanitizer of `typo3/html-sanitizer` (`PreviewSanitizerBuilder`: the common tags
//! and global attributes, `<a>` and headings unwrapped) for well-formed markup; anything the
//! HTML5 parser would repair, and tags or attributes beyond that subset, are not supported.

use crate::Error;

const ALLOWED_TAGS: &[&str] = &[
    "address",
    "article",
    "aside",
    "footer",
    "header",
    "main",
    "nav",
    "section",
    "blockquote",
    "dd",
    "div",
    "dl",
    "dt",
    "figcaption",
    "figure",
    "li",
    "ol",
    "p",
    "ul",
    "abbr",
    "b",
    "bdi",
    "bdo",
    "cite",
    "code",
    "data",
    "dfn",
    "em",
    "i",
    "kbd",
    "mark",
    "q",
    "rb",
    "rp",
    "rt",
    "rtc",
    "ruby",
    "s",
    "samp",
    "small",
    "span",
    "strong",
    "sub",
    "sup",
    "time",
    "u",
    "var",
    "wbr",
    "del",
    "ins",
    "acronym",
    "big",
    "center",
    "nobr",
    "strike",
    "tt",
    "br",
    "hr",
];

/// Tags `UnwrapTagVisitor` replaces by their children.
const UNWRAP_TAGS: &[&str] = &["a", "h1", "h2", "h3", "h4", "h5", "h6"];

const VOID_TAGS: &[&str] = &["br", "hr", "wbr"];

const GLOBAL_ATTRIBUTES: &[&str] = &["class", "id", "lang", "dir", "title", "role", "translate"];

fn unsupported(what: &str) -> Error {
    Error::unsupported(format!("the preview sanitizer for {what}"))
}

/// Decodes the character references of text or attribute values.
fn decode(text: &str) -> Result<String, Error> {
    let mut out = String::new();
    let mut rest = text;
    while let Some(position) = rest.find('&') {
        out.push_str(&rest[..position]);
        rest = &rest[position..];
        let Some(end) = rest.find(';') else {
            return Err(unsupported("bare ampersands"));
        };
        let entity = &rest[1..end];
        let decoded = match entity {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            "nbsp" => '\u{a0}',
            _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                u32::from_str_radix(&entity[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
                    .ok_or_else(|| unsupported("invalid character references"))?
            }
            _ if entity.starts_with('#') => entity[1..]
                .parse::<u32>()
                .ok()
                .and_then(char::from_u32)
                .ok_or_else(|| unsupported("invalid character references"))?,
            _ => return Err(unsupported("named character references")),
        };
        out.push(decoded);
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// `OutputRules::escape()` of text.
fn escape_text(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            '\u{a0}' => out.push_str("&nbsp;"),
            other => out.push(other),
        }
    }
    out
}

/// `htmlspecialchars($value, ENT_HTML5 | ENT_SUBSTITUTE | ENT_QUOTES)` of attribute values.
fn escape_attribute(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

/// `Sanitizer::sanitize()` of the preview builder.
pub(crate) fn sanitize(html: &str) -> Result<String, Error> {
    let html = html.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::new();
    let mut stack: Vec<(String, bool)> = Vec::new();
    let mut rest = html.as_str();
    while !rest.is_empty() {
        let Some(position) = rest.find('<') else {
            out.push_str(&escape_text(&decode(rest)?));
            break;
        };
        out.push_str(&escape_text(&decode(&rest[..position])?));
        rest = &rest[position..];
        let Some(end) = rest.find('>') else {
            return Err(unsupported("unterminated tags"));
        };
        let tag = &rest[1..end];
        rest = &rest[end + 1..];
        if let Some(name) = tag.strip_prefix('/') {
            let name = name.trim().to_ascii_lowercase();
            match stack.pop() {
                Some((open, unwrapped)) if open == name => {
                    if !unwrapped {
                        out.push_str(&format!("</{name}>"));
                    }
                }
                _ => return Err(unsupported("markup that is not well-formed")),
            }
            continue;
        }
        if tag.starts_with('!') || tag.starts_with('?') {
            return Err(unsupported("comments and declarations"));
        }
        let tag = tag.strip_suffix('/').unwrap_or(tag).trim_end();
        let name_end = tag
            .find(|c: char| c.is_ascii_whitespace())
            .unwrap_or(tag.len());
        let name = tag[..name_end].to_ascii_lowercase();
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Err(unsupported("invalid tags"));
        }
        let unwrapped = UNWRAP_TAGS.contains(&name.as_str());
        if !unwrapped && !ALLOWED_TAGS.contains(&name.as_str()) {
            return Err(unsupported(&format!("the tag <{name}>")));
        }
        let mut attributes = Vec::new();
        let mut source = tag[name_end..].trim_start();
        while !source.is_empty() {
            let Some(equals) = source.find('=') else {
                return Err(unsupported("attributes without value"));
            };
            let attribute = source[..equals].trim().to_ascii_lowercase();
            let value_source = source[equals + 1..].trim_start();
            let quote = value_source.chars().next().unwrap_or(' ');
            if quote != '"' && quote != '\'' {
                return Err(unsupported("unquoted attributes"));
            }
            let Some(close) = value_source[1..].find(quote) else {
                return Err(unsupported("unterminated attributes"));
            };
            let value = decode(&value_source[1..1 + close])?;
            source = value_source[close + 2..].trim_start();
            if !unwrapped {
                let allowed = GLOBAL_ATTRIBUTES.contains(&attribute.as_str())
                    || attribute.starts_with("data-")
                    || attribute.starts_with("aria-");
                if !allowed {
                    return Err(unsupported(&format!("the attribute {attribute}")));
                }
                attributes.push((attribute, value));
            }
        }
        if unwrapped {
            stack.push((name, true));
            continue;
        }
        out.push('<');
        out.push_str(&name);
        for (attribute, value) in &attributes {
            out.push_str(&format!(" {attribute}=\"{}\"", escape_attribute(value)));
        }
        out.push('>');
        if !VOID_TAGS.contains(&name.as_str()) {
            stack.push((name, false));
        }
    }
    if !stack.is_empty() {
        return Err(unsupported("unclosed tags"));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::sanitize;

    #[test]
    fn keeps_simple_markup() {
        assert_eq!(
            sanitize("<p>Hello <strong>world</strong> &amp; friends.</p>").unwrap(),
            "<p>Hello <strong>world</strong> &amp; friends.</p>"
        );
        assert_eq!(
            sanitize("<p>Élément &#39;x&#39;</p>").unwrap(),
            "<p>Élément 'x'</p>"
        );
        assert_eq!(sanitize("<h2>Title</h2>").unwrap(), "Title");
        assert!(sanitize("<script>x</script>").is_err());
    }
}
