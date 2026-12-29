//! `typo3-rust check`: requests every page of a project and groups what is wrong by its cause.

use clap::Args;
use serde_json::json;
use typo3_project::Error;
use typo3_project::import::report::plain;
use typo3_project::pages::check;
use typo3_server::pages::{Login, Options, Page, Report, Verdict};

use crate::ask;
use crate::command::Context;
use crate::new::password_from_input;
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
    /// Check the pages behind a login as this website user, whose password is asked for
    #[arg(long, value_name = "user")]
    login: Option<String>,
    /// Read the password of the website user from the standard input
    #[arg(long, requires = "login")]
    password_stdin: bool,
    /// The environment variable with the password of the website user
    #[arg(
        long,
        value_name = "variable",
        requires = "login",
        conflicts_with = "password_stdin"
    )]
    password_env: Option<String>,
    /// Show all pages of a cause
    #[arg(long)]
    all: bool,
}

pub fn run(arguments: Check, context: &Context) -> Result<(), Error> {
    let project = context.project(None)?;
    let login = match arguments.login {
        Some(user) => Some(Login {
            user,
            password: password(arguments.password_stdin, arguments.password_env)?,
        }),
        None => None,
    };
    let has_login = login.is_some();
    let options = Options {
        limit: arguments.limit,
        site: arguments.site,
        compare: arguments.compare,
        login,
    };
    let step = Step::start("Requesting all pages");
    let report = check(&project, &options, &|text| step.update(text))?;
    step.done(&format!("Requested {} pages", report.pages.len()));
    let causes = report.causes();
    let result = json!({
        "summary": report.summaries(),
        "pages": report.pages,
        "causes": causes,
        "incomplete": report.incomplete(),
        "needLogin": report.count(Verdict::Login),
        "skipped": report.skipped,
    });
    ui::result(result, &text(&report, arguments.all, has_login));
    if report.incomplete() > 0 {
        ui::note(
            "A page with content that is left out answers with status 200. The list above is the only place that names it.",
        );
    }
    Ok(())
}

fn password(from_input: bool, variable: Option<String>) -> Result<String, Error> {
    if from_input {
        return password_from_input();
    }
    if let Some(variable) = variable {
        return std::env::var(&variable)
            .map_err(|_| Error::new(format!("There is no environment variable {variable}.")));
    }
    if !ui().interactive {
        return Err("Pass the password with --password-stdin or --password-env.".into());
    }
    ask::password("Password of the website user")
}

fn text(report: &Report, has_all: bool, has_login: bool) -> String {
    let out = ui().out;
    let mut text = String::new();
    for summary in report.summaries() {
        let color = match (
            summary.broken - summary.broken_in_original,
            summary.incomplete,
        ) {
            (0, 0) => Color::Good,
            (0, _) => Color::Warning,
            _ => Color::Bad,
        };
        let site = out.paint(color, &format!("Site \"{}\"", plain(&summary.site)));
        text += &format!("  {site}: {summary}\n");
    }
    if report.count(Verdict::Login) > 0 {
        text += match has_login {
            true => "  This website user may not see the pages that were not checked.\n",
            false => "  `--login` checks the pages behind a login as a website user.\n",
        };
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
        let elements = match (cause.elements, cause.links) {
            (0, 0) => String::new(),
            (0, links) => format!(", {links} links"),
            (elements, _) => format!(", {elements} elements"),
        };
        let original = match cause.in_original {
            0 => String::new(),
            count if count == cause.pages => ", also in the original".into(),
            count => format!(", {count} of them also in the original"),
        };
        text += &format!(
            "\n  {}{elements}{original}: {}\n",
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
