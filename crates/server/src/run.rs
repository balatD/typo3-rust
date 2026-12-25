//! The command line of the server.

use std::path::PathBuf;
use std::process::ExitCode;

use crate::environment::EXTENSIONS_FILE;
use crate::{Config, Registration, serve};

const USAGE: &str = "usage: typo3-rust --instance <directory> [--listen 127.0.0.1:8080] [--repository <checkout>] [--extensions <directory>]";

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

/// `main()` of a server with the extensions `register` adds.
pub fn run(
    arguments: impl IntoIterator<Item = String>,
    register: fn(&mut Registration),
) -> ExitCode {
    match start(arguments, register) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn start(
    arguments: impl IntoIterator<Item = String>,
    register: fn(&mut Registration),
) -> Result<(), String> {
    Options::parse(arguments, register)?.serve()
}
