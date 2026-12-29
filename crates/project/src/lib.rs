//! The projects of the TYPO3 Rust port on this machine, without any output of its own: what the
//! console and the server for AI assistants share.

pub mod control;
pub mod convert;
pub mod database;
pub mod dump;
mod error;
pub mod event;
pub mod files;
pub mod import;
pub mod pages;
pub mod port;
pub mod project;
pub mod projects;
pub mod requests;
pub mod secrets;
pub mod snapshots;
pub mod update;
pub mod users;

pub use error::Error;
pub use project::Project;

use std::path::{Path, PathBuf};

use typo3_server::Config;

/// The directory of the tool, `~/.typo3-rust` or `TYPO3_RUST_HOME`.
pub fn home() -> Result<PathBuf, Error> {
    let variable = |name| std::env::var_os(name).filter(|value| !value.is_empty());
    match variable("TYPO3_RUST_HOME") {
        Some(directory) => std::path::absolute(&directory)
            .map_err(|error| Error::new(format!("TYPO3_RUST_HOME: {error}"))),
        None => variable("HOME")
            .map(|home| PathBuf::from(home).join(".typo3-rust"))
            .ok_or_else(|| {
                Error::new("The home directory is unknown.")
                    .next("Set HOME, or TYPO3_RUST_HOME to a directory for the tool.")
            }),
    }
}

/// The checkout of TYPO3 Rust: the given one, the one this tool was built from, or `source/` in
/// the directory of the tool.
pub fn repository(given: Option<&Path>) -> Result<PathBuf, Error> {
    if let Some(given) = given {
        return Ok(files::canonical(given)?);
    }
    let candidates = [Some(Config::default_repository()), installed_source()];
    candidates
        .into_iter()
        .flatten()
        .find(|directory| directory.join("typo3/sysext/core").is_dir())
        .and_then(|directory| directory.canonicalize().ok())
        .ok_or_else(|| {
            Error::new("The checkout of TYPO3 Rust is missing, which this tool was built from.")
                .next("Install the tool again, or name a checkout with `--repository`.")
        })
}

/// Where the installation puts the checkout.
pub fn installed_source() -> Option<PathBuf> {
    home().ok().map(|home| home.join("source"))
}

/// Takes what a longer operation has to say meanwhile.
pub type Notes<'a> = &'a dyn Fn(&str);
