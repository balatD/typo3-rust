//! Evaluation of Symfony ExpressionLanguage expressions with PHP 8.3 semantics, as TYPO3 uses
//! them for TypoScript and TSconfig conditions.
//!
//! Ported from symfony/expression-language 7.4 (MIT, (c) Fabien Potencier). Compilation to PHP
//! source and the parse cache are not ported.

mod evaluate;
mod functions;
mod lexer;
mod node;
mod operators;
mod parser;

use std::sync::Arc;

use indexmap::IndexMap;

pub(crate) use typo3_php::{compare, error, php, regex};
pub use typo3_php::{Array, Error, Key, Level, Object, Value, Warning};

use error::Warnings;
use evaluate::Evaluator;
use node::Node;

/// `Parser::IGNORE_UNKNOWN_VARIABLES`.
pub const IGNORE_UNKNOWN_VARIABLES: u32 = 1;
/// `Parser::IGNORE_UNKNOWN_FUNCTIONS`.
pub const IGNORE_UNKNOWN_FUNCTIONS: u32 = 2;

/// The evaluator of an expression function. It receives all variables and the arguments.
pub type FunctionEvaluator = dyn Fn(&Array, Vec<Value>) -> Result<Value, Error> + Send + Sync;

/// A function callable from expressions, like Symfony's `ExpressionFunction` without a compiler.
#[derive(Clone)]
pub struct ExpressionFunction {
    name: String,
    evaluator: Arc<FunctionEvaluator>,
}

impl ExpressionFunction {
    pub fn new(
        name: impl Into<String>,
        evaluator: impl Fn(&Array, Vec<Value>) -> Result<Value, Error> + Send + Sync + 'static,
    ) -> Self {
        Self {
            name: name.into(),
            evaluator: Arc::new(evaluator),
        }
    }
}

/// `ExpressionFunctionProviderInterface`.
pub trait ExpressionFunctionProvider {
    fn functions(&self) -> Vec<ExpressionFunction>;
}

#[derive(Clone)]
enum Function {
    Constant,
    Min,
    Max,
    Enum,
    Custom(Arc<FunctionEvaluator>),
}

/// `ExpressionLanguage`: registered functions plus parsing and evaluation.
#[derive(Clone)]
pub struct ExpressionLanguage {
    functions: IndexMap<String, Function>,
}

impl Default for ExpressionLanguage {
    fn default() -> Self {
        Self::new()
    }
}

/// An expression parsed into a node tree.
pub struct ParsedExpression {
    node: Node,
}

impl ParsedExpression {
    /// `Node::dump()`: the expression in normalized form, a PHP byte string.
    pub fn dump(&self) -> Vec<u8> {
        self.dump_with_warnings(&mut Vec::new())
    }

    /// Like [`Self::dump()`], also collecting the warnings PHP raises for expression hash keys.
    pub fn dump_with_warnings(&self, warnings: &mut Vec<Warning>) -> Vec<u8> {
        let mut out = Vec::new();
        self.node.dump(&mut out, &mut Warnings(warnings));
        out
    }
}

impl ExpressionLanguage {
    /// With the built-in functions `constant()`, `min()`, `max()` and `enum()`.
    pub fn new() -> Self {
        let functions = [
            ("constant", Function::Constant),
            ("min", Function::Min),
            ("max", Function::Max),
            ("enum", Function::Enum),
        ];
        Self {
            functions: functions
                .into_iter()
                .map(|(name, function)| (name.to_owned(), function))
                .collect(),
        }
    }

    /// Registers a function; registering a name again replaces the earlier function.
    pub fn add_function(&mut self, function: ExpressionFunction) {
        self.functions
            .insert(function.name, Function::Custom(function.evaluator));
    }

    pub fn register_provider(&mut self, provider: &dyn ExpressionFunctionProvider) {
        for function in provider.functions() {
            self.add_function(function);
        }
    }

    /// Parses with the given variable names; `flags` combines `IGNORE_UNKNOWN_*`.
    pub fn parse(
        &self,
        expression: &str,
        names: &[&str],
        flags: u32,
    ) -> Result<ParsedExpression, Error> {
        let names: Vec<Value> = names.iter().map(|&name| Value::from(name)).collect();
        self.parse_with_names(expression, names, flags)
    }

    fn parse_with_names(
        &self,
        expression: &str,
        mut names: Vec<Value>,
        flags: u32,
    ) -> Result<ParsedExpression, Error> {
        let mut ignored = Vec::new();
        names.sort_by(|a, b| compare::compare(a, b, &mut Warnings(&mut ignored)).cmp(&0));
        let functions: Vec<Vec<u8>> = self
            .functions
            .keys()
            .map(|name| name.as_bytes().to_vec())
            .collect();
        let stream = lexer::tokenize(expression.as_bytes())?;
        Ok(ParsedExpression {
            node: parser::parse(stream, &functions, &names, flags)?,
        })
    }

    /// Evaluates with the variables of `values`, discarding PHP warnings.
    pub fn evaluate(&self, expression: &str, values: &Array) -> Result<Value, Error> {
        self.evaluate_with_warnings(expression, values, &mut Vec::new())
    }

    /// Evaluates and collects the warnings, notices and deprecations PHP would raise.
    pub fn evaluate_with_warnings(
        &self,
        expression: &str,
        values: &Array,
        warnings: &mut Vec<Warning>,
    ) -> Result<Value, Error> {
        let names = values.iter().map(|(key, _)| key.to_value()).collect();
        let parsed = self.parse_with_names(expression, names, 0)?;
        Evaluator {
            functions: &self.functions,
            values,
            warnings: Warnings(warnings),
        }
        .evaluate(&parsed.node)
    }
}
