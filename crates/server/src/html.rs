//! What people read on a page, for tools that look at pages.

/// The text of the first element with this name and no attributes.
pub fn element(html: &str, name: &str) -> Option<String> {
    let start = html.find(&format!("<{name}>"))? + name.len() + 2;
    let end = start + html[start..].find(&format!("</{name}>"))?;
    Some(decoded(html[start..end].trim()))
}

fn decoded(text: &str) -> String {
    [
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&quot;", "\""),
        ("&#039;", "'"),
        ("&nbsp;", " "),
        ("&amp;", "&"),
    ]
    .iter()
    .fold(text.to_string(), |text, (from, to)| text.replace(from, to))
}

/// The text of the body, one line for each block, links with their address.
pub fn text_of(html: &str) -> String {
    let html = html.find("<body").map_or(html, |start| &html[start..]);
    let mut text = String::new();
    let mut rest = html;
    while let Some(start) = rest.find('<') {
        text += &decoded(
            &rest[..start]
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" "),
        );
        rest = &rest[start..];
        let skipped = [
            ("<!--", "-->"),
            ("<script", "</script>"),
            ("<style", "</style>"),
        ];
        let end = match skipped.iter().find(|(name, _)| rest.starts_with(name)) {
            Some((_, end)) => rest.find(end).map(|at| at + end.len()),
            None => rest.find('>').map(|at| at + 1),
        };
        let Some(end) = end else { break };
        let tag = rest[1..end].trim_start_matches('/');
        let name = tag
            .split(|c: char| !c.is_ascii_alphanumeric())
            .next()
            .unwrap_or_default();
        let is_inline = [
            "a", "b", "i", "strong", "em", "span", "small", "code", "sub", "sup",
        ];
        text.push(if is_inline.contains(&name) { ' ' } else { '\n' });
        if name == "a"
            && let Some(address) = tag
                .split("href=\"")
                .nth(1)
                .and_then(|rest| rest.split('"').next())
        {
            text += &format!("[{}] ", decoded(address));
        }
        if name == "img"
            && let Some(alternative) = tag
                .split("alt=\"")
                .nth(1)
                .and_then(|rest| rest.split('"').next())
        {
            text += &format!("(image: {})", decoded(alternative));
        }
        rest = &rest[end..];
    }
    let lines = text
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "));
    lines
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The texts of the headings, with their level.
pub fn headings(html: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = html;
    while let Some(start) = rest.find("<h") {
        rest = &rest[start + 2..];
        let level = rest
            .chars()
            .next()
            .filter(|level| ('1'..='6').contains(level));
        let is_heading = level.is_some() && rest[1..].starts_with(['>', ' ', '\n']);
        let Some(level) = level.filter(|_| is_heading) else {
            continue;
        };
        let (Some(open), Some(end)) = (rest.find('>'), rest.find(&format!("</h{level}>"))) else {
            break;
        };
        if open < end {
            let parts = rest[open + 1..end].split('<').enumerate();
            let parts = parts.map(|(index, part)| match index {
                0 => part,
                _ => part.split_once('>').map_or("", |(_, text)| text),
            });
            let text = decoded(&parts.collect::<String>());
            let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
            found.push(format!("h{level} {text}"));
        }
        rest = &rest[end..];
    }
    found
}

/// The addresses of the links.
pub fn links(html: &str) -> Vec<String> {
    let mut found = Vec::new();
    for tag in html.split("<a ").skip(1) {
        let tag = tag.split('>').next().unwrap_or_default();
        let address = tag
            .split("href=\"")
            .nth(1)
            .and_then(|rest| rest.split('"').next());
        found.extend(address.map(decoded));
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_of_a_page() {
        let html = "<html><head><title>A &amp; B</title><style>x</style></head><body class=\"a\"><!-- no --><h1>Hello</h1>\n<p>Some <strong>bold</strong> <a class=\"b\" href=\"/x?a=1&amp;b=2\">link</a></p><script>alert(1)</script><img src=\"a\" alt=\"A dog\"></body></html>";
        assert_eq!(element(html, "title").unwrap(), "A & B");
        assert_eq!(
            text_of(html),
            "Hello\nSome bold [/x?a=1&b=2] link\n(image: A dog)"
        );
    }

    #[test]
    fn headings_and_links() {
        let html = "<header>x</header><h1>A <a href=\"/x\"><em>b</em></a></h1><h2 class=\"c\">\nC &amp; D</h2><hr><h3>open <a class=\"x\" href=\"/a?b=1&amp;c=2\">e</a><a name=\"f\">";
        assert_eq!(headings(html), ["h1 A b", "h2 C & D"]);
        assert_eq!(links(html), ["/x", "/a?b=1&c=2"]);
    }
}
