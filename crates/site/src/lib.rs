//! Site handling ported from `typo3/sysext/core`: YAML loading (`YamlFileLoader` on Symfony
//! YAML semantics), site sets (`Site\Set`), settings (`Settings`), site configuration and
//! the `Site` / `SiteLanguage` entities.

use std::collections::HashMap;

use typo3_core::{Environment, PackageManager};

pub mod locale;
pub mod set;
pub mod settings;
pub mod site;
pub mod uri;
pub mod value;
pub mod writer;
pub mod yaml;
pub mod yaml_dump;
pub mod yaml_loader;

pub use set::{SetDefinition, SetError, SetRegistry};
pub use settings::{SettingDefinition, SiteSettings};
pub use site::{InvalidSite, Site, SiteConfiguration, SiteLanguage, Sites};
pub use value::{Array, Key, Value};

/// What site handling reads from the running instance.
#[derive(Debug, Clone, Default)]
pub struct Context {
    pub environment: Environment,
    pub packages: PackageManager,
    /// `Environment::getConfigPath() . '/sites'`.
    pub sites_path: String,
    /// The environment as `getenv()` reports it.
    pub env: HashMap<String, String>,
}

/// An exception upstream throws: its class, code and message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    /// Fully qualified class name, e.g. "UnexpectedValueException".
    pub class: &'static str,
    pub code: i64,
    pub message: String,
}

impl Error {
    pub fn new(class: &'static str, code: i64, message: impl Into<String>) -> Self {
        Self {
            class,
            code,
            message: message.into(),
        }
    }

    /// A PHP `TypeError`, which carries code 0.
    pub fn type_error(message: impl Into<String>) -> Self {
        Self::new("TypeError", 0, message)
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({}): {}", self.class, self.code, self.message)
    }
}

impl std::error::Error for Error {}
