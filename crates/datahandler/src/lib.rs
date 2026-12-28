//! The DataHandler of `typo3/cms-core` (`DataHandling\DataHandler`): processes data maps
//! (create and update records) and command maps (copy, move, delete, undelete, localize
//! records) with the field evaluation of the TCA, relations, sorting, permissions, history,
//! `sys_log` and reference index of upstream, including the DataHandler hooks the core and
//! backend register in every installation.
//!
//! Upstream reads the database, TCA, backend user, page TSconfig and sites from globals and
//! services; here they are the [`Environment`] and the backend user handed to
//! [`DataHandler::new()`]:
//!
//! ```ignore
//! let mut data_handler = DataHandler::new(&environment, &backend_user);
//! data_handler.start(data_map, command_map)?;
//! data_handler.process_datamap()?;
//! data_handler.process_cmdmap()?;
//! let uid = data_handler.substituted_id("NEW1");
//! let messages = data_handler.error_log();
//! ```
//!
//! PHP code upstream runs at runtime is a service of the environment: items processors
//! ([`ItemsProcessor`]), content element restrictions of backend layouts
//! ([`ContentElementRestrictions`]), rich text transformations ([`RichtextProcessor`]), labels ([`LabelProvider`]) and files of flex form data
//! structures ([`FileResolver`]). Hooks of extensions are [`DataHandlerHook`]s; their PSR-14 events
//! are not called.
//!
//! Only the live workspace is supported: commands and data in a workspace end with
//! [`Error::Unsupported`], like everything else this port does not provide.

pub mod cache;
mod check_value;
mod cmdmap;
pub mod context;
mod core_hooks;
mod correlation_id;
mod datamap;
pub mod datetime;
pub mod flexform;
mod handler;
pub mod hook;
pub mod localization;
pub mod log;
mod permission;
pub mod php;
pub mod records;
pub mod refindex;
pub mod relation;
pub mod schema;
pub mod slug;
pub mod softref;

pub use check_value::{is_uuid, new_uuid};
pub use context::{
    ContentElementRestrictions, Environment, FileResolver, FileStorages, ItemsContext,
    ItemsProcessor, LabelProvider, NoContentRestrictions, NoFiles, NoItemsProcessors, NoLabels,
    NoRichtextProcessor, PageTsConfigProvider, ResolvedLink, RichtextContext, RichtextProcessor,
    Site, SiteConfigurations, SiteLanguage, StoredFile,
};
pub use correlation_id::CorrelationId;
pub use handler::{DataHandler, State, random_scope};
pub use hook::{
    AccessListContext, DataHandlerHook, Evaluation, HookCommand, HookContext, HookHost, HookInstance,
    Hooks,
};
pub use typo3_php::{Array, Key, Value};

/// A failure upstream reports by throwing, a database error, or a limit of this port.
#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// An exception with its class and upstream code.
    Exception {
        class: String,
        code: i64,
        message: String,
    },
    /// A database error (`Doctrine\DBAL\Exception`).
    Database(String),
    /// Upstream behaviour this port does not provide.
    Unsupported(String),
}

impl Error {
    /// An exception of the given class and code.
    pub fn exception(class: &str, code: i64, message: impl Into<String>) -> Self {
        Error::Exception {
            class: class.to_string(),
            code,
            message: message.into(),
        }
    }

    /// Behaviour the port does not provide.
    pub fn unsupported(what: impl Into<String>) -> Self {
        Error::Unsupported(what.into())
    }

    /// The exception code, 0 for database errors and unsupported behaviour.
    pub fn code(&self) -> i64 {
        match self {
            Error::Exception { code, .. } => *code,
            _ => 0,
        }
    }
}

impl From<typo3_database::Error> for Error {
    fn from(error: typo3_database::Error) -> Self {
        Error::Database(error.to_string())
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Exception {
                class,
                code,
                message,
            } => write!(f, "{class}: {message} ({code})"),
            Error::Database(message) => write!(f, "database error: {message}"),
            Error::Unsupported(what) => write!(f, "not supported by the Rust port: {what}"),
        }
    }
}

impl std::error::Error for Error {}
