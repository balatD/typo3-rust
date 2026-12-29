//! The HTML processing of `typo3/sysext/core/Classes/Html`: [`HtmlParser`] (block splitting,
//! tag attributes, the HTML cleaner), [`RteHtmlParser`] (the transformations between the
//! database and the rich text editor), the HTML sanitizer builders of TYPO3 with their visitor,
//! [`SimpleParser`] and [`HtmlCropper`]. Further: [`richtext`] (`Richtext::getConfiguration()`)
//! and [`link_service`] (`LinkService::resolve()` / `asString()` as `RteHtmlParser` uses them).
//!
//! PSR-14 events (`Before/AfterTransformTextFor*Event`, `BrokenLinkAnalysisEvent`) have no core
//! listeners and are not dispatched; logging is left out.

pub mod cropper;
#[cfg(feature = "datahandler")]
pub mod datahandler;
pub mod html_parser;
pub mod link_service;
pub mod richtext;
pub mod rte_html_parser;
pub mod sanitizer;
pub mod simple_parser;
mod svg;
pub mod utility;
pub mod value;

pub use cropper::HtmlCropper;
pub use html_parser::HtmlParser;
pub use rte_html_parser::RteHtmlParser;
pub use sanitizer::{
    DefaultSanitizerBuilder, I18nSanitizerBuilder, PreviewSanitizerBuilder, RequestContext,
    SanitizerBuilder, SanitizerBuilderFactory, UnwrapTagVisitor,
};
pub use simple_parser::{SimpleNode, SimpleParser};
pub use typo3_html_sanitizer::{Sanitizer, html5};

use std::fmt;

/// Runs a recursive step with enough stack, as PHP's heap-allocated frames would.
pub(crate) fn with_stack<R>(f: impl FnOnce() -> R) -> R {
    stacker::maybe_grow(64 * 1024, 4 * 1024 * 1024, f)
}

/// An exception of the upstream code (class, code, message), or behaviour the port does not
/// cover.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Exception {
        class: String,
        code: i64,
        message: String,
    },
    Unsupported(String),
}

impl Error {
    pub fn exception(class: &str, code: i64, message: impl Into<String>) -> Self {
        Self::Exception {
            class: class.to_string(),
            code,
            message: message.into(),
        }
    }

    pub fn unsupported(what: impl Into<String>) -> Self {
        Self::Unsupported(what.into())
    }

    /// A `TypeError` of a strictly typed call.
    pub fn type_error(message: impl Into<String>) -> Self {
        Self::exception("TypeError", 0, message)
    }
}

impl From<typo3_html_sanitizer::Error> for Error {
    fn from(error: typo3_html_sanitizer::Error) -> Self {
        match error {
            typo3_html_sanitizer::Error::Exception {
                class,
                code,
                message,
            } => Self::Exception {
                class,
                code,
                message,
            },
            typo3_html_sanitizer::Error::Unsupported(what) => Self::Unsupported(what),
        }
    }
}

impl From<Error> for typo3_html_sanitizer::Error {
    fn from(error: Error) -> Self {
        match error {
            Error::Exception {
                class,
                code,
                message,
            } => Self::Exception {
                class,
                code,
                message,
            },
            Error::Unsupported(what) => Self::Unsupported(what),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Exception {
                class,
                code,
                message,
            } => write!(f, "{class} ({code}): {message}"),
            Self::Unsupported(what) => write!(f, "unsupported: {what}"),
        }
    }
}

impl std::error::Error for Error {}
