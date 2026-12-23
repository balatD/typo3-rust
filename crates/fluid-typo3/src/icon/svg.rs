//! `AbstractSvgIconProvider::getInlineSvg()`: the inline markup of SVG files the sanitizer
//! (`enshrined/svg-sanitize`) has nothing to remove from, plain shapes with plain attributes.
//! For all others there is none, the sanitizer itself is not ported.

const ELEMENTS: &[&str] = &[
    "circle", "defs", "ellipse", "g", "line", "path", "polygon", "polyline", "rect", "style",
    "svg", "title",
];

const ATTRIBUTES: &[&str] = &[
    "class",
    "clip-rule",
    "cx",
    "cy",
    "d",
    "fill",
    "fill-opacity",
    "fill-rule",
    "height",
    "id",
    "opacity",
    "points",
    "r",
    "rx",
    "ry",
    "stroke",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-miterlimit",
    "stroke-width",
    "style",
    "transform",
    "type",
    "version",
    "viewBox",
    "width",
    "x",
    "x1",
    "x2",
    "xml:space",
    "y",
    "y1",
    "y2",
];

/// What the sanitizer looks for in attribute values and styles, and what libxml escapes.
const SUSPICIOUS: &[&str] = &[
    "url", "//", "/*", "\\", "@", "image", "script", "data", "file", "ftp", "http", "&", "<", ">",
    "\"", "'",
];

/// The markup, `None` where the sanitizer might change the file.
pub(super) fn inline_markup(svg: &str) -> Option<String> {
    let mut rest = svg.trim();
    if !rest.is_ascii() || rest.bytes().any(|b| b < 32 && !b"\t\n\r".contains(&b)) {
        return None;
    }
    if let Some(declaration) = rest.strip_prefix("<?xml ") {
        let (declaration, document) = declaration.split_once("?>")?;
        let declaration = declaration.to_ascii_lowercase();
        if declaration.contains("encoding") && !declaration.contains("utf-8") {
            return None;
        }
        rest = document.trim_start();
    }
    let mut out = String::new();
    let mut open: Vec<&str> = Vec::new();
    // whether the last thing written is a start tag without its end
    let mut unclosed = false;
    loop {
        let (text, markup) = rest.split_at(rest.find('<')?);
        if !text.is_empty() {
            if !text.trim().is_empty() && !is_plain_text(open.last()?, text) {
                return None;
            }
            if std::mem::take(&mut unclosed) {
                out.push('>');
            }
            out.push_str(&collapse_whitespace(text));
        }
        if let Some(end) = markup.strip_prefix("</") {
            let (name, after) = end.split_once('>')?;
            let name = name.trim_end();
            if open.pop()? != name {
                return None;
            }
            if std::mem::take(&mut unclosed) {
                out.push_str("/>");
            } else {
                out.push_str(&format!("</{name}>"));
            }
            rest = after;
        } else {
            if std::mem::take(&mut unclosed) {
                out.push('>');
            }
            let tag = StartTag::parse(&markup[1..], open.is_empty())?;
            out.push_str(&tag.markup);
            if tag.empty {
                out.push_str("/>");
            } else {
                open.push(tag.name);
                unclosed = true;
            }
            rest = tag.rest;
        }
        if open.is_empty() {
            return rest.is_empty().then_some(out);
        }
    }
}

fn is_plain_text(element: &str, text: &str) -> bool {
    matches!(element, "style" | "title") && is_plain(text)
}

fn is_plain(value: &str) -> bool {
    let value = value.to_ascii_lowercase();
    !SUSPICIOUS.iter().any(|part| value.contains(part))
}

fn collapse_whitespace(text: &str) -> String {
    let mut out = String::new();
    for character in text.chars() {
        if !character.is_ascii_whitespace() {
            out.push(character);
        } else if !out.ends_with(' ') {
            out.push(' ');
        }
    }
    out
}

struct StartTag<'a> {
    name: &'a str,
    empty: bool,
    /// The tag without its end, as libxml writes it.
    markup: String,
    rest: &'a str,
}

impl<'a> StartTag<'a> {
    /// The tag after its `<`.
    fn parse(source: &'a str, root: bool) -> Option<Self> {
        let length = source.find(|c: char| !c.is_ascii_alphabetic())?;
        let (name, mut rest) = source.split_at(length);
        if !ELEMENTS.contains(&name) || root != (name == "svg") {
            return None;
        }
        let mut namespaces = String::new();
        let mut attributes: Vec<(&str, String)> = Vec::new();
        let mut seen: Vec<&str> = Vec::new();
        let empty = loop {
            let attribute = rest.trim_start();
            if let Some(after) = attribute.strip_prefix("/>") {
                rest = after;
                break true;
            }
            if let Some(after) = attribute.strip_prefix('>') {
                rest = after;
                break false;
            }
            let (key, after) = attribute.split_once('=')?;
            let key = key.trim_end();
            let after = after.trim_start();
            let quote = after.chars().next().filter(|c| matches!(c, '"' | '\''))?;
            let (value, after) = after[1..].split_once(quote)?;
            if attribute.len() == rest.len() || seen.contains(&key) {
                return None;
            }
            seen.push(key);
            rest = after;
            match (key, value) {
                // toInlineMarkup() removes the default namespace and the version
                ("xmlns", "http://www.w3.org/2000/svg") if root => continue,
                ("xmlns:xlink", "http://www.w3.org/1999/xlink") if root => {
                    namespaces.push_str(&format!(" {key}=\"{value}\""));
                    continue;
                }
                _ => {}
            }
            let is_data = key.strip_prefix("data-").is_some_and(|key| {
                !key.is_empty() && key.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')
            });
            if !(ATTRIBUTES.contains(&key) || is_data) || !is_plain(value) {
                return None;
            }
            if !(root && key == "version") {
                attributes.push((key, collapse_whitespace(value)));
            }
        };
        if root && !attributes.iter().any(|(key, _)| *key == "viewBox") {
            let size = |name: &str| {
                let (_, value) = attributes.iter().find(|(key, _)| *key == name)?;
                Some(crate::php::to_int(&typo3_php::Value::from(value.as_str())))
            };
            if let (Some(width), Some(height)) = (size("width"), size("height")) {
                attributes.push(("viewBox", format!("0 0 {width} {height}")));
            }
        }
        let attributes: String = attributes
            .iter()
            .map(|(key, value)| format!(" {key}=\"{value}\""))
            .collect();
        Some(Self {
            name,
            empty,
            markup: format!("<{name}{namespaces}{attributes}"),
            rest,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::inline_markup;

    #[test]
    fn keeps_plain_shapes() {
        let svg = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<svg version='1.1' xmlns=\"http://www.w3.org/2000/svg\" width=\"16px\"\n\theight=\"8\"><g>\n\t<path d=\"M0,0\n z\"></path></g></svg>\n";
        assert_eq!(
            inline_markup(svg).as_deref(),
            Some(
                "<svg width=\"16px\" height=\"8\" viewBox=\"0 0 16 8\"><g> <path d=\"M0,0 z\"/></g></svg>"
            )
        );
    }

    #[test]
    fn leaves_everything_else_to_the_sanitizer() {
        for content in [
            "<script>alert(1)</script>",
            "<SCRIPT/>",
            "<foreignObject/>",
            "<use href=\"#a\"/>",
            "<a href=\"/x\"/>",
            "<path onload=\"alert(1)\"/>",
            "<path onLoad=\"x\"/>",
            "<path fill=\"url(//example.com)\"/>",
            "<path fill=\"URL(#a)\"/>",
            "<path style=\"fill:\\75 rl(x)\"/>",
            "<style>@import 'x';</style>",
            "<style>a{b:url(x)}</style>",
            "<path d=\"&#97;\"/>",
            "<path d=\"a>b\"/>",
            "<path d=\"a\"d=\"b\"/>",
            "<path d=\"a\" d=\"b\"/>",
            "<path d=\"a\"id=\"b\"/>",
            "<!-- comment -->",
            "<![CDATA[x]]>",
            "<?php x ?>",
            "text",
            "<g></path>",
            "<g>",
            "<svg/>",
            "<g xmlns=\"http://www.w3.org/1999/xhtml\"/>",
            "<x:g/>",
        ] {
            let svg = format!("<svg xmlns=\"http://www.w3.org/2000/svg\">{content}</svg>");
            assert_eq!(inline_markup(&svg), None, "{content}");
        }
        for svg in [
            "",
            "<svg/>x",
            "<svg></svg><svg/>",
            "<g/>",
            "<!DOCTYPE svg><svg/>",
            "<?xml version=\"1.0\" encoding=\"utf-7\"?><svg/>",
            "<svg xmlns=\"http://www.w3.org/1999/xhtml\"/>",
            "<svg onload=\"x\"/>",
            "<svg title=\"\u{e4}\"/>",
        ] {
            assert_eq!(inline_markup(svg), None, "{svg}");
        }
    }
}
