//! The configuration of the active extensions, computed from YAML files. The format is described
//! in `docs/Configuration.md`.

mod file;
pub mod merge;
pub mod packages;
mod site;
pub mod system;

pub use file::{list, load};
pub use site::site_tca;
pub use typo3_site::{Array, Key, Value};

/// A configuration file that is missing, invalid or not supported; the message names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub message: String,
}

impl Error {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}
