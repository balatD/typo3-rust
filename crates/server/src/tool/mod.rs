//! The tools for developers: extensions, development server, package.

mod convert;
mod demo;
mod dev;
mod make;
mod new_extension;
mod package;
mod project;
mod requests;
mod snapshot;

use std::path::{Path, PathBuf};

use project::{Binary, Project};
use typo3_server::Config;

const USAGE: &str = "\
usage: typo3-rust <command> [options]

  new-extension <directory>   create an extension with a plugin and add it to typo3-rust.json
  make <extension|sitepackage|plugin|module|content> [<name>] [--<question> <answer>]
                              add files with a test to the project; `make <what> --help` lists the questions
  convert <directory> [--force]
                              translate the PHP configuration of an extension to YAML (in Docker);
                              --force replaces YAML files that exist
  snapshot                    create the instance, or update its extensions and database
  dev [--port 8080]           the same, then serve on 127.0.0.1, reload on changes, rebuild Rust code
  test                        run the tests of the extensions
  package [--output <directory>] [--debug]
                              write a directory and an archive that run without this checkout
  demo <demo|camino> [<directory>]
                              create a demo instance (default: var/<name>-instance of the checkout)

  --project <directory>       the directory with typo3-rust.json (default: the current one)
  --instance <directory>      snapshot, dev, package: this instance, without a project
  --repository <checkout>     the checkout of TYPO3 Rust (default: the one this binary is from)

Without a command: typo3-rust --instance <directory> [--listen 127.0.0.1:8080]";

/// The options of all commands.
#[derive(Default)]
struct Arguments {
    directory: Option<PathBuf>,
    demo: Option<String>,
    project: Option<PathBuf>,
    instance: Option<PathBuf>,
    repository: Option<PathBuf>,
    output: Option<PathBuf>,
    port: Option<u16>,
    debug: bool,
    force: bool,
}

impl Arguments {
    fn parse(command: &str, arguments: Vec<String>) -> Result<Self, String> {
        let mut parsed = Self::default();
        let mut arguments = arguments.into_iter();
        while let Some(argument) = arguments.next() {
            let mut value = || arguments.next().map(PathBuf::from).ok_or(USAGE);
            match (command, argument.as_str()) {
                (_, "--project") => parsed.project = Some(value()?),
                (_, "--repository") => parsed.repository = Some(value()?),
                ("snapshot" | "dev" | "package", "--instance") => parsed.instance = Some(value()?),
                ("package", "--output") => parsed.output = Some(value()?),
                ("package", "--debug") => parsed.debug = true,
                ("dev", "--port") => {
                    let port = value()?.to_string_lossy().parse();
                    parsed.port = Some(port.map_err(|_| USAGE)?);
                }
                ("demo", _) if parsed.demo.is_none() && !argument.starts_with('-') => {
                    parsed.demo = Some(argument);
                }
                ("convert", "--force") => parsed.force = true,
                ("new-extension" | "demo" | "convert", _)
                    if parsed.directory.is_none() && !argument.starts_with('-') =>
                {
                    parsed.directory = Some(PathBuf::from(argument));
                }
                _ => return Err(USAGE.into()),
            }
        }
        Ok(parsed)
    }
}

pub fn run(command: &str, arguments: Vec<String>) -> Result<(), String> {
    if command == "help" {
        println!("{USAGE}");
        return Ok(());
    }
    if ![
        "new-extension",
        "make",
        "convert",
        "snapshot",
        "dev",
        "test",
        "package",
        "demo",
    ]
    .contains(&command)
    {
        return Err(USAGE.into());
    }
    if command == "make" {
        return run_make(arguments);
    }
    let arguments = Arguments::parse(command, arguments)?;
    let repository = canonical(
        &arguments
            .repository
            .clone()
            .unwrap_or_else(Config::default_repository),
    )?;
    let directory = arguments.project.clone().unwrap_or_else(|| ".".into());
    if command == "new-extension" {
        let target = arguments.directory.ok_or(USAGE)?;
        return new_extension::create(&target, &directory, &repository);
    }
    if command == "demo" {
        return demo::create(
            &arguments.demo.ok_or(USAGE)?,
            arguments.directory,
            repository,
        );
    }
    if command == "convert" {
        let extension = arguments.directory.ok_or(USAGE)?;
        return convert::run(&extension, &directory, &repository, arguments.force);
    }
    let project = match &arguments.instance {
        Some(instance) if arguments.project.is_none() => Project::of_instance(instance, repository),
        _ => Project::load(&directory, arguments.instance.as_deref(), repository),
    }?;
    match command {
        "snapshot" => return snapshot::update(&project),
        "dev" => return dev::run(&project, arguments.port.unwrap_or(8080)),
        _ => {}
    }
    if let Some(message) = project.check()? {
        eprintln!("WARNING: {message}");
    }
    match command {
        "test" => project.test(),
        _ => {
            let output = arguments
                .output
                .unwrap_or_else(|| project.directory.join("package"));
            if output.exists() {
                return Err(format!(
                    "{} exists; remove it first, it may hold the data of a running instance",
                    output.display()
                ));
            }
            let binary = project.build(Binary::Site, !arguments.debug)?;
            package::write(&project, &binary, &output)
        }
    }
}

/// `make <what> [<answer to the first question>] [--<question> <answer>]`.
fn run_make(arguments: Vec<String>) -> Result<(), String> {
    let mut arguments = arguments.into_iter();
    let what = arguments.next().unwrap_or_default();
    let skeleton = make::Skeleton::parse(&what).ok_or_else(|| {
        let list = make::Skeleton::ALL
            .map(|skeleton| format!("  make {:12} {}", skeleton.name(), skeleton.description()));
        format!("What to make:\n{}", list.join("\n"))
    })?;
    let mut project = PathBuf::from(".");
    let mut repository = Config::default_repository();
    let mut answers = make::Answers::new();
    let mut is_help = false;
    let mut first = None;
    while let Some(argument) = arguments.next() {
        if argument == "--help" {
            is_help = true;
            continue;
        }
        let Some(name) = argument.strip_prefix("--") else {
            if first.replace(argument.clone()).is_some() {
                return Err(format!(
                    "make {what} takes one name, not also \"{argument}\"."
                ));
            }
            continue;
        };
        let value = arguments.next().ok_or(format!("--{name} needs a value."))?;
        match name {
            "project" => project = value.into(),
            "repository" => repository = value.into(),
            _ => {
                answers.insert(name.into(), value);
            }
        }
    }
    let questions = make::questions(skeleton, &project, &answers)?;
    if is_help {
        println!("make {what}: {}\n", skeleton.description());
        for question in questions {
            let default = question.default.map(|text| format!(" (default: {text})"));
            println!(
                "  --{:10} {}{}",
                question.name,
                question.help,
                default.unwrap_or_default()
            );
        }
        return Ok(());
    }
    if let Some(answer) = first {
        answers.insert(questions[0].name.into(), answer);
    }
    let made = make::make(skeleton, &project, &canonical(&repository)?, &answers)?;
    for (what, files) in [
        ("created", &made.created),
        ("changed", &made.changed),
        ("removed", &made.removed),
    ] {
        for file in files {
            println!("{what} {}", file.display());
        }
    }
    for addition in &made.by_hand {
        println!(
            "\nTo do by hand in {}, because {}:\n\n{}",
            addition.file.display(),
            addition.reason,
            addition.text
        );
    }
    println!("\nNext:");
    for step in &made.next {
        println!("- {step}");
    }
    Ok(())
}

fn canonical(path: &Path) -> Result<PathBuf, String> {
    path.canonicalize().map_err(failed(path))
}

fn failed(path: &Path) -> impl Fn(std::io::Error) -> String {
    move |error| format!("{}: {error}", path.display())
}

/// Copies a directory without the entries `skip` names by their path below it. Symbolic links are
/// followed as long as they stay below `from`, so that nothing else ends up in a copy.
fn copy_directory(from: &Path, to: &Path, skip: &dyn Fn(&Path) -> bool) -> Result<(), String> {
    fn copy(
        root: &Path,
        relative: &Path,
        to: &Path,
        skip: &dyn Fn(&Path) -> bool,
    ) -> Result<(), String> {
        let from = root.join(relative);
        std::fs::create_dir_all(to).map_err(failed(to))?;
        for entry in std::fs::read_dir(&from).map_err(failed(&from))? {
            let name = entry.map_err(failed(&from))?.file_name();
            let relative = relative.join(&name);
            if skip(&relative) {
                continue;
            }
            let source = root.join(&relative);
            if !source
                .canonicalize()
                .is_ok_and(|path| path.starts_with(root))
            {
                eprintln!("{}: link to another directory, left out", source.display());
                continue;
            }
            let target = to.join(&name);
            if source.is_dir() {
                copy(root, &relative, &target, skip)?;
            } else {
                std::fs::copy(&source, &target).map_err(failed(&source))?;
            }
        }
        Ok(())
    }
    copy(&canonical(from)?, Path::new(""), to, skip)
}
