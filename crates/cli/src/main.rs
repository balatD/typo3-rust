//! `typo3-rust`: the console for all projects on this machine, and the server.

mod command;
mod convert;
mod demo;
mod dev;
mod help;
mod make;
mod new_extension;
mod package;
mod ui;

use std::process::ExitCode;

use clap::{CommandFactory, FromArgMatches};
use clap_complete::CompleteEnv;

/// The variable with which the scripts of `typo3-rust completions` ask for completions.
pub const COMPLETE: &str = "TYPO3_RUST_COMPLETE";

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if is_server(&arguments) {
        return typo3_server::run(arguments, |_| {});
    }
    CompleteEnv::with_factory(command::Cli::command)
        .var(COMPLETE)
        .complete();
    let has = |names: [&str; 2]| {
        arguments
            .iter()
            .any(|argument| names.contains(&&**argument))
    };
    ui::setup(
        has(["--json", "--json"]),
        has(["--yes", "-y"]),
        has(["--no-animation", "--no-animation"]),
    );
    let matches = match command::Cli::command().try_get_matches_from(std::env::args_os()) {
        Ok(matches) => matches,
        Err(error) if !error.use_stderr() => {
            let _ = error.print();
            return ExitCode::SUCCESS;
        }
        Err(error) => {
            ui::error(&help::mistake(&error, &arguments));
            return ExitCode::from(2);
        }
    };
    let result = command::Cli::from_arg_matches(&matches)
        .map_err(|error| help::mistake(&error, &arguments))
        .and_then(command::run);
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            ui::error(&error);
            ExitCode::FAILURE
        }
    }
}

/// The short form without a command: `typo3-rust --instance <directory> [--listen <address>]`.
fn is_server(arguments: &[String]) -> bool {
    let names = ["--instance", "--listen", "--repository", "--extensions"];
    let is_option = |argument: &String| names.contains(&argument.as_str());
    arguments.contains(&"--instance".to_string()) && arguments.iter().step_by(2).all(is_option)
}
