//! The command line of the server.

use std::path::PathBuf;
use std::process::ExitCode;

use crate::environment::EXTENSIONS_FILE;
use crate::{Config, Registration, command, pages, serve};

const USAGE: &str = "usage: typo3-rust --instance <directory> [--listen 127.0.0.1:8080] [--repository <checkout>] [--extensions <directory>]";

const OPTIONS: [&str; 4] = ["--instance", "--listen", "--repository", "--extensions"];

/// The options of a server. Without them it serves the package its binary lies in.
pub struct Options {
    pub config: Config,
    pub listen: String,
}

impl Options {
    pub fn parse(
        arguments: impl IntoIterator<Item = String>,
        register: fn(&mut Registration),
    ) -> Result<Self, String> {
        let package = std::env::current_exe()
            .ok()
            .and_then(|binary| Some(binary.canonicalize().ok()?.parent()?.to_path_buf()))
            .filter(|directory| {
                [EXTENSIONS_FILE, "instance.json"]
                    .iter()
                    .any(|file| directory.join("instance").join(file).is_file())
            });
        let packaged = |name: &str| package.as_ref().map(|directory| directory.join(name));
        let mut instance = packaged("instance");
        let mut repository = packaged("repository").unwrap_or_else(Config::default_repository);
        let mut extensions = packaged("extensions");
        let mut listen = "127.0.0.1:8080".to_string();
        let mut arguments = arguments.into_iter();
        while let Some(argument) = arguments.next() {
            match (argument.as_str(), arguments.next()) {
                ("--instance", Some(value)) => instance = Some(PathBuf::from(value)),
                ("--listen", Some(value)) => listen = value,
                ("--repository", Some(value)) => repository = PathBuf::from(value),
                ("--extensions", Some(value)) => extensions = Some(PathBuf::from(value)),
                _ => return Err(USAGE.into()),
            }
        }
        let instance = instance.ok_or(USAGE)?;
        Ok(Self {
            config: Config {
                extensions: extensions.unwrap_or_else(|| instance.join("extensions")),
                instance,
                repository,
                register,
            },
            listen,
        })
    }

    /// Serves until it fails.
    pub fn serve(self) -> Result<(), String> {
        let Self { config, listen } = self;
        if !config.instance.join(EXTENSIONS_FILE).is_file() {
            eprintln!(
                "{} has only the recording of PHP (instance.json). `typo3-rust update` gives it files of its own.",
                config.instance.display()
            );
        }
        let runtime = tokio::runtime::Runtime::new().map_err(|error| error.to_string())?;
        runtime.block_on(async {
            let listener = tokio::net::TcpListener::bind(&listen)
                .await
                .map_err(|error| format!("cannot listen on {listen}: {error}"))?;
            eprintln!("TYPO3 (Rust) on http://{listen}/ - backend at http://{listen}/typo3/");
            serve(listener, config)
                .await
                .map_err(|error| error.to_string())
        })
    }
}

/// `main()` of a server with the extensions `register` adds. With `command` as first argument it runs a
/// console command instead.
pub fn run(
    arguments: impl IntoIterator<Item = String>,
    register: fn(&mut Registration),
) -> ExitCode {
    let mut arguments: Vec<String> = arguments.into_iter().collect();
    if arguments
        .first()
        .is_some_and(|first| first == command::COMMAND)
    {
        arguments.remove(0);
        // The options of the instance come first, those after the name are for the command
        let is_option = |argument: &String| OPTIONS.contains(&argument.as_str());
        let pairs = arguments.iter().step_by(2).take_while(|one| is_option(one));
        let own = (pairs.count() * 2).min(arguments.len());
        let tokens = arguments.split_off(own);
        return match Options::parse(arguments, register) {
            Ok(options) => command::run(&options.config, &tokens).into(),
            Err(error) => {
                eprintln!("{error}");
                ExitCode::FAILURE
            }
        };
    }
    if arguments
        .first()
        .is_some_and(|first| first == pages::COMMAND)
    {
        return match check_pages(arguments.split_off(1), register) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("{error}");
                ExitCode::FAILURE
            }
        };
    }
    match start(arguments, register) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

/// The report as JSON, for `typo3-rust check`. The options are JSON on the standard input, since
/// everybody on the machine sees arguments.
fn check_pages(arguments: Vec<String>, register: fn(&mut Registration)) -> Result<(), String> {
    let options = serde_json::from_reader(std::io::stdin()).map_err(|error| error.to_string())?;
    let config = Options::parse(arguments, register)?.config;
    let report = pages::check(&config, &options, &|_| {}).map_err(|error| error.to_string())?;
    println!(
        "{}",
        serde_json::to_string(&report).map_err(|error| error.to_string())?
    );
    Ok(())
}

fn start(
    arguments: impl IntoIterator<Item = String>,
    register: fn(&mut Registration),
) -> Result<(), String> {
    Options::parse(arguments, register)?.serve()
}
