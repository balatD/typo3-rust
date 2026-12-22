//! Fluid's exception hierarchy and the PHP errors that pass through it.

use std::borrow::Cow;
use std::fmt;

/// A thrown exception: its class, code and message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exception {
    pub class: Cow<'static, str>,
    pub code: i64,
    pub message: String,
    details: Option<Box<Details>>,
}

/// What some exception classes carry besides their message.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Details {
    parent: Option<Cow<'static, str>>,
    evaluated_template_paths: Vec<String>,
    source: Option<Vec<u8>>,
}

pub type Result<T, E = Exception> = std::result::Result<T, E>;

macro_rules! classes {
    ($($name:ident = $class:literal => $parent:literal,)*) => {
        $(pub const $name: &str = $class;)*
        fn parent_of(class: &str) -> Option<&'static str> {
            match class {
                $($class => Some($parent),)*
                _ => None,
            }
        }
    };
}

classes! {
    FLUID_EXCEPTION = "TYPO3Fluid\\Fluid\\Exception" => "RuntimeException",
    CORE_EXCEPTION = "TYPO3Fluid\\Fluid\\Core\\Exception" => "TYPO3Fluid\\Fluid\\Exception",
    PARSER_EXCEPTION = "TYPO3Fluid\\Fluid\\Core\\Parser\\Exception" => "TYPO3Fluid\\Fluid\\Core\\Exception",
    UNKNOWN_NAMESPACE_EXCEPTION = "TYPO3Fluid\\Fluid\\Core\\Parser\\UnknownNamespaceException" => "TYPO3Fluid\\Fluid\\Core\\Parser\\Exception",
    INVALID_VARIABLE_IDENTIFIER_EXCEPTION = "TYPO3Fluid\\Fluid\\Core\\Variables\\InvalidVariableIdentifierException" => "TYPO3Fluid\\Fluid\\Core\\Parser\\Exception",
    PASSTHROUGH_SOURCE_EXCEPTION = "TYPO3Fluid\\Fluid\\Core\\Parser\\PassthroughSourceException" => "TYPO3Fluid\\Fluid\\Core\\Exception",
    EXPRESSION_EXCEPTION = "TYPO3Fluid\\Fluid\\Core\\Parser\\SyntaxTree\\Expression\\ExpressionException" => "TYPO3Fluid\\Fluid\\Core\\Exception",
    STOP_COMPILING_EXCEPTION = "TYPO3Fluid\\Fluid\\Core\\Compiler\\StopCompilingException" => "TYPO3Fluid\\Fluid\\Core\\Exception",
    VIEW_HELPER_EXCEPTION = "TYPO3Fluid\\Fluid\\Core\\ViewHelper\\Exception" => "TYPO3Fluid\\Fluid\\Core\\Exception",
    INVALID_ARGUMENT_EXCEPTION = "TYPO3Fluid\\Fluid\\Core\\ViewHelper\\InvalidArgumentException" => "TYPO3Fluid\\Fluid\\Core\\ViewHelper\\Exception",
    UNDECLARED_ARGUMENT_EXCEPTION = "TYPO3Fluid\\Fluid\\Core\\ViewHelper\\UndeclaredArgumentException" => "TYPO3Fluid\\Fluid\\Core\\ViewHelper\\InvalidArgumentException",
    MISSING_ARGUMENT_EXCEPTION = "TYPO3Fluid\\Fluid\\Core\\ViewHelper\\MissingArgumentException" => "TYPO3Fluid\\Fluid\\Core\\ViewHelper\\InvalidArgumentException",
    INVALID_ARGUMENT_DEFINITION_EXCEPTION = "TYPO3Fluid\\Fluid\\Core\\ViewHelper\\InvalidArgumentDefinitionException" => "TYPO3Fluid\\Fluid\\Core\\ViewHelper\\InvalidArgumentException",
    INVALID_ARGUMENT_VALUE_EXCEPTION = "TYPO3Fluid\\Fluid\\Core\\ViewHelper\\InvalidArgumentValueException" => "TYPO3Fluid\\Fluid\\Core\\ViewHelper\\InvalidArgumentException",
    UNRESOLVABLE_VIEW_HELPER_EXCEPTION = "TYPO3Fluid\\Fluid\\Core\\ViewHelper\\UnresolvableViewHelperException" => "TYPO3Fluid\\Fluid\\Core\\ViewHelper\\Exception",
    VIEW_EXCEPTION = "TYPO3Fluid\\Fluid\\View\\Exception" => "TYPO3Fluid\\Fluid\\Exception",
    INVALID_SECTION_EXCEPTION = "TYPO3Fluid\\Fluid\\View\\Exception\\InvalidSectionException" => "TYPO3Fluid\\Fluid\\View\\Exception",
    INVALID_TEMPLATE_RESOURCE_EXCEPTION = "TYPO3Fluid\\Fluid\\View\\Exception\\InvalidTemplateResourceException" => "TYPO3Fluid\\Fluid\\View\\Exception",
    INVALID_LAYOUT_EXCEPTION = "TYPO3Fluid\\Fluid\\View\\Exception\\InvalidLayoutException" => "TYPO3Fluid\\Fluid\\View\\Exception\\InvalidTemplateResourceException",
    INVALID_PARTIAL_EXCEPTION = "TYPO3Fluid\\Fluid\\View\\Exception\\InvalidPartialException" => "TYPO3Fluid\\Fluid\\View\\Exception\\InvalidTemplateResourceException",
    RUNTIME_EXCEPTION = "RuntimeException" => "Exception",
    PHP_INVALID_ARGUMENT_EXCEPTION = "InvalidArgumentException" => "LogicException",
    LOGIC_EXCEPTION = "LogicException" => "Exception",
}

impl Exception {
    pub fn new(class: impl Into<Cow<'static, str>>, message: impl Into<String>, code: i64) -> Self {
        Self {
            class: class.into(),
            code,
            message: message.into(),
            details: None,
        }
    }

    fn details_mut(&mut self) -> &mut Details {
        self.details.get_or_insert_with(Default::default)
    }

    /// The parent class of a class unknown to [`Exception::is_a`], for custom exceptions.
    pub fn with_parent(mut self, parent: impl Into<Cow<'static, str>>) -> Self {
        self.details_mut().parent = Some(parent.into());
        self
    }

    /// `InvalidTemplateResourceException::$evaluatedTemplatePaths`.
    pub fn evaluated_template_paths(&self) -> &[String] {
        self.details
            .as_ref()
            .map(|d| d.evaluated_template_paths.as_slice())
            .unwrap_or_default()
    }

    pub fn with_evaluated_template_paths(mut self, paths: Vec<String>) -> Self {
        self.details_mut().evaluated_template_paths = paths;
        self
    }

    /// `PassthroughSourceException::getSource()`.
    pub fn source(&self) -> Option<&[u8]> {
        self.details.as_ref().and_then(|d| d.source.as_deref())
    }

    pub fn with_source(mut self, source: Vec<u8>) -> Self {
        self.details_mut().source = Some(source);
        self
    }

    /// `$exception instanceof $class`.
    pub fn is_a(&self, class: &str) -> bool {
        let mut current: Option<&str> = Some(&self.class);
        let mut first = true;
        while let Some(name) = current {
            if name == class {
                return true;
            }
            current = match parent_of(name) {
                Some(parent) => Some(parent),
                None if first => self.details.as_ref().and_then(|d| d.parent.as_deref()),
                None => None,
            };
            first = false;
        }
        false
    }

    /// Fluid's own exceptions (and their subclasses), which the error handlers deal with.
    pub fn is_fluid(&self) -> bool {
        self.is_a(FLUID_EXCEPTION)
    }

    /// `new $exceptionClass($message, $code)` with the class of this exception.
    pub fn with_message(&self, message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            ..self.clone()
        }
    }

    pub fn parser(message: impl Into<String>, code: i64) -> Self {
        Self::new(PARSER_EXCEPTION, message, code)
    }

    pub fn view_helper(message: impl Into<String>, code: i64) -> Self {
        Self::new(VIEW_HELPER_EXCEPTION, message, code)
    }

    pub fn invalid_argument_value(message: impl Into<String>, code: i64) -> Self {
        Self::new(INVALID_ARGUMENT_VALUE_EXCEPTION, message, code)
    }
}

impl From<typo3_php::Error> for Exception {
    fn from(error: typo3_php::Error) -> Self {
        Self::new(error.class, error.message, error.code)
    }
}

impl fmt::Display for Exception {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (#{}): {}", self.class, self.code, self.message)
    }
}

impl std::error::Error for Exception {}
