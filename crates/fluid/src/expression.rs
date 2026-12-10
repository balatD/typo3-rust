//! Expression nodes: `{a as integer}`, `{a + 1}`, `{a ? b : c}` and custom types.

use std::rc::Rc;

use typo3_php::operators::{Arithmetic, arithmetic, modulo};
use typo3_php::{Array, Key, Value, pcre, string};

use crate::boolean_parser::{BooleanParser, trim_chars};
use crate::context::RenderingContext;
use crate::error::{Exception, Result};
use crate::node::expression_exception;
use crate::parser::unquote_string;
use crate::patterns::{CASTING_DETECTION, MATH_DETECTION, TERNARY_DETECTION, TERNARY_VARIABLES};
use crate::php;

/// An expression node type of `RenderingContext::getExpressionNodeTypes()`.
pub trait ExpressionNodeType {
    fn class_name(&self) -> &str;

    /// `$detectionExpression`: the regex that finds the expression in a `{...}` section.
    fn detection_expression(&self) -> &[u8];

    /// `evaluateExpression()` with the trimmed expression and the detection match.
    fn evaluate_expression(
        &self,
        context: &RenderingContext,
        expression: &[u8],
        matches: &[Vec<u8>],
    ) -> Result<Value>;
}

/// The default expression types in upstream order.
pub fn default_expression_node_types() -> Vec<Rc<dyn ExpressionNodeType>> {
    vec![
        Rc::new(CastingExpression),
        Rc::new(MathExpression),
        Rc::new(TernaryExpression),
    ]
}

/// `AbstractExpressionNode::trimPart()`.
fn trim_part(part: &[u8]) -> Vec<u8> {
    trim_chars(part, b" \t\n\r\0\x0b{}")
}

/// `AbstractExpressionNode::getTemplateVariableOrValueItself()`.
fn variable_or_value(candidate: &[u8], context: &RenderingContext) -> Result<Value> {
    let variables = context.variable_provider().get_all();
    let provider = crate::variables::StandardVariableProvider::new(variables);
    let suspect = crate::variables::VariableProvider::get_by_path(&provider, candidate)?;
    Ok(if suspect.is_null() {
        Value::String(candidate.to_vec())
    } else {
        suspect
    })
}

/// `CastingExpressionNode`.
pub struct CastingExpression;

const VALID_TYPES: [&str; 6] = ["integer", "boolean", "string", "float", "array", "DateTime"];

fn is_valid_type(value: &Value) -> bool {
    VALID_TYPES
        .iter()
        .any(|t| php::loose_equals(value, &Value::from(*t)))
}

fn convert_to_array(value: Value) -> Result<Array> {
    match &value {
        Value::Array(a) => return Ok(a.clone()),
        Value::String(s) if string::find(s, b",", 0).is_some_and(|p| p > 0) => {
            return Ok(string::explode(b",", s, i64::MAX)?
                .into_iter()
                .map(|part| Value::String(string::trim(&part).to_vec()))
                .collect());
        }
        Value::Object(o) if o.instance_of("Iterator") => {
            return php::iterator_to_array(&value, true);
        }
        Value::Object(o) if o.has_method("toArray") => {
            return Ok(typo3_php::operators::to_array(
                &o.call_method("toArray", Vec::new())?,
            ));
        }
        Value::Bool(_) => return Ok(Array::new()),
        _ => {}
    }
    Ok(std::iter::once(value).collect())
}

impl ExpressionNodeType for CastingExpression {
    fn class_name(&self) -> &str {
        "TYPO3Fluid\\Fluid\\Core\\Parser\\SyntaxTree\\Expression\\CastingExpressionNode"
    }

    fn detection_expression(&self) -> &[u8] {
        CASTING_DETECTION
    }

    fn evaluate_expression(
        &self,
        context: &RenderingContext,
        expression: &[u8],
        _matches: &[Vec<u8>],
    ) -> Result<Value> {
        let expression = trim_chars(expression, b"{}");
        let parts = string::explode(b" as ", &expression, i64::MAX)?;
        let variable = variable_or_value(&parts[0], context)?;
        let Some(type_name) = parts.get(1) else {
            php::warning("Undefined array key 1");
            return Err(Exception::new(
                "TypeError",
                "TYPO3Fluid\\Fluid\\Core\\Variables\\StandardVariableProvider::getByPath(): Argument #1 ($path) must be of type string, null given",
                0,
            ));
        };
        let mut type_value = Value::String(type_name.clone());
        if !is_valid_type(&type_value) {
            type_value = variable_or_value(type_name, context)?;
        }
        if !is_valid_type(&type_value) {
            return Err(expression_exception(format!(
                "Invalid target conversion type \"{}\" specified in casting expression \"{{{}}}\".",
                String::from_utf8_lossy(&php::to_string(&type_value)?),
                String::from_utf8_lossy(&expression)
            )));
        }
        let Value::String(type_name) = type_value else {
            return Err(Exception::new(
                "TypeError",
                format!(
                    "TYPO3Fluid\\Fluid\\Core\\Parser\\SyntaxTree\\Expression\\CastingExpressionNode::convertStatic(): Argument #2 ($type) must be of type string, {} given",
                    php::debug_type(&type_value)
                ),
                0,
            ));
        };
        Ok(match type_name.as_slice() {
            b"integer" => Value::Int(php::to_int(&variable)),
            b"boolean" => Value::Bool(variable.to_bool()),
            b"string" => Value::String(php::to_string(&variable)?),
            b"float" => Value::Float(php::to_float(&variable)),
            b"array" => Value::Array(convert_to_array(variable)?),
            b"DateTime" => {
                return Err(Exception::new(
                    "LogicException",
                    "Casting to DateTime is not supported by the Rust port",
                    0,
                ));
            }
            _ => Value::Null,
        })
    }
}

/// `MathExpressionNode`.
pub struct MathExpression;

fn math_operand(value: Value) -> Value {
    let int = Value::Int(php::to_int(&value));
    if php::loose_equals(&value, &int) {
        int
    } else {
        Value::Float(php::to_float(&value))
    }
}

impl ExpressionNodeType for MathExpression {
    fn class_name(&self) -> &str {
        "TYPO3Fluid\\Fluid\\Core\\Parser\\SyntaxTree\\Expression\\MathExpressionNode"
    }

    fn detection_expression(&self) -> &[u8] {
        MATH_DETECTION
    }

    fn evaluate_expression(
        &self,
        context: &RenderingContext,
        expression: &[u8],
        _matches: &[Vec<u8>],
    ) -> Result<Value> {
        let tokens: Vec<Vec<u8>> =
            pcre::preg_match_all(br"/([+\-*\^\/\%]|[_a-zA-Z0-9\.]+)/s", expression)
                .unwrap_or_default()
                .iter()
                .map(|m| string::trim(m.get(0).unwrap_or_default()).to_vec())
                .collect();
        let mut tokens = tokens.into_iter();
        let first = tokens.next().unwrap_or_default();
        let mut result = math_operand(variable_or_value(&first, context)?);
        let mut operator: Option<Vec<u8>> = None;
        for part in tokens {
            if matches!(part.as_slice(), b"*" | b"^" | b"-" | b"+" | b"/" | b"%") {
                operator = Some(part);
                continue;
            }
            let part = math_operand(variable_or_value(&part, context)?);
            result = evaluate_operation(&result, operator.as_deref(), &part)?;
        }
        Ok(result)
    }
}

fn evaluate_operation(left: &Value, operator: Option<&[u8]>, right: &Value) -> Result<Value> {
    let op = match operator {
        Some(b"%") => return Ok(php::with(|w| modulo(left, right, w))?),
        Some(b"-") => Arithmetic::Sub,
        Some(b"+") => Arithmetic::Add,
        Some(b"*") => Arithmetic::Mul,
        Some(b"/") => {
            if php::loose_equals(right, &Value::Int(0)) {
                return Ok(Value::Int(0));
            }
            Arithmetic::Div
        }
        Some(b"^") => Arithmetic::Pow,
        _ => return Ok(Value::Int(0)),
    };
    Ok(php::with(|w| arithmetic(op, left, right, w))?)
}

/// `TernaryExpressionNode`.
pub struct TernaryExpression;

/// `TernaryExpressionNode::getTemplateVariableOrValueItself()`.
fn ternary_variable_or_value(candidate: &[u8], context: &RenderingContext) -> Result<Value> {
    let suspect = variable_or_value(candidate, context)?;
    if let Value::String(s) = &suspect
        && s == candidate
    {
        return Ok(Value::String(unquote_string(s)));
    }
    Ok(suspect)
}

impl ExpressionNodeType for TernaryExpression {
    fn class_name(&self) -> &str {
        "TYPO3Fluid\\Fluid\\Core\\Parser\\SyntaxTree\\Expression\\TernaryExpressionNode"
    }

    fn detection_expression(&self) -> &[u8] {
        TERNARY_DETECTION
    }

    fn evaluate_expression(
        &self,
        context: &RenderingContext,
        expression: &[u8],
        _matches: &[Vec<u8>],
    ) -> Result<Value> {
        let parts: Vec<Vec<u8>> = pcre::preg_split(br"/([\?:])/s", expression, -1, 0)
            .unwrap_or_default()
            .iter()
            .map(|p| trim_part(p))
            .collect();
        let part = |i: usize| -> Vec<u8> {
            match parts.get(i) {
                Some(p) => p.clone(),
                None => {
                    php::warning(format!("Undefined array key {i}"));
                    Vec::new()
                }
            }
        };
        let check = part(0);
        let mut then = part(1);
        let otherwise = part(2);
        if then.is_empty() {
            let first = match check.first() {
                Some(c) => *c,
                None => {
                    php::warning("Uninitialized string offset 0");
                    0
                }
            };
            then = if first == b'!' {
                otherwise.clone()
            } else {
                check.clone()
            };
        }
        let gathered = gather_ternary_context(context, expression)?;
        let result = BooleanParser::new().evaluate(&check, &gathered)?;
        let chosen = if result.to_bool() { then } else { otherwise };
        ternary_variable_or_value(&unquote_string(&chosen), context)
    }
}

/// `TernaryExpressionNode::gatherContext()`.
fn gather_ternary_context(context: &RenderingContext, expression: &[u8]) -> Result<Array> {
    let mut gathered = Array::new();
    for found in pcre::preg_match_all(TERNARY_VARIABLES, expression).unwrap_or_default() {
        let variable = found.get(1).unwrap_or_default();
        let lower = variable.to_ascii_lowercase();
        if lower == b"true" || lower == b"false" || variable.is_empty() || variable == b"0" {
            continue;
        }
        let value = ternary_variable_or_value(variable, context)?;
        gathered.insert(Key::from_bytes(variable), value);
    }
    Ok(gathered)
}
