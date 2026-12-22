//! `typo3-rust --instance <snapshot directory> [--listen 127.0.0.1:8080] [--repository <checkout>]`

use std::path::PathBuf;
use std::process::ExitCode;

use typo3_server::{Config, serve};

fn usage() -> ExitCode {
    eprintln!(
        "usage: typo3-rust --instance <snapshot directory> [--listen 127.0.0.1:8080] [--repository <checkout>]"
    );
    ExitCode::FAILURE
}

#[tokio::main]
async fn main() -> ExitCode {
    let mut instance = None;
    let mut listen = "127.0.0.1:8080".to_string();
    let mut repository = Config::default_repository();
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        match (argument.as_str(), arguments.next()) {
            ("--instance", Some(value)) => instance = Some(PathBuf::from(value)),
            ("--listen", Some(value)) => listen = value,
            ("--repository", Some(value)) => repository = PathBuf::from(value),
            _ => return usage(),
        }
    }
    let Some(instance) = instance else {
        return usage();
    };
    let listener = match tokio::net::TcpListener::bind(&listen).await {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("cannot listen on {listen}: {error}");
            return ExitCode::FAILURE;
        }
    };
    eprintln!("TYPO3 (Rust) on http://{listen}/ - backend at http://{listen}/typo3/");
    match serve(
        listener,
        Config {
            instance,
            repository,
            extensions: Vec::new,
        },
    )
    .await
    {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
