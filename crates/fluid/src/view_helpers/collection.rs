//! Array, string and number ViewHelpers.

use std::cell::Cell;

use typo3_php::format::{RoundingMode, round};
use typo3_php::{Array, Key, Value, string};

use super::{class, not_array};
use crate::error::{Exception, Result};
use crate::php;
use crate::view_helper::{
    ArgumentDefinition as Arg, ArgumentDefinitions, Invocation, ViewHelper, render_condition,
};

fn value_or_children(this: &Invocation, name: &str) -> Result<Value> {
    let value = this.argument(name);
    if value.is_null() {
        this.render_children()
    } else {
        Ok(value)
    }
}

fn iterable_value(this: &Invocation, code: i64) -> Result<Array> {
    let value = value_or_children(this, "value")?;
    if value.is_null() || !php::is_iterable(&value) {
        return Err(not_array(
            this.view_helper().class_name(),
            "value",
            "array",
            &value,
            code,
        ));
    }
    php::iterator_to_array(&value, true)
}

/// `f:count`.
#[derive(Default)]
pub struct Count;

impl ViewHelper for Count {
    class!("CountViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(Arg::new(
            "subject",
            "array",
            "Countable subject, array or \\Countable",
        ))?;
        Ok(())
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn escape_children(&self) -> Option<bool> {
        Some(false)
    }

    fn content_argument_name(&self) -> Option<&str> {
        Some("subject")
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let countable = this.render_children()?;
        if countable.is_null() {
            return Ok(Value::Int(0));
        }
        match php::count(&countable) {
            Some(count) => Ok(Value::Int(count)),
            None => Err(Exception::invalid_argument_value(
                format!(
                    "Subject given to f:count() is not countable (type: {})",
                    php::type_or_class(&countable)
                ),
                0,
            )),
        }
    }
}

/// `f:first`.
#[derive(Default)]
pub struct First;

impl ViewHelper for First {
    class!("FirstViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(Arg::new("value", "array", ""))?;
        Ok(())
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let values = iterable_value(this, 1712220569)?;
        Ok(values.values().next().cloned().unwrap_or(Value::Null))
    }
}

/// `f:last`.
#[derive(Default)]
pub struct Last;

impl ViewHelper for Last {
    class!("LastViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(Arg::new("value", "array", ""))?;
        Ok(())
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let values = iterable_value(this, 1712221620)?;
        Ok(values.values().last().cloned().unwrap_or(Value::Null))
    }
}

/// `f:split`.
#[derive(Default)]
pub struct Split;

impl ViewHelper for Split {
    class!("SplitViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(Arg::new("value", "string", "The string to explode"))?;
        arguments.register(
            Arg::new("separator", "string", "Separator string to explode with").required(),
        )?;
        arguments.register(
            Arg::new(
                "limit",
                "int",
                "If limit is positive, a maximum of $limit items will be returned. If limit is negative, all items except for the last $limit items will be returned. 0 will be treated as 1.",
            )
            .default(i64::MAX),
        )?;
        Ok(())
    }

    fn escape_children(&self) -> Option<bool> {
        Some(false)
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let value = value_or_children(this, "value")?;
        let Value::String(value) = value else {
            let mut message = b"Value to be split must be a string: ".to_vec();
            message.extend_from_slice(&php::to_string(&value)?);
            return Err(Exception::invalid_argument_value(
                String::from_utf8_lossy(&message),
                1705250408,
            ));
        };
        let separator = php::to_string(&this.argument("separator"))?;
        let limit = php::to_int(&this.argument("limit"));
        let parts = string::explode(&separator, &value, limit)?;
        Ok(Value::Array(parts.into_iter().map(Value::String).collect()))
    }
}

fn implode(separator: &[u8], values: &[Value]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    for (i, value) in values.iter().enumerate() {
        if i > 0 {
            out.extend_from_slice(separator);
        }
        out.extend_from_slice(&php::to_string(value)?);
    }
    Ok(out)
}

/// `f:join`.
#[derive(Default)]
pub struct Join;

impl ViewHelper for Join {
    class!("JoinViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(Arg::new("value", "array", "An array"))?;
        arguments.register(Arg::new("separator", "string", "The separator").default(""))?;
        arguments.register(Arg::new(
            "separatorLast",
            "string",
            "The separator for the last pair.",
        ))?;
        Ok(())
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let value = value_or_children(this, "value")?;
        let separator = match this.argument("separator") {
            Value::Null => Vec::new(),
            other => php::to_string(&other)?,
        };
        let separator_last = this.argument("separatorLast");
        if value.is_null() || !php::is_iterable(&value) {
            return Err(not_array(
                this.view_helper().class_name(),
                "value",
                "array",
                &value,
                1256475113,
            ));
        }
        let values = php::iterator_to_array(&value, true)?;
        let list: Vec<Value> = values.values().cloned().collect();
        if list.len() < 2 {
            return Ok(Value::String(php::to_string(
                list.last().unwrap_or(&Value::Null),
            )?));
        }
        let last_separator = match &separator_last {
            Value::Null => None,
            other => Some(php::to_string(other)?),
        };
        match last_separator {
            Some(last) if last != separator => {
                let mut out = implode(&separator, &list[..list.len() - 1])?;
                out.extend_from_slice(&last);
                let index = Key::Int(list.len() as i64 - 1);
                let final_value = match values.get(&index) {
                    Some(value) => value.clone(),
                    None => {
                        php::warning(format!("Undefined array key {}", list.len() - 1));
                        Value::Null
                    }
                };
                out.extend_from_slice(&php::to_string(&final_value)?);
                Ok(Value::String(out))
            }
            _ => Ok(Value::String(implode(&separator, &list)?)),
        }
    }
}

/// `f:replace`.
#[derive(Default)]
pub struct Replace;

fn string_list(value: &Value) -> Result<Vec<Vec<u8>>> {
    match php::iterate(value) {
        Some(items) => items.iter().map(|(_, v)| php::to_string(v)).collect(),
        None => Ok(vec![php::to_string(value)?]),
    }
}

impl ViewHelper for Replace {
    class!("ReplaceViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(Arg::new("value", "string", ""))?;
        arguments.register(Arg::new("search", "mixed", ""))?;
        arguments.register(Arg::new("replace", "mixed", "").required())?;
        Ok(())
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let value = value_or_children(this, "value")?;
        let search = this.argument("search");
        let replace = this.argument("replace");
        if !value.is_null() && !php::is_scalar(&value) && !php::is_stringable(&value) {
            return Err(Exception::invalid_argument_value(
                "A stringable value must be provided.",
                1710441987,
            ));
        }
        let (search, replace) = if search.is_null() {
            if !php::is_iterable(&replace) {
                return Err(Exception::invalid_argument_value(
                    format!(
                        "Argument \"replace\" must be iterable to be used without \"search\" argument, \"{}\" given instead.",
                        php::debug_type(&replace)
                    ),
                    1710441988,
                ));
            }
            let pairs = php::iterator_to_array(&replace, true)?;
            let keys: Vec<Vec<u8>> = pairs
                .iter()
                .map(|(k, _)| php::to_string(&k.to_value()))
                .collect::<Result<_>>()?;
            let values: Vec<Vec<u8>> = pairs.values().map(php::to_string).collect::<Result<_>>()?;
            (keys, values)
        } else {
            if !php::is_iterable(&search) && !php::is_scalar(&search) {
                return Err(Exception::invalid_argument_value(
                    format!(
                        "Argument \"search\" must be either iterable or scalar, \"{}\" given instead.",
                        php::debug_type(&search)
                    ),
                    1710441989,
                ));
            }
            if !php::is_iterable(&replace) && !php::is_scalar(&replace) {
                return Err(Exception::invalid_argument_value(
                    format!(
                        "Argument \"replace\" must be either iterable or scalar, \"{}\" given instead.",
                        php::debug_type(&replace)
                    ),
                    1710441990,
                ));
            }
            let search = string_list(&search)?;
            let replace = string_list(&replace)?;
            if search.len() != replace.len() {
                return Err(Exception::invalid_argument_value(
                    "Count of \"search\" and \"replace\" arguments must be the same.",
                    1710441991,
                ));
            }
            (search, replace)
        };
        let subject = php::to_string(&value)?;
        Ok(Value::String(string::str_replace(
            &search, &replace, &subject,
        )))
    }
}

/// `f:range`.
#[derive(Default)]
pub struct Range;

impl ViewHelper for Range {
    class!("RangeViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments
            .register(Arg::new("start", "integer", "First value of the sequence.").required())?;
        arguments.register(
            Arg::new("end", "integer", "Last possible value of the sequence.").required(),
        )?;
        arguments.register(
            Arg::new(
                "step",
                "integer",
                "indicates by how much the produced sequence is progressed between values of the sequence.",
            )
            .default(1),
        )?;
        Ok(())
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let step = this.argument("step");
        if matches!(step, Value::Int(0)) {
            return Err(Exception::invalid_argument_value(
                format!(
                    "The argument \"step\" cannot be 0 in view helper \"{}\".",
                    this.view_helper().class_name()
                ),
                1754596304,
            ));
        }
        for (position, name) in [(1, "start"), (2, "end"), (3, "step")] {
            let value = this.argument(name);
            if !matches!(value, Value::Int(_) | Value::Float(_) | Value::String(_)) {
                let expected = if position == 3 {
                    "int|float"
                } else {
                    "string|int|float"
                };
                return Err(Exception::new(
                    "TypeError",
                    format!(
                        "range(): Argument #{position} (${name}) must be of type {expected}, {} given",
                        php::debug_type(&value)
                    ),
                    0,
                ));
            }
        }
        let start = php::to_int(&this.argument("start"));
        let end = php::to_int(&this.argument("end"));
        let step = php::to_int(&step);
        let negative = step < 0;
        let step = step.unsigned_abs();
        let value_error = |message: &str| {
            Exception::new(
                "ValueError",
                format!("range(): Argument #3 ($step) {message}"),
                0,
            )
        };
        if start == end {
            return Ok(Value::Array(std::iter::once(Value::Int(start)).collect()));
        }
        if step == 0 {
            return Err(value_error("cannot be 0"));
        }
        let span = (i128::from(end) - i128::from(start)).unsigned_abs();
        if start < end && negative {
            return Err(value_error("must be greater than 0 for increasing ranges"));
        }
        if span < u128::from(step) {
            return Err(value_error(
                "must be less than the range spanned by argument #1 ($start) and argument #2 ($end)",
            ));
        }
        let mut values = Array::new();
        let mut current = i128::from(start);
        let step = i128::from(step);
        while (start < end && current <= i128::from(end))
            || (start > end && current >= i128::from(end))
        {
            values.push(Value::Int(current as i64));
            current += if start < end { step } else { -step };
        }
        Ok(Value::Array(values))
    }
}

fn condition_arguments(arguments: &mut ArgumentDefinitions) -> Result<()> {
    super::control::register_condition_arguments(arguments)
}

/// `f:contains`.
#[derive(Default)]
pub struct Contains;

impl ViewHelper for Contains {
    class!("ContainsViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        condition_arguments(arguments)?;
        arguments
            .register(Arg::new("value", "mixed", "The value to check for (needle)").required())?;
        arguments.register(
            Arg::new(
                "subject",
                "mixed",
                "The string or array that might contain the value (haystack)",
            )
            .required(),
        )?;
        Ok(())
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let subject = this.argument("subject");
        let value = this.argument("value");
        let class = this.view_helper().class_name();
        let verdict = if php::is_scalar(&subject) {
            if !php::is_scalar(&value) && !php::is_stringable(&value) {
                return Err(Exception::invalid_argument_value(
                    format!(
                        "If the argument \"subject\" is a string, then \"value\" must be scalar, but it is of type \"{}\" in view helper \"{class}\".",
                        php::debug_type(&value)
                    ),
                    1754978401,
                ));
            }
            string::find(&php::to_string(&subject)?, &php::to_string(&value)?, 0).is_some()
        } else {
            if !php::is_iterable(&subject) {
                return Err(Exception::invalid_argument_value(
                    format!(
                        "The argument \"subject\" must be either a scalar value or an array/iterator, but is of type \"{}\" in view helper \"{class}\".",
                        php::debug_type(&subject)
                    ),
                    1754978402,
                ));
            }
            php::iterator_to_array(&subject, true)?
                .values()
                .any(|item| php::loose_equals(item, &value))
        };
        render_condition(this, verdict)
    }
}

fn string_argument(
    this: &Invocation,
    name: &str,
    function: &str,
    position: usize,
    parameter: &str,
) -> Result<Vec<u8>> {
    match this.argument(name) {
        Value::String(s) => Ok(s),
        other => Err(Exception::new(
            "TypeError",
            format!(
                "{function}(): Argument #{position} (${parameter}) must be of type string, {} given",
                php::debug_type(&other)
            ),
            0,
        )),
    }
}

/// `f:startsWith`.
#[derive(Default)]
pub struct StartsWith;

impl ViewHelper for StartsWith {
    class!("StartsWithViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        condition_arguments(arguments)?;
        arguments.register(Arg::new("subject", "string", "String to search in").required())?;
        arguments.register(
            Arg::new(
                "search",
                "string",
                "String to search in subject at the beginning",
            )
            .required(),
        )?;
        Ok(())
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let subject = string_argument(this, "subject", "str_starts_with", 1, "haystack")?;
        let search = string_argument(this, "search", "str_starts_with", 2, "needle")?;
        render_condition(this, subject.starts_with(&search))
    }
}

/// `f:endsWith`.
#[derive(Default)]
pub struct EndsWith;

impl ViewHelper for EndsWith {
    class!("EndsWithViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        condition_arguments(arguments)?;
        arguments.register(Arg::new("subject", "string", "String to search in").required())?;
        arguments.register(
            Arg::new(
                "search",
                "string",
                "String to search in subject at the beginning",
            )
            .required(),
        )?;
        Ok(())
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let subject = string_argument(this, "subject", "str_ends_with", 1, "haystack")?;
        let search = string_argument(this, "search", "str_ends_with", 2, "needle")?;
        render_condition(this, subject.ends_with(&search))
    }
}

/// `f:flatten`.
#[derive(Default)]
pub struct Flatten;

fn flatten_into(array: &Array, out: &mut Array) {
    for value in array.values() {
        match value {
            Value::Array(inner) => flatten_into(inner, out),
            other => out.push(other.clone()),
        }
    }
}

impl ViewHelper for Flatten {
    class!("FlattenViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(Arg::new("value", "array", "An array"))?;
        Ok(())
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let values = iterable_value(this, 1750878602)?;
        let mut out = Array::new();
        flatten_into(&values, &mut out);
        Ok(Value::Array(out))
    }
}

/// `array_merge_recursive()` of two arrays.
fn merge_recursive(dest: &mut Array, src: &Array) {
    for (key, value) in src.iter() {
        match key {
            Key::String(_) if dest.get(key).is_some() => {
                let existing = dest.get(key).cloned().unwrap_or(Value::Null);
                let mut target = match existing {
                    Value::Null => std::iter::once(Value::Null).collect(),
                    other => typo3_php::operators::to_array(&other),
                };
                let source = match value {
                    Value::Object(_) => Value::Array(typo3_php::operators::to_array(value)),
                    other => other.clone(),
                };
                match &source {
                    Value::Array(inner) => merge_recursive(&mut target, inner),
                    other => target.push(other.clone()),
                }
                dest.insert(key.clone(), Value::Array(target));
            }
            Key::String(_) => dest.insert(key.clone(), value.clone()),
            Key::Int(_) => dest.push(value.clone()),
        }
    }
}

/// `f:merge`.
#[derive(Default)]
pub struct Merge;

impl ViewHelper for Merge {
    class!("MergeViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(Arg::new("array", "array", "The array to merge into"))?;
        arguments.register(Arg::new("with", "array", "Array to be merged"))?;
        arguments.register(
            Arg::new(
                "recursive",
                "boolean",
                "Whether to merge arrays recursively",
            )
            .default(false),
        )?;
        Ok(())
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let class = this.view_helper().class_name();
        let array = value_or_children(this, "array")?;
        if !php::is_iterable(&array) {
            return Err(not_array(class, "array", "array", &array, 1755316529));
        }
        let array = php::iterator_to_array(&array, true)?;
        let mut with = this.argument("with");
        if with.is_null() {
            with = Value::Array(Array::new());
        }
        if !php::is_iterable(&with) {
            return Err(not_array(class, "with", "array", &with, 1755316530));
        }
        let with = php::iterator_to_array(&with, true)?;
        if this.argument("recursive").to_bool() {
            let mut dest = Array::new();
            merge_recursive(&mut dest, &array);
            merge_recursive(&mut dest, &with);
            return Ok(Value::Array(dest));
        }
        Ok(Value::Array(crate::variables::array_merge(&array, &with)))
    }
}

/// `f:shuffle`; the order of the result is random, as upstream.
#[derive(Default)]
pub struct Shuffle {
    seed: Cell<u64>,
}

impl ViewHelper for Shuffle {
    class!("ShuffleViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(Arg::new("value", "array", "An array"))?;
        Ok(())
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let values = iterable_value(this, 1750881571)?;
        let mut list: Vec<Value> = values.values().cloned().collect();
        let mut seed = self.seed.get()
            ^ (list.len() as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)
            ^ 0x2545_f491_4f6c_dd1d;
        for i in (1..list.len()).rev() {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            list.swap(i, (seed % (i as u64 + 1)) as usize);
        }
        self.seed.set(seed);
        Ok(Value::Array(list.into_iter().collect()))
    }
}

/// `f:length`.
#[derive(Default)]
pub struct Length;

impl ViewHelper for Length {
    class!("LengthViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(Arg::new("value", "mixed", "An string"))?;
        arguments.register(Arg::new("encoding", "string", "Character encoding"))?;
        Ok(())
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let value = value_or_children(this, "value")?;
        if !php::is_scalar(&value) {
            return Err(not_array(
                this.view_helper().class_name(),
                "value",
                "string",
                &value,
                1754637887,
            ));
        }
        let text = php::to_string(&value)?;
        let encoding = this.argument("encoding");
        let length = match &encoding {
            Value::Null => string::mb_strlen(&text),
            other => {
                let name = php::to_string(other)?;
                match name.to_ascii_lowercase().as_slice() {
                    b"utf-8" | b"utf8" => string::mb_strlen(&text),
                    b"8bit" | b"ascii" | b"iso-8859-1" | b"latin1" | b"windows-1252"
                    | b"cp1252" => text.len(),
                    _ => {
                        return Err(Exception::new(
                            "ValueError",
                            format!(
                                "mb_strlen(): Argument #2 ($encoding) must be a valid encoding, \"{}\" given",
                                String::from_utf8_lossy(&name)
                            ),
                            0,
                        ));
                    }
                }
            }
        };
        Ok(Value::Int(length as i64))
    }
}

fn extreme(this: &Invocation, code: i64, max: bool) -> Result<Value> {
    let values = iterable_value(this, code)?;
    let mut result: Option<Value> = None;
    for value in values.values() {
        result = Some(match result {
            None => value.clone(),
            Some(current) => {
                let ordering = php::compare(&current, value);
                if (max && ordering < 0) || (!max && ordering > 0) {
                    value.clone()
                } else {
                    current
                }
            }
        });
    }
    Ok(result.unwrap_or(Value::Null))
}

/// `f:max`.
#[derive(Default)]
pub struct Max;

impl ViewHelper for Max {
    class!("MaxViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(Arg::new("value", "array", "An array"))?;
        Ok(())
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        extreme(this, 1756178710, true)
    }
}

/// `f:min`.
#[derive(Default)]
pub struct Min;

impl ViewHelper for Min {
    class!("MinViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(Arg::new("value", "array", "An array"))?;
        Ok(())
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        extreme(this, 1756016877, false)
    }
}

/// `f:floor`.
#[derive(Default)]
pub struct Floor;

impl ViewHelper for Floor {
    class!("FloorViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(Arg::new(
            "value",
            "float",
            "The number that should be rounded down",
        ))?;
        Ok(())
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        Ok(Value::Float(
            php::to_float(&value_or_children(this, "value")?).floor(),
        ))
    }
}

/// `f:ceil`.
#[derive(Default)]
pub struct Ceil;

impl ViewHelper for Ceil {
    class!("CeilViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(Arg::new(
            "value",
            "float",
            "The number that should be rounded up",
        ))?;
        Ok(())
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        Ok(Value::Float(
            php::to_float(&value_or_children(this, "value")?).ceil(),
        ))
    }
}

/// `f:round` with the rounding modes PHP 8.3 supports.
#[derive(Default)]
pub struct Round;

impl ViewHelper for Round {
    class!("RoundViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(Arg::new(
            "value",
            "float",
            "The number that should be rounded",
        ))?;
        arguments.register(Arg::new("precision", "int", "Rounding precision").default(2))?;
        arguments.register(
            Arg::new("roundingMode", "string", "Rounding mode").default("HalfAwayFromZero"),
        )?;
        Ok(())
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let value = php::to_float(&value_or_children(this, "value")?);
        let mode = match this.argument("roundingMode") {
            Value::String(s) if s == b"HalfTowardsZero" => RoundingMode::HalfDown,
            Value::String(s) if s == b"HalfEven" => RoundingMode::HalfEven,
            Value::String(s) if s == b"HalfOdd" => RoundingMode::HalfOdd,
            _ => RoundingMode::HalfUp,
        };
        let precision = php::to_int(&this.argument("precision"));
        Ok(Value::Float(round(value, precision, mode)))
    }
}
