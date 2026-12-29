//! The configuration of the active extensions, computed from YAML files. The format is described
//! in `docs/Configuration.md`.

use std::collections::HashMap;

use typo3_core::PackageManager;
pub use typo3_php::datetime::TimeZone;
pub use typo3_site::{Array, Key, Value};

pub mod array;
pub mod extension_management;
mod file;
mod json;
pub mod listeners;
pub mod localconf;
pub mod merge;
mod operation;
pub use operation::is_computed;
mod outdated;
pub mod packages;
pub mod php;
pub mod settings;
mod site;
pub mod system;
pub mod tca;
pub mod uncalled;

pub use file::{list, load};
pub use json::{from_json, yaml_has_value};
pub use operation::{Context, evaluate, run};
pub use outdated::outdated;
pub use site::site_tca;

/// What the configuration of the extensions is computed from.
#[derive(Debug, Clone, Copy)]
pub struct Instance<'a> {
    /// The active packages in loading order.
    pub packages: &'a PackageManager,
    /// `TYPO3_CONF_VARS`, with the values of all `ext_conf_template.txt` in "EXTENSIONS".
    pub conf: &'a Array,
    /// `time()`.
    pub now: i64,
    /// `date_default_timezone_get()`.
    pub timezone: TimeZone,
    /// The locales of the system, see [`system::system_locales()`].
    pub locales: &'a [String],
    /// The environment as `getenv()` reports it.
    pub env: &'a HashMap<String, String>,
    /// `Environment::getContext()`, e.g. "Production" or "Development/Local".
    pub context: &'a str,
}

/// A configuration that is invalid or not supported; the message names the file and the entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub message: String,
    /// The code of the exception upstream throws, 0 when there is none.
    pub code: i64,
}

impl Error {
    pub fn new(message: impl Into<String>) -> Self {
        Self::with_code(message, 0)
    }

    pub fn with_code(message: impl Into<String>, code: i64) -> Self {
        Self {
            message: message.into(),
            code,
        }
    }

    /// Prefixes the message with the place of the error.
    pub(crate) fn at(self, place: impl std::fmt::Display) -> Self {
        Self {
            message: format!("{place}: {}", self.message),
            ..self
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}
