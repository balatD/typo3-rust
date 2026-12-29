//! `typo3-rust import`: a project of TYPO3 (PHP) as a project of TYPO3 Rust.

use std::path::{Path, PathBuf};

use clap::{Args, ValueHint};
use serde_json::json;
use typo3_project::files::canonical;
use typo3_project::import::run::{Options, run as import};
use typo3_project::import::settings::Source;
use typo3_project::import::{Severity, report};
use typo3_project::projects;
use typo3_project::{Error, port};

use crate::command::Context;
use crate::new::{IGNORED, ServerOptions, check_reserved, expand, server_questions};
use crate::ui::{self, Step, ui};
use crate::{ask, projects as commands};

#[derive(Args)]
pub struct Import {
    /// The project of TYPO3: the directory with composer.json, or in classic mode with typo3conf/
    #[arg(value_hint = ValueHint::DirPath)]
    project: PathBuf,
    /// The new directory (default: beside the project, with -rust at the end of its name)
    #[arg(value_hint = ValueHint::DirPath)]
    directory: Option<PathBuf>,
    /// Only say what would be taken over; nothing is written
    #[arg(long)]
    check: bool,
    /// A dump of the database instead of the database: mysqldump, mariadb-dump, ddev export-db
    #[arg(long, value_hint = ValueHint::FilePath)]
    dump: Option<PathBuf>,
    /// The host of the project's database as it is reached from here
    #[arg(long, conflicts_with = "dump")]
    source_host: Option<String>,
    /// The port of the project's database as it is reached from here
    #[arg(long, conflicts_with = "dump")]
    source_port: Option<u16>,
    /// The name of the project's database, if it is another one than in the settings
    #[arg(long, conflicts_with = "dump")]
    source_name: Option<String>,
    /// The user for the project's database, who only needs to read
    #[arg(long, conflicts_with = "dump")]
    source_user: Option<String>,
    /// The environment variable with the password for the project's database
    #[arg(long, conflicts_with = "dump")]
    source_password_env: Option<String>,
    /// A directory outside of the project that may be read, such as a shared fileadmin
    #[arg(long, value_hint = ValueHint::DirPath)]
    outside: Vec<PathBuf>,
    /// Write the password of the mail server into settings.yaml, instead of an environment variable
    #[arg(long)]
    keep_passwords: bool,
    /// The port on 127.0.0.1 (default: the next free one)
    #[arg(long)]
    port: Option<u16>,
    /// Only create the project
    #[arg(long)]
    no_start: bool,
    #[command(flatten)]
    server: ServerOptions,
}

/// "shop" becomes "shop-rust" beside it.
fn default_directory(project: &Path) -> Result<PathBuf, Error> {
    let project = canonical(project)?;
    let name = project.file_name().unwrap_or_default().to_string_lossy();
    Ok(project.with_file_name(format!("{name}-rust")))
}

pub fn run(arguments: Import, context: &Context) -> Result<(), Error> {
    let repository = context.repository()?;
    let project = expand(&arguments.project.to_string_lossy());
    let directory = match &arguments.directory {
        Some(directory) => directory.clone(),
        None => default_directory(&project)?,
    };
    if let Some(port) = arguments.port {
        port::require_free(port, "typo3-rust import")?;
        check_reserved(port)?;
    }
    let is_asked =
        ui().interactive && !ui().yes && !arguments.check && arguments.server.database.is_some();
    let server = match is_asked {
        true => {
            let _session = ask::Session::start()?;
            let server = server_questions(&arguments.server, &directory)?;
            ask::outro("Here we go")?;
            server
        }
        false => arguments.server.server(&directory),
    };
    let options = Options {
        source: project,
        directory: (!arguments.check).then(|| directory.clone()),
        server,
        with_tables: arguments.server.database_with_tables,
        dump: arguments.dump,
        database: Source {
            host: arguments.source_host,
            port: arguments.source_port,
            user: arguments.source_user,
            password_env: arguments.source_password_env,
            name: arguments.source_name,
        },
        outside: arguments.outside,
        keep_passwords: arguments.keep_passwords,
        ignored: IGNORED,
    };
    let step = Step::start(match arguments.check {
        true => "Reading the project",
        false => "Importing the project",
    });
    let imported = import(
        &options,
        &repository,
        &|text| step.update(text),
        &mut |_| Ok(()),
    )?;
    step.done(match arguments.check {
        true => "Read the project, nothing was written",
        false => "Imported the project, the original is as before",
    });
    let text = report::text(&imported.found, &imported.findings);
    let mut result = json!({
        "source": imported.found.root,
        "version": imported.found.version,
        "findings": imported.findings,
    });
    if arguments.check {
        ui::result(result, &text);
        return Ok(());
    }
    let entry = projects::add(&directory, None, arguments.port)?;
    if !arguments.no_start {
        commands::start(&entry)?;
        commands::addresses(&entry);
    }
    if imported.findings.has(Severity::Decision) {
        ui::next("The list below says what to decide or to do.");
    }
    result["name"] = entry.name.as_str().into();
    result["directory"] = json!(entry.directory);
    result["url"] = entry.url().into();
    ui::result(result, &text);
    Ok(())
}
