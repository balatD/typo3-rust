//! `typo3-rust check`: requests every page of a project and groups what is wrong by its cause.

use clap::Args;
use serde_json::json;
use typo3_project::Error;
use typo3_project::import::report::plain;
use typo3_project::pages::check;
use typo3_server::pages::{Options, Page, Report, Verdict};

use crate::command::Context;
use crate::ui::{self, Color, Step, ui};

#[derive(Args)]
pub struct Check {
    /// Compare with the original at this address, such as https://www.example.com: only GET requests,
    /// four in a second
    #[arg(long, value_name = "address")]
    compare: Option<String>,
    /// Only this site
    #[arg(long)]
    site: Option<String>,
    /// The most requests
    #[arg(long, default_value_t = Options::default().limit)]
    limit: usize,
    /// Show all pages of a cause
    #[arg(long)]
    all: bool,
}

pub fn run(arguments: Check, context: &Context) -> Result<(), Error> {
    let project = context.project(None)?;
    let options = Options {
        limit: arguments.limit,
        site: arguments.site,
        compare: arguments.compare,
    };
    let step = Step::start("Requesting all pages");
    let report = check(&project, &options, &|text| step.update(text))?;
    step.done(&format!("Requested {} pages", report.pages.len()));
    let causes = report.causes();
    let result = json!({
        "pages": report.pages,
        "causes": causes,
        "skipped": report.skipped,
    });
    ui::result(result, &text(&report, arguments.all));
    if report.count(Verdict::Problem) > 0 {
        ui::note(
            "A page with content that is left out answers with status 200. The list above is the only place that names it.",
        );
    }
    Ok(())
}

fn text(report: &Report, has_all: bool) -> String {
    let out = ui().out;
    let mut text = String::new();
    for (verdict, title, color) in [
        (Verdict::Good, "without a problem", Color::Good),
        (Verdict::Redirect, "redirects", Color::Good),
        (Verdict::Login, "need a login", Color::Good),
        (Verdict::Problem, "with a problem", Color::Bad),
    ] {
        let count = report.count(verdict);
        if count > 0 {
            text += &format!("  {} {title}\n", out.paint(color, &format!("{count:>5}")));
        }
    }
    let address = |page: &Page| {
        let status = page.status;
        format!(
            "      {status} {} ({} ms)\n",
            plain(&page.path),
            page.milliseconds
        )
    };
    for cause in report.causes() {
        let pages = match cause.pages {
            1 => "1 page".to_string(),
            pages => format!("{pages} pages"),
        };
        let elements = match cause.elements {
            0 => String::new(),
            elements => format!(", {elements} elements"),
        };
        text += &format!(
            "\n  {}{elements}: {}\n",
            out.paint(Color::Bad, &pages),
            plain(&cause.text)
        );
        let concerned = report
            .pages
            .iter()
            .filter(|page| page.causes.contains(&cause.text));
        let shown = if has_all { usize::MAX } else { 3 };
        for page in concerned.take(shown) {
            text += &address(page);
        }
        if cause.pages > shown {
            text += "      … `--all` shows all\n";
        }
    }
    let different: Vec<&Page> = report
        .pages
        .iter()
        .filter(|page| !page.differences.is_empty())
        .collect();
    if !different.is_empty() {
        text += &format!("\n  {} pages differ from the original\n", different.len());
        let shown = if has_all { usize::MAX } else { 20 };
        for page in different.iter().take(shown) {
            text += &address(page);
            for difference in &page.differences {
                text += &format!("        {}\n", plain(difference));
            }
        }
    }
    if report.skipped > 0 {
        text += &format!(
            "\n  {} addresses were not requested, `--limit` allows more\n",
            report.skipped
        );
    }
    text.trim_end().to_string()
}
