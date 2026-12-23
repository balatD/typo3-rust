//! `typo3-rust`: the server and the tools for developers.

mod tool;

use std::process::ExitCode;

fn main() -> ExitCode {
    let mut arguments: Vec<String> = std::env::args().skip(1).collect();
    if arguments
        .first()
        .is_none_or(|first| first.starts_with("--"))
    {
        return typo3_server::run(arguments, |_| {});
    }
    let command = arguments.remove(0);
    match tool::run(&command, arguments) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
