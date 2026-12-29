//! TypoScript parsing, ported from `typo3/sysext/core/Classes/TypoScript`.

mod ast;
pub mod frontend;
pub mod include_tree;
pub mod lossless;
mod modifier;
pub mod page_ts_config;
pub mod sys_template_repository;
pub mod tokenizer;

use std::borrow::Cow;
use std::collections::HashMap;

pub use ast::{ArrayValue, Ast, NodeId, TypoScriptArray};
pub use frontend::{FrontendTypoScript, FrontendTypoScriptFactory};

/// A failure upstream reports by exception. `code` is the upstream exception code,
/// 0 where PHP raises a `TypeError`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub code: u64,
    pub message: Cow<'static, str>,
}

impl Error {
    pub(crate) const fn new(code: u64, message: &'static str) -> Self {
        Self {
            code,
            message: Cow::Borrowed(message),
        }
    }
}

/// `TypoScriptStringFactory::parseFromString()`, with flat constants for `{$name}`.
pub fn parse(source: &str, constants: &HashMap<String, String>) -> Result<Ast, Error> {
    ast::build(&tokenizer::tokenize(source)?, constants)
}

/// [`parse()`] with the lossless tokenizer.
pub fn parse_lossless(source: &str) -> Result<Ast, Error> {
    ast::build(&lossless::tokenize(source)?, &HashMap::new())
}

/// `hash('xxh3', $data)`.
pub fn xxh3(data: &str) -> String {
    format!("{:016x}", xxhash_rust::xxh3::xxh3_64(data.as_bytes()))
}
