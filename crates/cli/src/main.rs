//! `typo3-rust`: the console for all projects on this machine, and the server.

mod ai;
mod ask;
mod check;
mod command;
mod console;
mod convert;
mod demo;
mod dev;
mod doctor;
mod engine;
mod help;
mod import;
mod inspect;
mod itself;
mod make;
mod new;
mod package;
mod projects;
mod screen;
mod snapshot;
mod ui;
mod user;

use std::process::ExitCode;

use clap::error::ErrorKind;
use clap::{CommandFactory, FromArgMatches};
use clap_complete::CompleteEnv;

/// The allocator of musl, which a release for Linux is linked with, is slow.
#[cfg(target_os = "linux")]
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// The variable with which the scripts of `typo3-rust completions` ask for completions.
pub const COMPLETE: &str = "TYPO3_RUST_COMPLETE";

fn main() -> ExitCode {
    if let Some(code) = typo3_server::compile_stylesheet() {
        return code;
    }
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if is_server(&arguments) || typo3_server::is_packaged() {
        return typo3_server::run(arguments, |_| {});
    }
    if let Some((first, rest)) = arguments.split_first()
        && first == engine::SERVER
    {
        return typo3_dev_server::run(rest.to_vec(), |_| {});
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
        Err(error) if error.kind() == ErrorKind::DisplayVersion => {
            println!("typo3-rust {}", command::VERSION);
            return ExitCode::SUCCESS;
        }
        Err(error) if error.kind() == ErrorKind::DisplayHelp => {
            println!("{}", help::requested(ui::ui().out, &arguments));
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
        Err(error) if error.message == ask::CANCELLED => {
            ui::note(ask::CANCELLED);
            ExitCode::from(130)
        }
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
