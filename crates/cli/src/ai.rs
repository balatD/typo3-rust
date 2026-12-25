//! `typo3-rust mcp` and `typo3-rust ai install`: the access of AI assistants.

use std::io::Write;
use std::path::{Path, PathBuf};

use clap::{Args, Subcommand, ValueEnum, ValueHint};
use typo3_mcp::install::{self, Access, Client};
use typo3_project::{Error, Project};

use crate::command::Context;
use crate::{make, ui};

#[derive(Args)]
pub struct Mcp {
    /// A project the server may use, more than once possible (default: the one of the directory)
    #[arg(value_hint = ValueHint::DirPath)]
    projects: Vec<PathBuf>,
    #[command(flatten)]
    access: AccessOptions,
}

#[derive(Args)]
struct AccessOptions {
    /// Offer tools that change the project: skeletons, updates, tests, and records with --user
    #[arg(long)]
    allow_write: bool,
    /// The backend user whose rights apply when records are changed, better no administrator
    #[arg(long, requires = "allow_write", value_name = "NAME")]
    user: Option<String>,
}

#[derive(Subcommand)]
pub enum Ai {
    /// Register the server in this project and add skills and a guide for assistants
    Install {
        /// The program to set up, more than once possible (default: claude)
        #[arg(long = "for", value_enum, value_name = "PROGRAM")]
        clients: Vec<Program>,
        /// Only the skills, for all projects of the user
        #[arg(long, conflicts_with_all = ["allow_write", "user"])]
        global: bool,
        #[command(flatten)]
        access: AccessOptions,
    },
}

#[derive(Clone, Copy, ValueEnum)]
pub enum Program {
    Claude,
    Cursor,
    Vscode,
    Codex,
}

impl From<Program> for Client {
    fn from(program: Program) -> Self {
        match program {
            Program::Claude => Self::Claude,
            Program::Cursor => Self::Cursor,
            Program::Vscode => Self::Vscode,
            Program::Codex => Self::Codex,
        }
    }
}

/// Runs the server. Standard output belongs to the protocol from here on.
pub fn mcp(options: Mcp, context: &Context) -> Result<(), Error> {
    let repository = context.repository()?;
    let projects = match options.projects.is_empty() {
        true => vec![context.project(None)?],
        false => options
            .projects
            .iter()
            .map(|directory| {
                let root = typo3_project::project::root(directory).ok_or_else(|| {
                    Error::new(format!("There is no project in {}.", directory.display()))
                })?;
                Ok(Project::open(&root, repository.clone())?)
            })
            .collect::<Result<_, Error>>()?,
    };
    typo3_mcp::serve(typo3_mcp::Options {
        projects,
        repository,
        allow_write: options.access.allow_write,
        user: options.access.user,
        tool: std::env::current_exe().map_err(|error| Error::new(error.to_string()))?,
    })
}

pub fn run(ai: Ai, context: &Context) -> Result<(), Error> {
    let Ai::Install {
        clients,
        global,
        access,
    } = ai;
    let mut clients: Vec<Client> = clients.into_iter().map(Client::from).collect();
    if clients.is_empty() {
        clients.push(Client::Claude);
    }
    let names: Vec<&str> = clients.iter().map(|client| client.title()).collect();
    let names = names.join(", ");
    let (made, root) = if global {
        let home = std::env::var_os("HOME").filter(|home| !home.is_empty());
        let home = PathBuf::from(home.ok_or("HOME is not set.")?);
        confirm(&format!(
            "Add the skills for {names} to `{}`, for all your projects?",
            home.display()
        ))?;
        (install::user(&home, &clients)?, home)
    } else {
        let root = context.project(None)?.directory;
        confirm(&format!(
            "Set up `{}` for {names}? Existing files are only extended.",
            root.display()
        ))?;
        let access = Access {
            allow_write: access.allow_write,
            user: access.user,
        };
        (install::project(&root, &clients, &access)?, root)
    };
    if made.created.is_empty() && made.changed.is_empty() && made.by_hand.is_empty() {
        ui::done("Everything is there already");
    }
    make::report(&made, &root, Path::new(""));
    Ok(())
}

/// Nothing is written without an answer or `--yes`.
fn confirm(question: &str) -> Result<(), Error> {
    let ui = ui::ui();
    if ui.yes {
        return Ok(());
    }
    if !ui.interactive {
        return Err(
            Error::new("This writes files and needs an answer.").next("`--yes` answers it.")
        );
    }
    eprint!("  {} [y/N] ", ui.err.text(question));
    let _ = std::io::stderr().flush();
    let mut answer = String::new();
    let _ = std::io::stdin().read_line(&mut answer);
    match ["y", "yes"].contains(&answer.trim().to_lowercase().as_str()) {
        true => Ok(()),
        false => Err(Error::new("Nothing was changed.")),
    }
}
