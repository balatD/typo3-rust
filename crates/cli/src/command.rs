//! The commands and their options. Each one runs in its own module.

use std::path::{Path, PathBuf};

use clap::{Args, Parser, Subcommand, ValueEnum, ValueHint};
use clap_complete::env::Shells;
use serde_json::json;
use typo3_project::Error;
use typo3_project::files::canonical;
use typo3_project::project::{Binary, Project};
use typo3_project::update::{self, Admin};

use crate::ai::{self, Ai, Mcp};
use crate::help::{STYLES, overview};
use crate::make::{self, Make};
use crate::ui::{self, Step};
use crate::{convert, demo, dev, package};

/// All TYPO3 Rust projects on this machine
#[derive(Parser)]
#[command(name = "typo3-rust", version, styles = STYLES, disable_help_subcommand = true)]
pub struct Cli {
    #[command(flatten)]
    global: Global,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Args)]
#[command(next_help_heading = "Every command")]
struct Global {
    /// The directory of the project, instead of the current one
    #[arg(long, global = true, value_hint = ValueHint::DirPath)]
    project: Option<PathBuf>,
    /// Write the result as JSON
    #[arg(long, global = true)]
    json: bool,
    /// Answer questions with yes
    #[arg(long, short, global = true)]
    yes: bool,
    /// No spinners and other animations
    #[arg(long, global = true)]
    no_animation: bool,
    /// The checkout of TYPO3 Rust, instead of the one this tool is from
    #[arg(long, global = true, hide = true, value_hint = ValueHint::DirPath)]
    repository: Option<PathBuf>,
}

#[derive(Subcommand)]
enum Command {
    /// Run the project here: reload on changes, rebuild Rust code
    Dev {
        /// The port on 127.0.0.1
        #[arg(long)]
        port: Option<u16>,
        /// An instance without a project
        #[arg(long, value_hint = ValueHint::DirPath)]
        instance: Option<PathBuf>,
    },
    /// Add an extension or parts of one to the project
    Make {
        #[command(subcommand)]
        make: Make,
    },
    /// The old name of `make extension`
    #[command(hide = true)]
    NewExtension { directory: PathBuf },
    /// Run the tests of the extensions
    Test,
    /// Translate the PHP configuration of an extension to YAML
    Convert {
        /// The directory of the extension
        #[arg(value_hint = ValueHint::DirPath)]
        directory: PathBuf,
        /// Replace YAML files that exist
        #[arg(long)]
        force: bool,
    },
    /// Create the instance, or bring its extensions and database up to date
    Update {
        /// An instance without a project
        #[arg(long, value_hint = ValueHint::DirPath)]
        instance: Option<PathBuf>,
    },
    /// Write a directory and an archive that run without this tool
    Package {
        /// The new directory (default: package)
        #[arg(long, value_hint = ValueHint::DirPath)]
        output: Option<PathBuf>,
        /// Build faster, run slower
        #[arg(long)]
        debug: bool,
        /// An instance without a project
        #[arg(long, value_hint = ValueHint::DirPath)]
        instance: Option<PathBuf>,
    },
    /// Create a demo with content
    Demo {
        name: demo::Name,
        /// The new directory (default: var/<name>-instance of the checkout)
        #[arg(value_hint = ValueHint::DirPath)]
        directory: Option<PathBuf>,
    },
    /// The server for AI assistants, on standard input and output
    Mcp(Mcp),
    /// Set up AI assistants for this project
    Ai {
        #[command(subcommand)]
        ai: Ai,
    },
    /// Run the plain server for one instance
    Serve {
        #[arg(long, value_hint = ValueHint::DirPath)]
        instance: PathBuf,
        /// Address and port
        #[arg(long, default_value = "127.0.0.1:8080")]
        listen: String,
        /// The directory with the extensions of a project
        #[arg(long, value_hint = ValueHint::DirPath)]
        extensions: Option<PathBuf>,
    },
    /// Print the script for tab completion
    #[command(after_help = "\
Fish:  typo3-rust completions fish > ~/.config/fish/completions/typo3-rust.fish
Zsh:   source <(typo3-rust completions zsh)     in ~/.zshrc, after compinit
Bash:  source <(typo3-rust completions bash)    in ~/.bashrc")]
    Completions { shell: Shell },
    /// List all commands, or explain one
    Help { command: Vec<String> },
}

#[derive(Clone, Copy, ValueEnum)]
enum Shell {
    Fish,
    Zsh,
    Bash,
}

/// What the global options say.
pub struct Context {
    project: Option<PathBuf>,
    repository: Option<PathBuf>,
}

impl Context {
    pub fn repository(&self) -> Result<PathBuf, Error> {
        typo3_project::repository(self.repository.as_deref())
    }

    /// The directory of the project, if there is one.
    pub fn root(&self) -> Option<PathBuf> {
        match &self.project {
            Some(directory) => Some(directory.clone()),
            None => typo3_project::project::root(Path::new(".")),
        }
    }

    /// The project of the options, or an instance without one.
    pub fn project(&self, instance: Option<&Path>) -> Result<Project, Error> {
        let repository = self.repository()?;
        if self.project.is_none()
            && let Some(instance) = instance
        {
            return Ok(Project::of_instance(instance, repository)?);
        }
        let root = self.root().ok_or_else(|| {
            Error::new("There is no project here.")
                .next("`typo3-rust make extension packages/my_extension` starts one.")
        })?;
        Ok(match instance {
            Some(_) => Project::load(&root, instance, repository)?,
            None => Project::open(&root, repository)?,
        })
    }
}

pub fn run(cli: Cli) -> Result<(), Error> {
    let context = Context {
        project: cli.global.project,
        repository: cli.global.repository,
    };
    let Some(command) = cli.command else {
        println!("{}", overview(ui::ui().out));
        return Ok(());
    };
    match command {
        Command::Help { command } if command.is_empty() => {
            println!("{}", overview(ui::ui().out));
            Ok(())
        }
        Command::Help { command } => explain(&command),
        Command::Make { make } => make::run(make, &context),
        Command::NewExtension { directory } => make::run(Make::sample(&directory), &context),
        Command::Dev { port, instance } => {
            let project = context.project(instance.as_deref())?;
            dev::run(&project, port.unwrap_or(8080))
        }
        Command::Test => {
            let project = context.project(None)?;
            check(&project)?;
            Ok(project.test(&ui::note)?)
        }
        Command::Convert { directory, force } => {
            let project = context.root().unwrap_or_else(|| ".".into());
            Ok(convert::run(
                &directory,
                &project,
                &context.repository()?,
                force,
            )?)
        }
        Command::Update { instance } => update(&context.project(instance.as_deref())?),
        Command::Package {
            output,
            debug,
            instance,
        } => {
            let project = context.project(instance.as_deref())?;
            check(&project)?;
            let output = output.unwrap_or_else(|| match instance {
                Some(_) => "package".into(),
                None => project.directory.join("package"),
            });
            if output.exists() {
                let message = format!("{} exists.", output.display());
                return Err(Error::new(message).next(
                    "Remove it first, or choose another directory with `--output`. It may hold the data of a running instance.",
                ));
            }
            let binary = project.build(Binary::Site, !debug)?;
            Ok(package::write(&project, &binary, &output)?)
        }
        Command::Demo { name, directory } => {
            Ok(demo::create(name, directory, context.repository()?)?)
        }
        Command::Mcp(options) => ai::mcp(options, &context),
        Command::Ai { ai } => ai::run(ai, &context),
        Command::Serve {
            instance,
            listen,
            extensions,
        } => serve(&context, &instance, listen, extensions),
        Command::Completions { shell } => completions(shell),
    }
}

fn explain(names: &[String]) -> Result<(), Error> {
    let mut command = <Cli as clap::CommandFactory>::command();
    // The global options reach the commands only then
    command.build();
    let mut found = &mut command;
    for name in names {
        found = found.find_subcommand_mut(name).ok_or_else(|| {
            Error::new(format!("There is no command `{name}`."))
                .next("`typo3-rust help` lists all commands.")
        })?;
    }
    found
        .print_help()
        .map_err(|error| Error::new(error.to_string()))
}

/// An error if the project cannot be used, a warning if its database is out of date.
fn check(project: &Project) -> Result<(), Error> {
    if let Some(message) = project.check()? {
        ui::warning(&message);
    }
    Ok(())
}

/// Creates or updates the instance and says so.
pub fn update(project: &Project) -> Result<(), Error> {
    let is_new = !project.has_instance();
    let step = Step::start(match is_new {
        true => "Creating the instance",
        false => "Updating the instance",
    });
    let created = update::update(project, &ui::note)?;
    match &created {
        Some(admin) => {
            step.done(&format!("Created `{}`", project.instance.display()));
            show_login(admin);
        }
        // Without a change nothing is said
        None if ui::ui().animate => step.done("The instance is up to date"),
        None => drop(step),
    }
    let login = created.map(|admin| json!({"user": admin.user, "password": admin.password}));
    let instance = &project.instance;
    ui::result(json!({"instance": instance, "created": login}), "");
    Ok(())
}

/// The only time the password can be read.
pub fn show_login(admin: &Admin) {
    let Admin { user, password } = admin;
    ui::next(&format!(
        "Log in as `{user}` with the password `{password}`. It is shown only now."
    ));
}

fn serve(
    context: &Context,
    instance: &Path,
    listen: String,
    extensions: Option<PathBuf>,
) -> Result<(), Error> {
    let options = typo3_server::Options {
        config: typo3_server::Config {
            instance: canonical(instance)?,
            repository: context.repository()?,
            extensions: extensions.unwrap_or_else(|| instance.join("extensions")),
            register: |_| {},
        },
        listen,
    };
    Ok(options.serve()?)
}

fn completions(shell: Shell) -> Result<(), Error> {
    let name = match shell {
        Shell::Fish => "fish",
        Shell::Zsh => "zsh",
        Shell::Bash => "bash",
    };
    let shells = Shells::builtins();
    let script = shells.completer(name).ok_or("The shell is unknown.")?;
    let tool = "typo3-rust";
    script
        .write_registration(crate::COMPLETE, tool, tool, tool, &mut std::io::stdout())
        .map_err(|error| Error::new(error.to_string()))
}
