//! The commands and their options. Each one runs in its own module.

use std::path::{Path, PathBuf};

use clap::{Args, Parser, Subcommand, ValueEnum, ValueHint};
use clap_complete::engine::{ArgValueCandidates, CompletionCandidate};
use clap_complete::env::Shells;
use serde_json::json;
use typo3_project::event::Event;
use typo3_project::files::canonical;
use typo3_project::project::Binary;
use typo3_project::projects::{self, Entry};
use typo3_project::update::{self, Admin};
use typo3_project::{Error, Project, control, port};

use crate::ai::{self, Ai, Mcp};
use crate::help::{self, overview};
use crate::itself::{self, Itself};
use crate::make::{self, Make};
use crate::new::{self, New};
use crate::screen::center::{self, End};
use crate::ui::{self, Step};
use crate::{
    ask, check, console, convert, demo, dev, doctor, import, inspect, package,
    projects as projects_commands, snapshot,
    user::{self, User},
};

/// The version of the tool and of the TYPO3 it is based on.
pub const VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), " (TYPO3 14.3.13)");

/// All TYPO3 Rust projects on this machine
#[derive(Parser)]
#[command(name = "typo3-rust", version = VERSION, disable_help_subcommand = true)]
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
    #[arg(id = "project_directory", long = "project", value_name = "project", global = true, value_hint = ValueHint::DirPath)]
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
    /// Create a project: empty site, demo or Camino, with an extension if you like
    New(#[command(flatten)] New),
    /// Make a project from an existing one of TYPO3 (PHP), which stays as it is
    Import(#[command(flatten)] import::Import),
    /// Show all projects with their state and address
    List,
    /// Start a project in the background
    Start {
        #[arg(add = ArgValueCandidates::new(names))]
        project: Option<String>,
        /// Use this port from now on
        #[arg(long)]
        port: Option<u16>,
        /// Open the site in the browser
        #[arg(long)]
        open: bool,
    },
    /// Stop a project
    Stop {
        #[arg(add = ArgValueCandidates::new(names))]
        project: Option<String>,
        /// Stop all projects
        #[arg(long, conflicts_with = "project")]
        all: bool,
    },
    /// Stop a project and start it again
    Restart {
        #[arg(add = ArgValueCandidates::new(names))]
        project: Option<String>,
    },
    /// Open the site in the browser, and start it if needed
    Open {
        #[arg(add = ArgValueCandidates::new(names))]
        project: Option<String>,
        /// Open the backend
        #[arg(long, short)]
        backend: bool,
    },
    /// Show the log of a project
    Logs {
        #[arg(add = ArgValueCandidates::new(names))]
        project: Option<String>,
        /// How many lines
        #[arg(long, short = 'n', default_value_t = 50)]
        lines: usize,
        /// Show what follows until Ctrl+C
        #[arg(long, short)]
        follow: bool,
    },
    /// Put an existing project on the list
    Add {
        #[arg(default_value = ".", value_hint = ValueHint::DirPath)]
        directory: PathBuf,
        /// The name on the list (default: the name of the directory)
        #[arg(long)]
        name: Option<String>,
        /// The port on 127.0.0.1 (default: the next free one)
        #[arg(long)]
        port: Option<u16>,
    },
    /// Take a project off the list; its files stay
    Remove {
        #[arg(add = ArgValueCandidates::new(names))]
        project: Option<String>,
    },
    /// The hidden command that runs a project in the background
    #[command(name = control::RUN, hide = true)]
    Background { project: String },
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
        make: Option<Make>,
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
    /// Request every page of the site and say what does not work, grouped by cause
    Check(#[command(flatten)] check::Check),
    /// Save the site: database, settings and files; restore it later
    Snapshot(#[command(flatten)] snapshot::Arguments),
    /// Create the instance, or bring its extensions and database up to date
    Update {
        /// An instance without a project
        #[arg(long, value_hint = ValueHint::DirPath)]
        instance: Option<PathBuf>,
    },
    /// Manage the backend users
    User {
        #[command(subcommand)]
        user: User,
    },
    /// Check the machine and the project, and say how to repair what is wrong
    Doctor,
    /// Show the addresses of the backend and the sites
    Routes {
        /// Only those with this text
        filter: Option<String>,
        /// An instance without a project
        #[arg(long, value_hint = ValueHint::DirPath)]
        instance: Option<PathBuf>,
    },
    /// List the console commands of the extensions, or run one
    #[command(
        name = "command",
        after_help = "\
typo3-rust command                                  all commands
typo3-rust command <name> --help                    the arguments of a command
typo3-rust --project <directory> command <name>     for another project"
    )]
    Console {
        /// The name of the command and its arguments
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        command: Vec<String>,
    },
    /// Show the active configuration, without secrets
    Config {
        #[command(subcommand)]
        config: Config,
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
        /// The new directory (default: <name>-instance in the directory of the tool, or in var/ of a checkout)
        #[arg(value_hint = ValueHint::DirPath)]
        directory: Option<PathBuf>,
        /// The port on 127.0.0.1 (default: the next free one)
        #[arg(long)]
        port: Option<u16>,
        /// Start it at once
        #[arg(long)]
        start: bool,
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
    /// Update this tool
    #[command(name = "self")]
    Itself {
        #[command(subcommand)]
        itself: Itself,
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

#[derive(Subcommand)]
enum Config {
    /// Show the settings of the site, or any part of the configuration
    Show {
        /// The path of a part, such as SYS.sitename (default: what settings.yaml sets)
        path: Option<String>,
        /// An instance without a project
        #[arg(long, value_hint = ValueHint::DirPath)]
        instance: Option<PathBuf>,
    },
}

/// Whether the project can have this port from now on.
fn check_port(directory: &Path, port: u16) -> Result<(), Error> {
    let entry = projects::at(directory)?;
    let status = match &entry {
        Some(entry) => control::status(&entry.name)?,
        None => None,
    };
    match (entry, status) {
        (Some(entry), Some(status)) if status.port != port => {
            let message = format!("`{}` runs on port {}.", entry.name, status.port);
            Err(Error::new(message)
                .next(format!("Stop it first: `typo3-rust stop {}`", entry.name)))
        }
        (_, Some(_)) => Ok(()),
        _ => port::require_free(port, "typo3-rust start"),
    }
}

/// The names of all projects for the completion.
fn names() -> Vec<CompletionCandidate> {
    let entries = projects::list().unwrap_or_default().into_iter();
    entries
        .map(|entry| CompletionCandidate::new(entry.name))
        .collect()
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
            // The name of a project works, too
            Some(project) => match projects::list()
                .ok()?
                .into_iter()
                .find(|entry| project.as_os_str() == entry.name.as_str() && !project.is_dir())
            {
                Some(entry) => Some(entry.directory),
                None => Some(project.clone()),
            },
            None => typo3_project::project::root(Path::new(".")),
        }
    }

    /// The project with this name, or the one of the options. One that is not on the list yet is put
    /// there.
    pub fn entry(&self, project: Option<&str>, port: Option<u16>) -> Result<Entry, Error> {
        let directory = match project {
            Some(project) => projects::find(project)?.directory,
            None => self.root().ok_or_else(|| {
                Error::new("There is no project here.")
                    .next("Name one from `typo3-rust list`, or create one with `typo3-rust new`.")
            })?,
        };
        if directory.exists() {
            if let Some(port) = port {
                check_port(&directory, port)?;
            }
            return projects::add(&directory, None, port);
        }
        projects::find(project.unwrap_or_default())
    }

    /// Like `entry()`, for a project that has to be on the list already.
    pub fn known(&self, project: Option<&str>) -> Result<Entry, Error> {
        if let Some(project) = project {
            return projects::find(project);
        }
        let root = self.root();
        let entry = root.map(|root| projects::at(&root)).transpose()?.flatten();
        entry.ok_or_else(|| {
            Error::new("There is no project from the list here.")
                .next("Name one from `typo3-rust list`.")
        })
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
                .next("`typo3-rust new` creates one, `typo3-rust list` shows those you have.")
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
        return nothing(&context);
    };
    match command {
        Command::Help { command } if command.is_empty() => {
            println!("{}", overview(ui::ui().out));
            Ok(())
        }
        Command::Help { command } => explain(&command),
        Command::Make { make } => make::run(make, &context),
        Command::NewExtension { directory } => make::run(Some(Make::sample(&directory)), &context),
        Command::New(new) => new::run(new, &context),
        Command::Import(arguments) => import::run(arguments, &context),
        Command::List => projects_commands::list(),
        Command::Start {
            project,
            port,
            open,
        } => projects_commands::run_start(&context.entry(project.as_deref(), port)?, open),
        Command::Stop { all: true, .. } => projects_commands::run_stop(&projects::list()?),
        Command::Stop { project, .. } => {
            projects_commands::run_stop(&[context.known(project.as_deref())?])
        }
        Command::Restart { project } => {
            let entry = context.entry(project.as_deref(), None)?;
            entry.require()?;
            control::stop(&entry.name)?;
            projects_commands::run_start(&entry, false)
        }
        Command::Open { project, backend } => {
            projects_commands::run_open(&context.entry(project.as_deref(), None)?, backend)
        }
        Command::Logs {
            project,
            lines,
            follow,
        } => projects_commands::run_logs(&context.known(project.as_deref())?, lines, follow),
        Command::Add {
            directory,
            name,
            port,
        } => projects_commands::run_add(&directory, name.as_deref(), port),
        Command::Remove { project } => {
            projects_commands::run_remove(&context.known(project.as_deref())?)
        }
        Command::Background { project } => dev::background(&project),
        Command::Dev { port, instance } => {
            if instance.is_some() {
                let project = context.project(instance.as_deref())?;
                return dev::run(project, None, port.unwrap_or(port::FIRST));
            }
            let entry = context.entry(None, port)?;
            entry.require()?;
            let project = Project::open(&entry.directory, context.repository()?)?;
            dev::run(project, Some(&entry), entry.port)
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
        Command::Check(arguments) => check::run(arguments, &context),
        Command::Snapshot(arguments) => snapshot::run(arguments, &context),
        Command::Update { instance } => update(&context.project(instance.as_deref())?),
        Command::User { user } => user::run(user, &context),
        Command::Doctor => doctor::run(&context),
        Command::Routes { filter, instance } => {
            let project = context.project(instance.as_deref())?;
            inspect::routes(&project, filter.as_deref())
        }
        Command::Console { command } => {
            std::process::exit(console::run(&context, &command)?.into())
        }
        Command::Config {
            config: Config::Show { path, instance },
        } => inspect::config(&context.project(instance.as_deref())?, path.as_deref()),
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
            // Without own Rust code this program is the server, unless it is a slow debug build
            let binary = if !project.has_code() && (debug || !cfg!(debug_assertions)) {
                std::env::current_exe().map_err(|error| Error::new(error.to_string()))?
            } else {
                let step = Step::start("Building the server");
                let binary = project.build(Binary::Site, !debug, &|event| match event {
                    Event::Compiling { name, done, total } => {
                        step.update(&format!("{} `{name}`", ui::bar(done, total)));
                    }
                    Event::Note { text } => ui::note(&text),
                    _ => {}
                })?;
                step.done("Built the server");
                binary
            };
            Ok(package::write(&project, &binary, &output)?)
        }
        Command::Demo {
            name,
            directory,
            port,
            start,
        } => demo::create(name, directory, context.repository()?, port, start),
        Command::Mcp(options) => ai::mcp(options, &context),
        Command::Ai { ai } => ai::run(ai, &context),
        Command::Serve {
            instance,
            listen,
            extensions,
        } => serve(&context, &instance, listen, extensions),
        Command::Itself { itself } => itself::run(itself),
        Command::Completions { shell } => completions(shell),
    }
}

/// `typo3-rust` without a command: the control center, or a project in an empty directory.
fn nothing(context: &Context) -> Result<(), Error> {
    let is_empty = std::fs::read_dir(".").is_ok_and(|mut entries| entries.next().is_none());
    if !dev::has_screen() {
        println!("{}", overview(ui::ui().out));
        if is_empty {
            ui::next("`typo3-rust new .` creates a project in this empty directory.");
        }
        return Ok(());
    }
    if is_empty {
        let session = ask::Session::start()?;
        if ask::yes_or_no("This directory is empty. Create a project here?", true)? {
            return new::run_in(session, New::default(), context);
        }
    }
    let mut chosen = match context.root() {
        Some(root) => projects::at(&root)?.map(|entry| entry.name),
        None => None,
    };
    while let End::New = center::run(chosen.as_deref())? {
        match new::run(New::default(), context) {
            Ok(()) => {}
            Err(error) if error.message == ask::CANCELLED => ui::note(ask::CANCELLED),
            Err(error) => ui::error(&error),
        }
        // The generated password is above
        ask::pause("Enter goes back to the control center")?;
        chosen = None;
    }
    Ok(())
}

fn explain(names: &[String]) -> Result<(), Error> {
    let text = help::command(ui::ui().out, names)?;
    println!("{text}");
    Ok(())
}

/// An error if the project cannot be used, a warning if its database is out of date.
fn check(project: &Project) -> Result<(), Error> {
    if let Some(message) = project.check()? {
        ui::warning(&message);
    }
    Ok(())
}

/// Creates the instance, or updates it, and says so.
pub fn update(project: &Project) -> Result<(), Error> {
    let created = match project.has_instance() {
        false => create_instance(project)?,
        true => {
            let step = Step::start("Updating the instance");
            let created = update::update(project, &ui::note)?;
            match ui::ui().animate {
                true => step.done("The instance is up to date"),
                // Without a change nothing is said
                false => drop(step),
            }
            created
        }
    };
    if let Some(admin) = &created {
        show_login(admin);
    }
    let login = created.map(|admin| json!({"user": admin.user, "password": admin.password}));
    let instance = &project.instance;
    ui::result(json!({"instance": instance, "created": login}), "");
    Ok(())
}

/// Creates the instance with a generated password. `None` if another command was faster.
pub fn create_instance(project: &Project) -> Result<Option<Admin>, Error> {
    let step = Step::start("Creating the instance");
    let created = update::update(project, &ui::note)?;
    step.done(&format!("Created `{}`", project.instance.display()));
    Ok(created)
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
