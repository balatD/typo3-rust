//! `TYPO3\CMS\Core\Localization` (XLIFF loader, label file resolution, translation domains,
//! `LocalizationFactory`, `LanguageService`, `Locales`) and Extbase's `LocalizationUtility`.
//!
//! A [`Localization`] stands for the localization services of one instance: environment,
//! active packages, labels path and `TYPO3_CONF_VARS` as [`Configuration`], plus the state the
//! DI container shares between them (Symfony translator, `l10n` and runtime caches). Labels of
//! a site language, as `getData` "LLL:" and `f:translate` resolve them:
//!
//! ```text
//! let service = localization.create_language_service(LocaleArgument::Key(site_locale_name));
//! let label = service.sl("LLL:EXT:my_ext/Resources/Private/Language/locallang.xlf:key")?;
//! let label = service.sl("my_ext.messages:key")?;
//! let label = extbase::translate(&localization, "key", Some("MyExt"), Some(&arguments),
//!     LocaleArgument::Key(&site_language.typo3_language()), Some(request))?;
//! ```

use std::fmt;

pub mod config;
pub mod domain;
pub mod extbase;
pub mod factory;
mod icu;
pub mod locale;
pub mod locales;
mod resolver;
pub mod service;
mod translator;
mod util;
pub mod xliff;
pub mod xml;

pub use config::Configuration;
pub use factory::{BeforeLabelResourceResolvedEvent, Label, Labels, LocaleArgument, Localization};
pub use locale::Locale;
pub use locales::Locales;
pub use service::LanguageService;

/// An exception or error thrown by the upstream code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// An exception, identified by class and code like the oracle records it.
    Exception {
        class: &'static str,
        code: i64,
        message: String,
    },
    /// A PHP engine error such as `TypeError` or `ValueError`.
    Php(typo3_php::Error),
    /// Input this port does not handle.
    Unsupported(String),
}

impl Error {
    pub(crate) fn exception(class: &'static str, code: i64, message: impl Into<String>) -> Self {
        Error::Exception {
            class,
            code,
            message: message.into(),
        }
    }

    /// The exception code, 0 for engine errors.
    pub fn code(&self) -> i64 {
        match self {
            Error::Exception { code, .. } => *code,
            _ => 0,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Exception {
                class,
                code,
                message,
            } => write!(f, "{class} ({code}): {message}"),
            Error::Php(error) => write!(f, "{}: {}", error.class, error.message),
            Error::Unsupported(what) => write!(f, "unsupported: {what}"),
        }
    }
}

impl std::error::Error for Error {}
