//! `Node::evaluate()` of every node type.

use indexmap::IndexMap;

use crate::compare::{compare, equals, identical};
use crate::error::Warnings;
use crate::functions::{self, StringTest};
use crate::node::{Attribute, Node};
use crate::operators::{self, Arithmetic, Bitwise};
use crate::{Array, Error, Function, Key, Value, php, regex};

pub(crate) struct Evaluator<'a, 'w> {
    pub(crate) functions: &'a IndexMap<String, Function>,
    pub(crate) values: &'a Array,
    pub(crate) warnings: Warnings<'w>,
}

fn dump(node: &Node, w: &mut Warnings) -> String {
    let mut out = Vec::new();
    node.dump(&mut out, w);
    String::from_utf8_lossy(&out).into_owned()
}

impl Evaluator<'_, '_> {
    pub(crate) fn evaluate(&mut self, node: &Node) -> Result<Value, Error> {
        let w = &mut self.warnings;
        Ok(match node {
            Node::Constant(scalar) => scalar.to_value(),
            Node::Name(name) => match self.values.get(&Key::from(name.as_str())) {
                Some(value) => value.clone(),
                None => {
                    w.warning(format!("Undefined array key \"{name}\""));
                    Value::Null
                }
            },
            Node::NullCoalescedName(_) => Value::Null,
            Node::Unary { operator, node } => {
                let value = self.evaluate(node)?;
                let w = &mut self.warnings;
                match *operator {
                    "not" | "!" => Value::Bool(!value.to_bool()),
                    "-" => operators::arithmetic(Arithmetic::Mul, &value, &Value::Int(-1), w)?,
                    "+" => operators::arithmetic(Arithmetic::Mul, &value, &Value::Int(1), w)?,
                    _ => operators::bitwise_not(&value, w)?,
                }
            }
            Node::Binary {
                operator,
                left,
                right,
            } => self.binary(operator, left, right)?,
            Node::Conditional {
                condition,
                then,
                otherwise,
            } => {
                let value = self.evaluate(condition)?;
                if value.to_bool() {
                    match then {
                        Some(then) => self.evaluate(then)?,
                        None => value,
                    }
                } else {
                    self.evaluate(otherwise)?
                }
            }
            Node::NullCoalesce { left, right } => match self.evaluate(left)? {
                Value::Null => self.evaluate(right)?,
                value => value,
            },
            Node::Function { name, arguments } => {
                let mut values = Vec::with_capacity(arguments.len());
                for argument in arguments {
                    values.push(self.evaluate(argument)?);
                }
                let w = &mut self.warnings;
                match &self.functions[name.as_str()] {
                    Function::Constant => functions::constant(&values, w)?,
                    Function::Min => functions::min_max(false, &values, w)?,
                    Function::Max => functions::min_max(true, &values, w)?,
                    Function::Enum => functions::enumeration(&values, w)?,
                    Function::Custom(evaluator) => evaluator(self.values, values)?,
                }
            }
            Node::GetAttr { .. } => self.get_attr(node)?.0,
            Node::Array(elements) => {
                let mut array = Array::new();
                for (key, value) in elements {
                    let key = self.evaluate(key)?;
                    let value = self.evaluate(value)?;
                    array.insert(php::array_key(&key, &mut self.warnings)?, value);
                }
                Value::Array(array)
            }
        })
    }

    fn binary(&mut self, operator: &str, left: &Node, right: &Node) -> Result<Value, Error> {
        let a = self.evaluate(left)?;
        match operator {
            "or" | "||" => return Ok(Value::Bool(a.to_bool() || self.evaluate(right)?.to_bool())),
            "and" | "&&" => return Ok(Value::Bool(a.to_bool() && self.evaluate(right)?.to_bool())),
            _ => {}
        }
        let b = self.evaluate(right)?;
        let w = &mut self.warnings;
        Ok(match operator {
            "xor" => Value::Bool(a.to_bool() != b.to_bool()),
            "in" => Value::Bool(functions::in_array(&a, &b)?),
            "not in" => Value::Bool(!functions::in_array(&a, &b)?),
            "**" => operators::arithmetic(Arithmetic::Pow, &a, &b, w)?,
            ".." => functions::range(&a, &b, w)?,
            "contains" => Value::Bool(functions::string_test(StringTest::Contains, &a, &b, w)?),
            "starts with" => {
                Value::Bool(functions::string_test(StringTest::StartsWith, &a, &b, w)?)
            }
            "ends with" => Value::Bool(functions::string_test(StringTest::EndsWith, &a, &b, w)?),
            "|" => operators::bitwise(Bitwise::Or, &a, &b, w)?,
            "^" => operators::bitwise(Bitwise::Xor, &a, &b, w)?,
            "&" => operators::bitwise(Bitwise::And, &a, &b, w)?,
            "<<" => operators::bitwise(Bitwise::ShiftLeft, &a, &b, w)?,
            ">>" => operators::bitwise(Bitwise::ShiftRight, &a, &b, w)?,
            "==" => Value::Bool(equals(&a, &b, w)),
            "===" => Value::Bool(identical(&a, &b)),
            "!=" => Value::Bool(!equals(&a, &b, w)),
            "!==" => Value::Bool(!identical(&a, &b)),
            // PHP compiles `a > b` as `b < a`, which matters for uncomparable operands.
            "<" => Value::Bool(compare(&a, &b, w) < 0),
            ">" => Value::Bool(compare(&b, &a, w) < 0),
            ">=" => Value::Bool(compare(&b, &a, w) <= 0),
            "<=" => Value::Bool(compare(&a, &b, w) <= 0),
            "+" => operators::arithmetic(Arithmetic::Add, &a, &b, w)?,
            "-" => operators::arithmetic(Arithmetic::Sub, &a, &b, w)?,
            "~" => operators::concat(&a, &b, w)?,
            "*" => operators::arithmetic(Arithmetic::Mul, &a, &b, w)?,
            "/" | "%" => {
                if equals(&Value::Int(0), &b, w) {
                    let message = if operator == "/" {
                        "Division by zero."
                    } else {
                        "Modulo by zero."
                    };
                    return Err(Error::new(Error::DIVISION_BY_ZERO_ERROR, message));
                }
                if operator == "/" {
                    operators::arithmetic(Arithmetic::Div, &a, &b, w)?
                } else {
                    operators::modulo(&a, &b, w)?
                }
            }
            _ => Value::Int(i64::from(matches(&b, &a, w)?)),
        })
    }

    /// Evaluates a `GetAttrNode`; the flag tells whether a null-safe access short-circuited the
    /// chain, which ends the rest of the chain with null as well.
    fn get_attr(&mut self, node: &Node) -> Result<(Value, bool), Error> {
        let Node::GetAttr {
            node: object_node,
            attribute,
            null_coalesce,
        } = node
        else {
            return Ok((self.evaluate(node)?, false));
        };
        let (object, short_circuited) = self.get_attr(object_node)?;
        match attribute {
            Attribute::Property { name, null_safe } => {
                if object.is_null() && (*null_safe || *null_coalesce) {
                    return Ok((Value::Null, true));
                }
                if object.is_null() && short_circuited {
                    return Ok((Value::Null, true));
                }
                if *null_coalesce {
                    let value = match &object {
                        Value::Object(o) => o.property(name).unwrap_or(Value::Null),
                        _ => Value::Null,
                    };
                    return Ok((value, short_circuited));
                }
                let Value::Object(o) = &object else {
                    let message = format!(
                        "Unable to get property \"{name}\" of non-object \"{}\".",
                        dump(object_node, &mut self.warnings)
                    );
                    return Err(Error::runtime(message));
                };
                let value = o.property(name).unwrap_or_else(|| {
                    self.warnings
                        .warning(format!("Undefined property: {}::${name}", o.class_name()));
                    Value::Null
                });
                Ok((value, short_circuited))
            }
            Attribute::Method {
                name,
                null_safe,
                arguments,
            } => {
                if object.is_null() && (*null_safe || short_circuited) {
                    return Ok((Value::Null, true));
                }
                let Value::Object(o) = &object else {
                    let message = format!(
                        "Unable to call method \"{name}\" of non-object \"{}\".",
                        dump(object_node, &mut self.warnings)
                    );
                    return Err(Error::runtime(message));
                };
                if !o.has_method(name) {
                    return Err(Error::runtime(format!(
                        "Unable to call method \"{name}\" of object \"{}\".",
                        o.class_name()
                    )));
                }
                let mut values = Vec::with_capacity(arguments.len());
                for argument in arguments {
                    values.push(self.evaluate(argument)?);
                }
                Ok((o.call_method(name, values)?, short_circuited))
            }
            Attribute::Item(item) => {
                if object.is_null() && short_circuited {
                    return Ok((Value::Null, true));
                }
                let indexable = match object {
                    Value::Array(_) => true,
                    Value::Object(_) => false,
                    _ => *null_coalesce,
                };
                if !indexable {
                    let message = format!(
                        "Unable to get an item of non-array \"{}\".",
                        dump(object_node, &mut self.warnings)
                    );
                    return Err(Error::runtime(message));
                }
                let key = self.evaluate(item)?;
                let value = if *null_coalesce {
                    self.fetch_isset(&object, &key)?
                } else {
                    let Value::Array(array) = &object else {
                        unreachable!("only arrays are indexed outside of ??");
                    };
                    let key = php::array_key(&key, &mut self.warnings)?;
                    array.get(&key).cloned().unwrap_or_else(|| {
                        self.warnings.warning(match &key {
                            Key::Int(i) => format!("Undefined array key {i}"),
                            Key::String(s) => {
                                format!("Undefined array key \"{}\"", String::from_utf8_lossy(s))
                            }
                        });
                        Value::Null
                    })
                };
                Ok((value, short_circuited))
            }
        }
    }

    /// `$container[$key] ?? null`: no warnings for missing keys, string offsets allowed.
    fn fetch_isset(&mut self, container: &Value, key: &Value) -> Result<Value, Error> {
        match container {
            Value::Array(array) => {
                let key = php::array_key(key, &mut self.warnings)?;
                Ok(array.get(&key).cloned().unwrap_or(Value::Null))
            }
            Value::String(s) => {
                let offset = match key {
                    Value::Int(i) => *i,
                    Value::String(k) => match php::numeric(k, true) {
                        Some(php::Numeric {
                            number: php::Number::Int(i),
                            trailing,
                            ..
                        }) => {
                            if trailing {
                                self.warnings.warning(format!(
                                    "Illegal string offset \"{}\"",
                                    String::from_utf8_lossy(k)
                                ));
                            }
                            i
                        }
                        _ => return Ok(Value::Null),
                    },
                    Value::Null | Value::Bool(false) => 0,
                    Value::Bool(true) => 1,
                    Value::Float(f) => php::float_to_int(*f),
                    Value::Array(_) | Value::Object(_) => {
                        return Err(Error::type_error(format!(
                            "Cannot access offset of type {} on string",
                            php::type_name(key)
                        )));
                    }
                };
                let length = s.len() as i64;
                let index = if offset < 0 { length + offset } else { offset };
                Ok(if (0..length).contains(&index) {
                    Value::String(vec![s[index as usize]])
                } else {
                    Value::Null
                })
            }
            _ => Ok(Value::Null),
        }
    }
}

/// `BinaryNode::evaluateMatches(string $regexp, ?string $str): int`.
fn matches(regexp: &Value, subject: &Value, w: &mut Warnings) -> Result<bool, Error> {
    let regexp = match_parameter(regexp, 1, "regexp", false, w)?.unwrap_or_default();
    let subject = match_parameter(subject, 2, "str", true, w)?.unwrap_or_default();
    regex::preg_match(&regexp, &subject).map_err(|warning| {
        let message = [
            b"Regexp \"".as_slice(),
            &regexp,
            b"\" passed to \"matches\" is not valid: ",
            &warning,
        ]
        .concat();
        Error::syntax(&message, 0, b"", None)
    })
}

/// A `string` parameter of a userland method in coercive typing mode.
fn match_parameter(
    value: &Value,
    position: usize,
    name: &str,
    nullable: bool,
    w: &mut Warnings,
) -> Result<Option<Vec<u8>>, Error> {
    let stringable = match value {
        Value::Null if nullable => return Ok(None),
        Value::Null | Value::Array(_) => None,
        Value::Object(o) => o.to_php_string(),
        _ => Some(php::to_string(value, w)?),
    };
    stringable.map(Some).ok_or_else(|| {
        Error::type_error(format!(
            "Symfony\\Component\\ExpressionLanguage\\Node\\BinaryNode::evaluateMatches(): Argument #{position} (${name}) must be of type {}string, {} given",
            if nullable { "?" } else { "" },
            php::value_name(value)
        ))
    })
}
