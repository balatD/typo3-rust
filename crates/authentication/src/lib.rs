//! User authentication of `typo3/cms-core` and `typo3/cms-frontend`, shared by the backend
//! application and the frontend: `BackendUserAuthentication` with its groups, user TSconfig and
//! page permissions, `FrontendUserAuthentication` with its groups and session data, user
//! sessions with their cookie, request tokens and nonces, login rate limiting, form protection
//! tokens, password hashing and password policies.
//!
//! Upstream reads `$GLOBALS['TYPO3_CONF_VARS']`, the database connection and the clock from
//! globals; here they are the explicit [`Context`] of the request.

pub mod database;
pub mod event;
pub mod form_protection;
pub mod frontend;
pub mod mfa;
pub mod password_hashing;
pub mod password_policy;
pub mod php;
pub mod qr_code;
pub mod rate_limiter;
pub mod request_token;
pub mod security;
mod service;
pub mod session;
pub mod user;
mod user_ts_config;

use std::cell::RefCell;
use std::collections::HashMap;

use typo3_core::{Environment, Events, PackageManager, Tca};
use typo3_php::{Array, Value};

pub use database::Database;
pub use frontend::FrontendUser;
pub use user::{
    BackendUser, GroupData, LoginData, LoginRequest, Permission, cookie_scope, row_to_array,
    typoscript_array,
};

use crate::password_hashing::PasswordHashFactory;
use crate::php::{path, to_int, to_string};
use crate::security::{HashService, SecurityAspect};
use crate::session::{IpLocker, UserSessionManager, config_int};

/// A failure upstream reports by throwing, or a limit of this port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// An exception with its class and upstream code.
    Exception {
        class: String,
        code: i64,
        message: String,
    },
    /// A PHP engine error (`TypeError`, `ValueError`, ...).
    Engine(String),
    /// Upstream behaviour this port does not provide.
    Unsupported(String),
    /// A `StatusException` (client error) the entry point renders as error page.
    Status {
        class: String,
        status: u16,
        title: String,
        message: String,
        code: i64,
    },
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

    /// A PHP engine error.
    pub fn engine(message: impl Into<String>) -> Self {
        Error::Engine(message.into())
    }

    /// Behaviour the port does not provide.
    pub fn unsupported(what: impl Into<String>) -> Self {
        Error::Unsupported(what.into())
    }

    /// The exception code, 0 for engine errors and unsupported behaviour.
    pub fn code(&self) -> i64 {
        match self {
            Error::Exception { code, .. } | Error::Status { code, .. } => *code,
            _ => 0,
        }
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
            Error::Engine(message) => f.write_str(message),
            Error::Unsupported(what) => write!(f, "not supported by the Rust port: {what}"),
            Error::Status {
                class,
                status,
                message,
                code,
                ..
            } => write!(f, "{class} ({status}): {message} ({code})"),
        }
    }
}

impl std::error::Error for Error {}

/// What the authentication reads of the instance and the current request: the configuration
/// (`TYPO3_CONF_VARS`), the database, the clock and the request-scoped security state.
#[derive(Clone)]
pub struct Context<'a> {
    pub database: Database<'a>,
    /// `$GLOBALS['TYPO3_CONF_VARS']['BE']`.
    pub backend: &'a Array,
    /// `$GLOBALS['TYPO3_CONF_VARS']['SYS']`.
    pub system: &'a Array,
    /// `$GLOBALS['TYPO3_CONF_VARS']['FE']`.
    pub frontend: &'a Array,
    pub hash: &'a HashService,
    pub environment: &'a Environment,
    pub packages: &'a PackageManager,
    pub tca: &'a Tca,
    /// `Environment::getContext()`.
    pub application_context: &'a str,
    /// What `getenv()` returns.
    pub env: &'a HashMap<String, String>,
    /// `$GLOBALS['EXEC_TIME']`.
    pub exec_time: i64,
    /// `time()` while the response is produced.
    pub now: i64,
    /// `$_SERVER['REMOTE_ADDR']`.
    pub remote_address: &'a str,
    /// The IP `sys_log` records, empty before `$GLOBALS['TYPO3_REQUEST']` is set.
    pub log_ip: String,
    /// The `security` aspect of the `Context`.
    pub security: &'a RefCell<SecurityAspect>,
    /// The session token `BackendFormProtection` keeps for the request.
    pub form_protection_token: &'a RefCell<Option<String>>,
    /// The listeners of the extensions.
    pub events: &'a Events,
}

impl<'a> Context<'a> {
    /// `$GLOBALS['SIM_ACCESS_TIME']`.
    pub fn access_time(&self) -> i64 {
        self.exec_time - self.exec_time % 60
    }

    /// `$GLOBALS['TYPO3_CONF_VARS']['BE'][...]`.
    pub fn be(&self, keys: &[&str]) -> Option<&'a Value> {
        path(self.backend, keys)
    }

    pub fn be_int(&self, keys: &[&str]) -> i64 {
        self.be(keys).map(to_int).unwrap_or(0)
    }

    pub fn be_string(&self, keys: &[&str]) -> String {
        self.be(keys).map(to_string).unwrap_or_default()
    }

    /// `$GLOBALS['TYPO3_CONF_VARS']['SYS'][...]`.
    pub fn sys(&self, keys: &[&str]) -> Option<&'a Value> {
        path(self.system, keys)
    }

    /// `UserSessionManager::create('BE')`.
    pub fn session_manager(&self) -> UserSessionManager<'a> {
        self.create_session_manager(self.backend, "be_sessions", None)
    }

    /// `UserSessionManager::create('FE')`.
    pub fn frontend_session_manager(&self) -> UserSessionManager<'a> {
        let configured = config_int(path(self.frontend, &["sessionDataLifetime"]));
        let anonymous_lifetime = if configured > 0 { configured } else { 86400 };
        self.create_session_manager(self.frontend, "fe_sessions", Some(anonymous_lifetime))
    }

    fn create_session_manager(
        &self,
        configuration: &Array,
        table: &'static str,
        anonymous_lifetime: Option<i64>,
    ) -> UserSessionManager<'a> {
        let setting = |name: &str| config_int(path(configuration, &[name]));
        let lifetime = setting("lifetime");
        let mut session_lifetime = setting("sessionTimeout");
        if session_lifetime > 0 && session_lifetime < lifetime {
            session_lifetime = lifetime;
        }
        UserSessionManager {
            table,
            anonymous_lifetime,
            database: self.database,
            hash: self.hash,
            session_lifetime,
            ip_locker: IpLocker {
                ipv4_parts: setting("lockIP"),
                ipv6_parts: setting("lockIPv6"),
            },
            remote_address: self.remote_address.to_string(),
            exec_time: self.exec_time,
            now: self.now,
        }
    }

    /// The `PasswordHashFactory` of the configuration.
    pub fn password_hash_factory(&self) -> PasswordHashFactory<'a> {
        PasswordHashFactory {
            available: path(self.system, &["availablePasswordHashAlgorithms"])
                .unwrap_or(&Value::Null),
            frontend: path(self.frontend, &["passwordHashing"]),
            backend: self.be(&["passwordHashing"]),
        }
    }

    /// `Environment::getContext()->isDevelopment()`.
    pub fn is_development(&self) -> bool {
        self.application_context.starts_with("Development")
    }
}
