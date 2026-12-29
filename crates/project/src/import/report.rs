//! The findings as a text for the terminal and as files of the new project.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::json;

use super::{Area, Finding, Findings, Found, Severity};
use crate::files::failed;

/// The files in the directory of the project.
pub const MARKDOWN: &str = "import-report.md";
pub const JSON: &str = "import-report.json";

const SECTIONS: [(Severity, &str); 5] = [
    (Severity::Summary, "In short"),
    (Severity::Taken, "Taken over"),
    (Severity::Decision, "Needs a decision"),
    (Severity::Unsupported, "Does not work"),
    (Severity::Note, "Good to know"),
];

fn area(area: Area) -> &'static str {
    match area {
        Area::Project => "Project",
        Area::Settings => "Settings",
        Area::Database => "Database",
        Area::Files => "Files",
        Area::Sites => "Sites",
        Area::Extensions => "Extensions",
        Area::Pages => "Pages",
    }
}

/// Texts of the project cannot control the terminal or break a line.
pub fn plain(text: &str) -> String {
    let is_hidden = |c: char| {
        c.is_control()
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    };
    let text: String = text
        .chars()
        .map(|c| if is_hidden(c) { ' ' } else { c })
        .collect();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A text of the project in Markdown: neither HTML nor links or pictures.
fn escaped(text: &str) -> String {
    escaped_plain(&plain(text))
}

fn escaped_plain(text: &str) -> String {
    let mut result = String::new();
    for c in text.chars() {
        if matches!(
            c,
            '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '#' | '|' | '!' | '&' | '~'
        ) {
            result.push('\\');
        }
        result.push(c);
    }
    // Bare addresses are links in some readers
    result.replace("://", ":\\//")
}

/// An action, whose commands in backticks stay.
fn action(text: &str) -> String {
    let text = plain(text);
    let parts = text.split('`').enumerate();
    let parts = parts.map(|(index, part)| match index % 2 {
        0 => escaped_plain(part),
        _ => format!("`{part}`"),
    });
    parts.collect()
}

/// Findings that only differ in their place.
struct Entry<'a> {
    finding: &'a Finding,
    places: Vec<&'a str>,
}

/// The findings of a severity by area, in this order.
fn by_area(findings: &Findings, severity: Severity) -> BTreeMap<Area, Vec<Entry<'_>>> {
    let mut areas: BTreeMap<Area, Vec<Entry>> = BTreeMap::new();
    let findings = findings.0.iter();
    for finding in findings.filter(|finding| finding.severity == severity) {
        let entries = areas.entry(finding.area).or_default();
        let place = finding.place.as_deref();
        let same = entries.iter_mut().find(|entry| {
            let other = entry.finding;
            let parts = |of: &Finding| (of.subject.clone(), of.detail.clone(), of.action.clone());
            place.is_some() && !entry.places.is_empty() && parts(other) == parts(finding)
        });
        match same {
            Some(entry) => entry.places.extend(place),
            None => entries.push(Entry {
                finding,
                places: place.into_iter().collect(),
            }),
        }
    }
    areas
}

/// What to do after the import.
fn next_steps(findings: &Findings) -> Vec<String> {
    let mut steps = Vec::new();
    if findings.has(Severity::Decision) {
        steps.push("Go through \"Needs a decision\".".to_string());
    }
    if findings.has(Severity::Unsupported) {
        steps.push(
            "Go through \"Does not work\", first what takes part in permissions: a check that does not take place is a security problem.".into(),
        );
    }
    steps.extend([
        "Compare the pages with the original: `typo3-rust check --compare https://…`.".to_string(),
        "Log in to the backend with a user of the original and look at the most important pages."
            .into(),
        "`typo3-rust snapshot` saves the present state before you change something.".into(),
    ]);
    steps
}

/// For the terminal.
pub fn text(found: &Found, findings: &Findings) -> String {
    let mut text = format!("\n  TYPO3 {}\n", plain(&found.version));
    for (severity, title) in SECTIONS {
        let areas = by_area(findings, severity);
        if areas.is_empty() {
            continue;
        }
        text += &format!("\n  {title}\n");
        for (name, findings) in areas {
            text += &format!("    {}\n", area(name));
            for Entry { finding, places } in findings {
                let (subject, detail) = (plain(&finding.subject), plain(&finding.detail));
                text += &format!("    - {subject}: {detail}\n");
                for place in places {
                    text += &format!("      {}\n", plain(place));
                }
                if let Some(action) = &finding.action {
                    text += &format!("      → {}\n", plain(action));
                }
            }
        }
    }
    text += "\n  Next steps\n";
    for (index, step) in next_steps(findings).iter().enumerate() {
        text += &format!("    {}. {step}\n", index + 1);
    }
    text
}

/// For the file in the project.
pub fn markdown(found: &Found, findings: &Findings) -> String {
    let mut text = format!(
        "# Import report\n\nFrom TYPO3 {}. The original was only read.\n",
        escaped(&found.version)
    );
    markdown_section(&mut text, findings, SECTIONS[0]);
    text += "\n| | |\n|---|---|\n";
    for (severity, title) in &SECTIONS[1..] {
        let count = findings
            .0
            .iter()
            .filter(|finding| finding.severity == *severity);
        text += &format!("| {title} | {} |\n", count.count());
    }
    for section in &SECTIONS[1..] {
        markdown_section(&mut text, findings, *section);
    }
    text += "\n## Next steps\n\n";
    for (index, step) in next_steps(findings).iter().enumerate() {
        text += &format!("{}. {step}\n", index + 1);
    }
    text
}

fn markdown_section(text: &mut String, findings: &Findings, section: (Severity, &str)) {
    let (severity, title) = section;
    let areas = by_area(findings, severity);
    if areas.is_empty() {
        return;
    }
    *text += &format!("\n## {title}\n");
    for (name, findings) in areas {
        *text += &format!("\n### {}\n\n", area(name));
        for Entry { finding, places } in findings {
            let (subject, detail) = (escaped(&finding.subject), escaped(&finding.detail));
            *text += &format!("- **{subject}**: {detail}\n");
            if !places.is_empty() {
                let places: Vec<String> = places.iter().map(|place| escaped(place)).collect();
                *text += &format!("  - Place: {}\n", places.join(", "));
            }
            if let Some(todo) = &finding.action {
                *text += &format!("  - {}\n", action(todo));
            }
        }
    }
}

/// Writes both files into the new project.
pub fn write(directory: &Path, found: &Found, findings: &Findings) -> Result<(), String> {
    let json = json!({"version": found.version, "findings": findings});
    for (name, content) in [
        (MARKDOWN, markdown(found, findings)),
        (JSON, format!("{json:#}\n")),
    ] {
        let path = directory.join(name);
        std::fs::write(&path, content).map_err(failed(&path))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_of_the_project_cannot_format_anything() {
        let evil = "\\*<img src=x>[a](http://b)\n# c\u{1b}[31m `d` | **e**\u{202e}";
        assert_eq!(
            escaped(evil),
            "\\\\\\*\\<img src=x\\>\\[a\\](http:\\//b) \\# c \\[31m \\`d\\` \\| \\*\\*e\\*\\*"
        );
        assert_eq!(plain("a\u{1b}[31m\r\nb"), "a [31m b");
        assert_eq!(action("Run `a_b` in <c>"), "Run `a_b` in \\<c\\>");
    }
}
