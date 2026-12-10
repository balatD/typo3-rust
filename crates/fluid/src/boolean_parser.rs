//! `BooleanParser`: Fluid's recursive descent evaluator for condition expressions.

use typo3_php::{Array, Key, Value, compare, operators, pcre};

use crate::error::{Exception, Result};
use crate::node::UNSAFE_HTML;
use crate::patterns::BOOLEAN_TOKENS;
use crate::php;

const COMPARATORS: [&str; 9] = ["==", "===", "!==", "!=", "<=", ">=", "<", ">", "%"];

/// Evaluates an expression such as `{node0} == 'x' && !{node1}` against a context array.
/// Positions count characters like the `mb_*` functions upstream.
#[derive(Default)]
pub struct BooleanParser {
    cursor: usize,
    expression: Vec<char>,
    raw: Vec<u8>,
    context: Array,
}

fn chars_to_bytes(chars: &[char]) -> Vec<u8> {
    chars.iter().collect::<String>().into_bytes()
}

impl BooleanParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// `evaluate($expression, $context)`.
    pub fn evaluate(&mut self, expression: &[u8], context: &Array) -> Result<Value> {
        self.context = context.clone();
        self.raw = expression.to_vec();
        self.expression = String::from_utf8_lossy(expression).chars().collect();
        self.cursor = 0;
        self.parse_or()
    }

    fn peek(&self, include_whitespace: bool) -> Result<Vec<u8>> {
        let rest = chars_to_bytes(&self.expression[self.cursor.min(self.expression.len())..]);
        let found = match pcre::preg_match(BOOLEAN_TOKENS, &rest) {
            Ok(Some(found)) => found,
            _ => {
                php::warning("Undefined array key 1");
                return Err(Exception::new(
                    "TypeError",
                    "TYPO3Fluid\\Fluid\\Core\\Parser\\BooleanParser::peek(): Return value must be of type string, null returned",
                    0,
                ));
            }
        };
        Ok(found
            .get(if include_whitespace { 0 } else { 1 })
            .unwrap_or_default()
            .to_vec())
    }

    fn consume(&mut self, token: &[u8]) {
        let token: Vec<char> = String::from_utf8_lossy(token).chars().collect();
        if token.is_empty() {
            return;
        }
        let start = self.cursor.min(self.expression.len());
        let position = self.expression[start..]
            .windows(token.len())
            .position(|window| window == token.as_slice())
            .map(|p| p + start);
        self.cursor = position.unwrap_or(0) + token.len();
    }

    fn parse_or(&mut self) -> Result<Value> {
        let mut x = self.parse_and()?;
        loop {
            let token = self.peek(false)?;
            if !Value::String(token.clone()).to_bool()
                || !matches!(token.to_ascii_lowercase().as_slice(), b"||" | b"or")
            {
                break;
            }
            self.consume(&token);
            let y = self.parse_and()?;
            x = Value::Bool(x.to_bool() || y.to_bool());
        }
        Ok(x)
    }

    fn parse_and(&mut self) -> Result<Value> {
        let mut x = self.parse_compare(false)?;
        loop {
            let token = self.peek(false)?;
            if !Value::String(token.clone()).to_bool()
                || !matches!(token.to_ascii_lowercase().as_slice(), b"&&" | b"and")
            {
                break;
            }
            self.consume(&token);
            let y = self.parse_compare(false)?;
            x = Value::Bool(x.to_bool() && y.to_bool());
        }
        Ok(x)
    }

    fn parse_compare(&mut self, strict: bool) -> Result<Value> {
        let start = self.cursor;
        let mut x = self.parse_not(strict)?;
        loop {
            let comparator = self.peek(false)?;
            let Some(comparator) = COMPARATORS.iter().find(|c| c.as_bytes() == comparator) else {
                break;
            };
            self.consume(comparator.as_bytes());
            if !strict && (*comparator == "===" || *comparator == "!==") {
                self.cursor = start;
                return self.parse_compare(true);
            }
            let y = self.parse_not(strict)?;
            x = evaluate_compare(&x, &y, comparator)?;
        }
        Ok(x)
    }

    fn parse_not(&mut self, strict: bool) -> Result<Value> {
        if self.peek(false)? == b"!" {
            self.consume(b"!");
            let x = self.parse_not(strict)?;
            return Ok(Value::Bool(!x.to_bool()));
        }
        self.parse_bracket(strict)
    }

    fn parse_bracket(&mut self, strict: bool) -> Result<Value> {
        if self.peek(false)? == b"(" {
            self.consume(b"(");
            let result = self.parse_or()?;
            self.consume(b")");
            return Ok(result);
        }
        self.parse_string(strict)
    }

    fn parse_string(&mut self, strict: bool) -> Result<Value> {
        let token = self.peek(false)?;
        if token == b"'" || token == b"\"" {
            let quote = token;
            let mut string = quote.clone();
            self.consume(&quote);
            loop {
                let t = self.peek(true)?;
                if typo3_php::string::trim(&t) == quote.as_slice() {
                    break;
                }
                self.consume(&t);
                string.extend_from_slice(&t);
                if t.is_empty() {
                    return Err(Exception::parser(
                        format!(
                            "Closing string token expected in boolean expression \"{}\".",
                            String::from_utf8_lossy(&self.raw)
                        ),
                        1697479462,
                    ));
                }
            }
            self.consume(&quote);
            string.extend_from_slice(&quote);
            return self.evaluate_term(&string, strict);
        }
        let token = self.peek(false)?;
        self.consume(&token);
        self.evaluate_term(&token, strict)
    }

    fn evaluate_term(&self, x: &[u8], strict: bool) -> Result<Value> {
        let isset = self
            .context
            .get(&Key::from_bytes(x))
            .is_some_and(|v| !v.is_null());
        let text = String::from_utf8_lossy(x);
        if isset || (text.starts_with('{') && text.ends_with('}')) {
            let name = trim_chars(x, b"{}");
            let value = match self.context.get(&Key::from_bytes(&name)) {
                Some(value) => value.clone(),
                None => {
                    php::warning(match Key::from_bytes(&name) {
                        Key::Int(i) => format!("Undefined array key {i}"),
                        Key::String(s) => {
                            format!("Undefined array key \"{}\"", String::from_utf8_lossy(&s))
                        }
                    });
                    Value::Null
                }
            };
            return Ok(if strict {
                value
            } else {
                convert_node_to_boolean(value)?
            });
        }
        if typo3_php::php::is_numeric(x).is_some() {
            let value = Value::String(x.to_vec());
            return Ok(if x.contains(&b'.') {
                Value::Float(php::to_float(&value))
            } else {
                Value::Int(php::to_int(&value))
            });
        }
        let lower = typo3_php::string::trim(x).to_ascii_lowercase();
        if lower == b"true" {
            return Ok(Value::Bool(true));
        }
        if lower == b"false" {
            return Ok(Value::Bool(false));
        }
        Ok(Value::String(trim_chars(x, b"'\"")))
    }
}

/// `trim($value, $characters)` for a plain character list.
pub(crate) fn trim_chars(value: &[u8], characters: &[u8]) -> Vec<u8> {
    let start = value.iter().take_while(|c| characters.contains(c)).count();
    let end = value.len()
        - value[start..]
            .iter()
            .rev()
            .take_while(|c| characters.contains(c))
            .count();
    value[start..end].to_vec()
}

/// `BooleanParser::convertNodeToBoolean()`.
pub fn convert_node_to_boolean(value: Value) -> Result<Value> {
    if let Value::Object(object) = &value {
        if let Some(count) = object.count() {
            return Ok(Value::Bool(count > 0));
        }
        if object.instance_of(UNSAFE_HTML) {
            return Ok(Value::String(php::to_string(&value)?));
        }
    }
    Ok(value)
}

fn evaluate_compare(x: &Value, y: &Value, comparator: &str) -> Result<Value> {
    Ok(match comparator {
        "==" => Value::Bool(php::loose_equals(x, y)),
        "===" => Value::Bool(compare::identical(x, y)),
        "!=" => Value::Bool(!php::loose_equals(x, y)),
        "!==" => Value::Bool(!compare::identical(x, y)),
        "<=" => Value::Bool(php::compare(x, y) <= 0),
        ">=" => Value::Bool(php::compare(y, x) <= 0),
        "<" => Value::Bool(php::compare(x, y) < 0),
        ">" => Value::Bool(php::compare(y, x) < 0),
        _ => php::with(|w| operators::modulo(x, y, w))?,
    })
}
