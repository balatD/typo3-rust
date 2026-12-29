//! The check of all pages after the import. The findings name pages by their uid: addresses and
//! texts of pages can have names of people.

use typo3_server::pages::{Cause, Options, Report};

use super::{Area, Finding, Findings, Found, Severity, Target};
use crate::{Error, Notes, Project};

pub fn check(
    _found: &Found,
    target: &Target,
    findings: &mut Findings,
    notes: Notes<'_>,
) -> Result<(), Error> {
    let project = Project::load(&target.directory, None, target.repository.clone())?;
    match crate::pages::check(&project, &Options::default(), notes) {
        Ok(report) => describe(&report, findings),
        // The import is complete without it
        Err(error) => findings.push(
            Finding::new(
                Area::Pages,
                Severity::Decision,
                "All pages",
                format!("could not be checked: {}", error.message),
            )
            .action("Run `typo3-rust check` in the new project."),
        ),
    }
    Ok(())
}

fn describe(report: &Report, findings: &mut Findings) {
    for summary in report.summaries() {
        let mut finding = Finding::new(
            Area::Pages,
            Severity::Summary,
            format!("Site \"{}\"", summary.site),
            summary.to_string(),
        );
        if summary.broken > 0 || summary.need_login > 0 {
            finding = finding.action("`typo3-rust check --compare https://…` shows which pages fail in the original, too, and `--login` checks those behind a login.");
        }
        findings.push(finding);
    }
    let mut times: Vec<u64> = report.pages.iter().map(|page| page.milliseconds).collect();
    times.sort_unstable();
    let median = times.get(times.len() / 2).copied().unwrap_or(0);
    findings.push(Finding::new(
        Area::Pages,
        Severity::Taken,
        format!("{} pages requested", report.pages.len()),
        format!(
            "{median} ms each in the middle, {} ms at most",
            times.last().copied().unwrap_or(0),
        ),
    ));
    for cause in report.causes() {
        let subject = match cause.pages {
            1 => "1 page".to_string(),
            pages => format!("{pages} pages"),
        };
        let mut detail = without_values(&cause.text);
        if cause.elements > 0 {
            detail += &format!(" ({} elements)", cause.elements);
        }
        if cause.links > 0 {
            detail += &format!(" ({} links lead there)", cause.links);
        }
        let examples = examples(report, &cause);
        if !examples.is_empty() {
            detail += &format!(", such as {examples}");
        }
        findings.push(
            Finding::new(Area::Pages, Severity::Unsupported, subject, detail)
                .action("`typo3-rust check` shows the pages with their address."),
        );
    }
    if report.skipped > 0 {
        findings.push(
            Finding::new(
                Area::Pages,
                Severity::Decision,
                format!("{} addresses", report.skipped),
                "were not requested, because there are so many",
            )
            .action("`typo3-rust check --limit 50000` requests more."),
        );
    }
}

/// "page 12, page 15 in language 1"
fn examples(report: &Report, cause: &Cause) -> String {
    let pages = cause.examples.iter().map(|index| &report.pages[*index]);
    let names = pages.filter_map(|page| {
        let name = format!("page {}", page.page?);
        Some(match page.language {
            0 => name,
            language => format!("{name} in language {language}"),
        })
    });
    names.take(3).collect::<Vec<_>>().join(", ")
}

/// A cause without quoted texts and mail addresses, which can come from a record. Names of classes
/// and files stay.
fn without_values(cause: &str) -> String {
    let mut text = String::new();
    let mut rest = cause;
    while let Some(start) = rest.find(['"', '\'']) {
        let quote = rest[start..].chars().next().unwrap_or('"');
        let (before, quoted) = (&rest[..start], &rest[start + 1..]);
        let Some(end) = quoted.find(quote) else {
            break;
        };
        text += before;
        let value = &quoted[..end];
        // Classes, files and tags such as <site:readingTime>
        let is_name = value.contains(['\\', '/', '<']) && !value.contains([' ', '@']);
        text += &match is_name {
            true => format!("{quote}{value}{quote}"),
            false => format!("{quote}…{quote}"),
        };
        rest = &quoted[end + 1..];
    }
    text += rest;
    let words = text.split(' ');
    let words = words.map(|word| if word.contains('@') { "…" } else { word });
    words.collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_of_records_are_not_in_a_cause() {
        for (cause, expected) in [
            (
                "Exception 5: No record \"Max Example\" for max@example.com found",
                "Exception 5: No record \"…\" for … found",
            ),
            (
                "news_pi1: 'Vendor\\News\\Controller' has no Rust code",
                "news_pi1: 'Vendor\\News\\Controller' has no Rust code",
            ),
            ("no \"<a:b>\"", "no \"<a:b>\""),
            ("it's open", "it's open"),
        ] {
            assert_eq!(without_values(cause), expected);
        }
    }
}
