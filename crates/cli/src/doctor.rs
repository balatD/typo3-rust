//! `typo3-rust doctor`: checks the machine and the project.

use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Stdio};

use serde::Serialize;
use serde_json::json;
use typo3_database::Platform;
use typo3_project::database::check_version;
use typo3_project::project::Project;
use typo3_project::projects::{self, Entry};
use typo3_project::update::{database_error, differences, open};
use typo3_project::{Error, control, is_checkout, port};
use typo3_server::environment::load_environment;

use crate::command::{Context, VERSION};
use crate::ui::{self, Color, ui};

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Verdict {
    Good,
    /// Something is missing that only some need.
    Warning,
    Bad,
}

#[derive(Debug, Clone, Serialize)]
pub struct Check {
    pub name: &'static str,
    pub verdict: Verdict,
    pub text: String,
    /// How to repair it.
    pub next: Option<String>,
}

fn good(name: &'static str, text: impl Into<String>) -> Check {
    Check {
        name,
        verdict: Verdict::Good,
        text: text.into(),
        next: None,
    }
}

fn problem(
    name: &'static str,
    verdict: Verdict,
    text: impl Into<String>,
    next: impl Into<String>,
) -> Check {
    Check {
        name,
        verdict,
        text: text.into(),
        next: Some(next.into()),
    }
}

/// An error as a check, with the next step it knows.
pub fn failure(name: &'static str, error: Error) -> Check {
    Check {
        name,
        verdict: Verdict::Bad,
        text: error.message,
        next: error.next,
    }
}

pub fn run(context: &Context) -> Result<(), Error> {
    let machine = machine(context);
    let project = match context.root() {
        Some(_) => match context.project(None) {
            Ok(project) => Some(self::project(&project)),
            Err(error) => Some(vec![failure("Project", error)]),
        },
        None => None,
    };
    let all: Vec<&Check> = machine.iter().chain(project.iter().flatten()).collect();
    let mut text = section("This machine", &machine);
    match &project {
        Some(checks) => text += &section("This project", checks),
        None => text += "\n",
    }
    let is_bad = all.iter().any(|check| check.verdict == Verdict::Bad);
    ui::result(json!({"checks": all, "isGood": !is_bad}), &text);
    if project.is_none() {
        ui::note("There is no project here. In a project `typo3-rust doctor` checks it, too.");
    }
    if is_bad {
        // The checks said everything
        std::process::exit(1);
    }
    Ok(())
}

fn section(title: &str, checks: &[Check]) -> String {
    let out = ui().out;
    let mut text = format!("\n  {}\n", out.bold(&out.paint(Color::Orange, title)));
    for check in checks {
        let (symbol, color) = look(check.verdict);
        text += &format!(
            "  {} {:<12} {}\n",
            out.paint(color, symbol),
            check.name,
            out.text(&check.text)
        );
        if let Some(next) = &check.next {
            text += &format!(
                "    {:<12} {} {}\n",
                "",
                out.paint(Color::Orange, ui::NEXT),
                out.text(next)
            );
        }
    }
    text
}

pub fn look(verdict: Verdict) -> (&'static str, Color) {
    match verdict {
        Verdict::Good => (ui::DONE, Color::Good),
        Verdict::Warning => (ui::ATTENTION, Color::Warning),
        Verdict::Bad => (ui::FAILED, Color::Bad),
    }
}

/// The first line a program prints, `None` if it does not run.
fn version(program: &str, argument: &str) -> Option<String> {
    let output = Command::new(program)
        .arg(argument)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    Some(text.lines().next().unwrap_or_default().trim().to_string())
}

pub fn machine(context: &Context) -> Vec<Check> {
    let mut checks = vec![good("Tool", format!("typo3-rust {VERSION}"))];
    checks.push(match context.repository() {
        Ok(repository) => {
            let name = match is_checkout(&repository) {
                true => "Checkout",
                false => "Installation",
            };
            good(name, repository.display().to_string())
        }
        Err(error) => failure("Installation", error),
    });
    checks.push(match version("cargo", "--version") {
        Some(version) => good("Rust", version),
        None => problem(
            "Rust",
            Verdict::Warning,
            "cargo is missing. Extensions with Rust code need it.",
            "Install Rust: https://rustup.rs",
        ),
    });
    let image = version("gm", "version").or_else(|| version("convert", "-version"));
    checks.push(match image {
        Some(version) => good("Images", version.chars().take(40).collect::<String>().trim()),
        None => problem(
            "Images",
            Verdict::Warning,
            "Neither GraphicsMagick nor ImageMagick is there. Pages show images in their original size.",
            match cfg!(target_os = "macos") {
                true => "`brew install graphicsmagick`",
                false => "Install the package graphicsmagick.",
            },
        ),
    });
    checks.push(match version("docker", "--version") {
        Some(version) => good("Docker", version),
        None => problem(
            "Docker",
            Verdict::Warning,
            "Docker is missing. `typo3-rust convert` and `import` need it for some PHP extensions.",
            "Install it if one of them asks for it.",
        ),
    });
    checks.extend(list());
    checks
}

/// Projects that are gone, and ports that are taken.
fn list() -> Vec<Check> {
    let entries = match projects::list() {
        Ok(entries) => entries,
        Err(error) => return vec![failure("Projects", error)],
    };
    let mut checks = Vec::new();
    for entry in &entries {
        if let Err(error) = entry.require() {
            checks.push(Check {
                verdict: Verdict::Warning,
                ..failure("Projects", error)
            });
        } else if let Some(check) = port_of(entry) {
            checks.push(check);
        }
    }
    if checks.is_empty() {
        let count = entries.len();
        let text = match count {
            1 => "One project on the list".to_string(),
            count => format!("{count} projects on the list"),
        };
        checks.push(good("Projects", text));
    }
    checks
}

fn port_of(entry: &Entry) -> Option<Check> {
    match control::status(&entry.name) {
        Ok(Some(_)) => None,
        Ok(None) => {
            let command = format!("typo3-rust start {}", entry.name);
            let error = port::require_free(entry.port, &command).err()?;
            Some(Check {
                text: format!("`{}`: {}", entry.name, error.message),
                verdict: Verdict::Warning,
                ..failure("Ports", error)
            })
        }
        Err(error) => Some(failure("Projects", error)),
    }
}

pub fn project(project: &Project) -> Vec<Check> {
    let mut checks = vec![good("Directory", project.directory.display().to_string())];
    if let Err(error) = project.check_exists() {
        checks.push(failure("Site", error));
        return checks;
    }
    let settings = project.instance.join("typo3conf/system/settings.yaml");
    if let Ok(data) = settings.metadata() {
        let mode = data.permissions().mode() & 0o777;
        checks.push(match mode & 0o077 {
            0 => good("Secrets", "Only you can read settings.yaml"),
            _ => problem(
                "Secrets",
                Verdict::Bad,
                "Others can read settings.yaml with the encryption key.",
                format!("`chmod 600 {}`", settings.display()),
            ),
        });
    }
    checks.push(match load_environment(&project.config()) {
        Ok(environment) => {
            let key = environment["confVars"]["SYS"]["encryptionKey"].as_str();
            match key.unwrap_or_default().len() < 40 {
                true => problem(
                    "Settings",
                    Verdict::Bad,
                    "The encryption key is short, so that others may sign logins.",
                    "Replace SYS.encryptionKey in settings.yaml by the output of `openssl rand -hex 48`. All sessions end.",
                ),
                false => good("Settings", "The configuration can be loaded"),
            }
        }
        Err(error) => problem(
            "Settings",
            Verdict::Bad,
            error.to_string(),
            "Repair the file. `typo3-rust snapshot list` shows older states.",
        ),
    });
    checks.extend(database(project));
    checks.extend(left_out(project));
    let environment = load_environment(&project.config()).ok();
    checks.extend(
        environment
            .into_iter()
            .flat_map(|environment| typo3_server::foreign_code(&environment))
            .map(|text| {
                let next =
                    "`typo3-rust check --compare https://…` compares the pages with the original.";
                problem("Extensions", Verdict::Warning, text, next)
            }),
    );
    checks.push(match project.check() {
        Ok(None) => {
            let count = project.packages.len();
            good("Extensions", format!("{count} own, all known to the site"))
        }
        Ok(Some(text)) => problem("Extensions", Verdict::Warning, text, "`typo3-rust update`"),
        Err(error) => failure("Extensions", error),
    });
    checks
}

/// What `SERVER.skipUnsupportedContent` hides from the visitors.
fn left_out(project: &Project) -> Option<Check> {
    let environment = load_environment(&project.config()).ok()?;
    let connection = open(project).ok()?;
    let found = typo3_server::left_out::left_out(&project.config(), &environment, &connection);
    let next = "`typo3-rust check` names each element. Remove SERVER.skipUnsupportedContent when nothing is missing.";
    let text = match found {
        Ok(None) => return None,
        Ok(Some(_)) if project.has_code() => {
            "Content that needs PHP code is left out. The log says how much at each start.".into()
        }
        Ok(Some(found)) if found.is_empty() => {
            return Some(problem(
                "Content",
                Verdict::Warning,
                "SERVER.skipUnsupportedContent is on, and no plugin lacks its Rust code.",
                next,
            ));
        }
        Ok(Some(found)) => {
            let found: Vec<String> = found.iter().map(ToString::to_string).collect();
            format!(
                "Visitors do not see content without Rust code: {}.",
                found.join(", ")
            )
        }
        Err(error) => error.to_string(),
    };
    Some(problem("Content", Verdict::Warning, text, next))
}

/// The file of SQLite is checked for damage. Of a server: its version, character set, SQL
/// modes, the rights of the user and what differs from the tables the extensions need.
fn database(project: &Project) -> Vec<Check> {
    let connection = match open(project) {
        Ok(connection) => connection,
        Err(error) => {
            let next = "Check the server and DB.Connections.Default in settings.yaml.";
            return vec![problem("Database", Verdict::Bad, error, next)];
        }
    };
    if connection.platform() == Platform::Sqlite {
        let next = "`typo3-rust snapshot list` shows older states to restore.";
        return vec![match connection.integrity_check().map_err(database_error) {
            Ok(text) if text == "ok" => good("Database", "SQLite finds no damage"),
            Ok(text) => problem(
                "Database",
                Verdict::Bad,
                format!("SQLite finds damage: {text}"),
                next,
            ),
            Err(error) => problem("Database", Verdict::Bad, error, next),
        }];
    }
    let mut checks = Vec::new();
    let version = connection.platform_server_version();
    match check_version(&connection) {
        Ok(()) => {}
        Err(error) => checks.push(problem(
            "Database",
            Verdict::Bad,
            error.message,
            "Use a newer server.",
        )),
    }
    match connection.status() {
        Ok(status) => {
            if !status.is_utf8() {
                checks.push(problem(
                    "Database",
                    Verdict::Bad,
                    format!("The character set of the database is {}, not UTF-8.", status.charset),
                    "Texts outside of it are lost. Convert the database to utf8mb4, or UTF8 on PostgreSQL.",
                ));
            }
            let modes = status.incompatible_sql_modes();
            if !modes.is_empty() {
                checks.push(problem(
                    "Database",
                    Verdict::Bad,
                    format!("SQL modes TYPO3 does not work with: {}.", modes.join(", ")),
                    "Change the setting of the server, or set the mode in DB.Connections.Default.initCommands.",
                ));
            }
            if !status.missing_rights.is_empty() {
                checks.push(problem(
                    "Database",
                    Verdict::Warning,
                    format!("The user of the database seems to lack: {}.", status.missing_rights.join(", ")),
                    "`typo3-rust update` needs them to create and change tables. Ask the administrator of the server.",
                ));
            }
            if checks.is_empty() {
                let collation = match status.collation.is_empty() {
                    true => String::new(),
                    false => format!(", {}", status.collation),
                };
                checks.push(good(
                    "Database",
                    format!("{version}, {}{collation}", status.charset),
                ));
            }
        }
        Err(error) => checks.push(problem("Database", Verdict::Bad, error.message, "")),
    }
    drop(connection);
    match differences(project) {
        Ok((changes, pending)) if changes.is_empty() && pending.is_empty() => {
            checks.push(good("Tables", "As the extensions need them"));
        }
        Ok((changes, pending)) => {
            let all: Vec<String> = changes.into_iter().chain(pending).collect();
            let more = if all.len() > 5 {
                format!(" and {} more", all.len() - 5)
            } else {
                String::new()
            };
            let first: Vec<&str> = all.iter().take(5).map(String::as_str).collect();
            checks.push(problem(
                "Tables",
                Verdict::Warning,
                format!("{}{more}.", first.join("; ")),
                "`typo3-rust update` adds what is missing. What could lose content it only names.",
            ));
        }
        Err(error) => checks.push(problem("Tables", Verdict::Bad, error, "")),
    }
    checks
}
