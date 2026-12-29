//! Condition evaluation, ported from `typo3/sysext/core/Classes/ExpressionLanguage`: the
//! `Resolver` with the providers registered per context (`Configuration/ExpressionLanguage.php`),
//! the TYPO3 variables and functions, and `IncludeTreeConditionMatcherVisitor`, which prepares the
//! variables of TypoScript and TSconfig conditions.
//!
//! The PHP objects conditions see (`Site`, `SiteLanguage`, `RequestWrapper`, the `Context`
//! aspects, ...) are [`typo3_php::Object`] implementations in [`objects`].

mod exception;
mod functions;
mod matcher;
pub mod objects;
mod php;
mod provider;
mod resolver;
pub mod utility;

pub use exception::Exception;
pub use functions::FORM_PROPERTY;
pub use matcher::{ConditionMatcher, routing_evaluator, site_evaluator};
pub use provider::{ConditionProvider, ConditionProviders, SiteOfPage};
pub use resolver::{Environment, Resolver};
pub use {typo3_expression_language::ExpressionFunction, typo3_php, typo3_site};
