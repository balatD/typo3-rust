//! `typo3/html-sanitizer` 2.4.0 (MIT), ported to Rust: a `Behavior` declares the allowed tags,
//! attributes and values, visitors apply it to the DOM parsed by masterminds/html5, and the
//! sanitizer serializes the result.
//!
//! The parser and serializer of masterminds/html5 2.12.0 (MIT) are ported in [`html5`], the
//! parts of PHP's DOM extension on libxml2 they rely on (name validation, namespaces, C strings)
//! in [`dom`]. Output is byte-identical to upstream on PHP 8.3 with libxml2 2.9.14 and 2.13.9.

pub mod behavior;
pub mod builder;
pub mod dom;
pub mod html5;
pub mod sanitizer;
pub mod visitor;

pub use behavior::{
    Attr, AttrValue, Behavior, CdataSection, Comment, Handler, NodeBehavior, NodeHandler, Tag,
};
pub use builder::{CommonBuilder, UriAttrValueBuilder};
pub use dom::{Document, NodeId};
pub use sanitizer::{Context, Sanitizer};
pub use visitor::{CommonVisitor, Visitor};

use std::fmt;

/// Runs a recursive step with enough stack: markup nests as deep as PHP's heap-allocated frames
/// allow.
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

    pub fn logic(code: i64, message: impl Into<String>) -> Self {
        Self::exception("LogicException", code, message)
    }

    pub fn unsupported(what: impl Into<String>) -> Self {
        Self::Unsupported(what.into())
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
