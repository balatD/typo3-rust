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
        #[cfg(test)]
        None => Ok(TEST_HOME.path().to_path_buf()),
        #[cfg(not(test))]
        None if is_test() => {
            panic!("A test has to set TYPO3_RUST_HOME, the directory of the user is not for tests.")
        }
        #[cfg(not(test))]
        None => variable("HOME")
            .map(|home| PathBuf::from(home).join(".typo3-rust"))
            .ok_or_else(|| {
                Error::new("The home directory is unknown.")
                    .next("Set HOME, or TYPO3_RUST_HOME to a directory for the tool.")
            }),
    }
}

#[cfg(test)]
static TEST_HOME: std::sync::LazyLock<tempfile::TempDir> =
    std::sync::LazyLock::new(|| tempfile::TempDir::new().unwrap());

/// Whether this program is one of the test programs of Cargo, which are called `<name>-<16 hex digits>`.
#[cfg(not(test))]
fn is_test() -> bool {
    let is_hash =
        |text: &str| text.len() == 16 && text.bytes().all(|byte| byte.is_ascii_hexdigit());
    cfg!(debug_assertions)
        && std::env::current_exe().is_ok_and(|path| {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            name.rsplit_once('-').is_some_and(|(_, end)| is_hash(end))
        })
}

/// The files of TYPO3 Rust: the given directory, the installation or checkout of this tool, or
/// what is installed in the directory of the tool. Only a checkout may be written to: an update
/// replaces an installation.
pub fn repository(given: Option<&Path>) -> Result<PathBuf, Error> {
    if let Some(given) = given {
        return Ok(files::canonical(given)?);
    }
    let candidates = [
        Config::default_repository(),
        home().ok().map(|home| home.join("current")),
        installed_source(),
    ];
    candidates
        .into_iter()
        .flatten()
        .find(|directory| directory.join("typo3/sysext/core").is_dir())
        .and_then(|directory| directory.canonicalize().ok())
        .ok_or_else(|| {
            Error::new("The files of TYPO3 Rust are missing, which belong to this tool.")
                .next("Install the tool again, or name a checkout with `--repository`.")
        })
}

/// Whether the files are those of a git checkout and not of a downloaded release.
pub fn is_checkout(repository: &Path) -> bool {
    repository.join(".git").exists()
}

/// Where the installation puts the checkout when it builds the tool.
pub fn installed_source() -> Option<PathBuf> {
    home().ok().map(|home| home.join("source"))
}

/// Takes what a longer operation has to say meanwhile.
pub type Notes<'a> = &'a dyn Fn(&str);
