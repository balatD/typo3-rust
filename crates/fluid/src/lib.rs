//! The Fluid template engine of TYPO3, ported from `typo3fluid/fluid` 5.3 (LGPL-3.0-or-later):
//! the template parser, rendering with layouts, sections and partials, the standalone
//! ViewHelpers and components. Templates are interpreted; the PHP compiler is not ported.

pub mod boolean_parser;
pub mod component;
pub mod context;
pub mod error;
pub mod expression;
pub mod node;
pub mod parser;
mod patterns;
pub mod php;
pub mod resolver;
pub mod tag_builder;
pub mod template_paths;
pub mod variables;
pub mod view;
pub mod view_helper;
pub mod view_helpers;

pub use component::{ComponentCollection, ComponentCollectionDelegate};
pub use context::{ErrorHandler, RenderingContext, StandardErrorHandler, TolerantErrorHandler};
pub use error::{Exception, Result};
pub use php::take_warnings;
pub use resolver::{ResolverDelegate, ViewHelperRegistry, ViewHelperResolver};
pub use tag_builder::{TagBased, TagBuilder};
pub use template_paths::TemplatePaths;
pub use typo3_php::{Array, Key, Object, Value};
pub use variables::{ScopedVariableProvider, StandardVariableProvider, VariableProvider};
pub use view::TemplateView;
pub use view_helper::{ArgumentDefinition, ArgumentDefinitions, Invocation, ViewHelper};
