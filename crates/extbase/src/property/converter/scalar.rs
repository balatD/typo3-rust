//! The converters to simple types and enums.

use std::rc::Rc;

use typo3_php::operators::to_int;
use typo3_php::{Array, Value, Warnings, compare, php, string};

use super::{ARRAY_CONVERTER, FLOAT_CONVERTER};
use crate::domain_object;
use crate::error::Message;
use crate::property::{Converted, PropertyMappingConfiguration, TypeConverter, exception};
use crate::{Error, Extbase, Result};

/// `is_numeric()`: the number.
fn numeric(value: &Value) -> Option<php::Number> {
    match value {
        Value::Int(int) => Some(php::Number::Int(*int)),
        Value::Float(float) => Some(php::Number::Float(*float)),
        Value::String(string) => php::is_numeric(string),
        _ => None,
    }
}

fn is_empty_string(source: &Value) -> Result<bool> {
    Ok(domain_object::string(source)?.is_empty())
}

fn not_convertible(message: &str, code: i64, source: Value) -> Converted {
    let arguments = [source].into_iter().collect();
    Converted::Error(Rc::new(
        Message::error(message, code).with_arguments(arguments),
    ))
}

pub(super) struct ArrayConverter;

impl TypeConverter for ArrayConverter {
    fn source_types(&self) -> &[&str] {
        &["array", "string"]
    }

    fn target_type(&self) -> &str {
        "array"
    }

    fn priority(&self) -> i64 {
        10
    }

    fn convert_from(
        &self,
        source: &Value,
        _: &str,
        _: &Array,
        configuration: &PropertyMappingConfiguration,
        _: &Extbase,
    ) -> Result<Converted> {
        let Value::String(text) = source else {
            return Ok(Converted::Value(source.clone()));
        };
        if text.is_empty() {
            return Ok(Converted::Value(Array::new().into()));
        }
        let option = |name| configuration.configuration_value(ARRAY_CONVERTER, name);
        let Value::String(delimiter) = option("delimiter")? else {
            return Err(exception(
                "TypeConverterException",
                1582877555,
                format!("No delimiter configured for {ARRAY_CONVERTER} and non-empty value given."),
            ));
        };
        let (remove_empty, limit) = match (option("removeEmptyValues")?, option("limit")?) {
            (Value::Null, Value::Null) => (false, 0),
            (Value::Bool(remove), Value::Null) => (remove, 0),
            (Value::Null, Value::Int(limit)) => (false, limit),
            (Value::Bool(remove), Value::Int(limit)) => (remove, limit),
            _ => {
                return Err(Error::unsupported(
                    "options of the ArrayConverter that are neither boolean nor integer",
                ));
            }
        };
        let items = trim_explode(&delimiter, text, remove_empty, limit)?;
        Ok(Converted::Value(items.into()))
    }
}

/// `GeneralUtility::trimExplode()`.
fn trim_explode(delimiter: &[u8], text: &[u8], remove_empty: bool, limit: i64) -> Result<Array> {
    let mut items = string::explode(delimiter, text, i64::MAX)?;
    if remove_empty {
        items.retain(|item| !string::trim(item).is_empty());
    }
    if limit < 0 {
        items.truncate(items.len().saturating_sub(limit.unsigned_abs() as usize));
    } else if limit > 0 {
        let keep = limit as usize - 1;
        if items.len() > keep {
            let tail = items.split_off(keep).join(delimiter);
            items.push(tail);
        }
    }
    Ok(items
        .iter()
        .map(|item| Value::String(string::trim(item).to_vec()))
        .collect())
}

pub(super) struct BooleanConverter;

impl TypeConverter for BooleanConverter {
    fn source_types(&self) -> &[&str] {
        &["boolean", "string"]
    }

    fn target_type(&self) -> &str {
        "boolean"
    }

    fn priority(&self) -> i64 {
        10
    }

    fn convert_from(
        &self,
        source: &Value,
        _: &str,
        _: &Array,
        _: &PropertyMappingConfiguration,
        _: &Extbase,
    ) -> Result<Converted> {
        Ok(Converted::Value(source.to_bool().into()))
    }
}

pub(super) struct FloatConverter;

impl TypeConverter for FloatConverter {
    fn source_types(&self) -> &[&str] {
        &["float", "integer", "string"]
    }

    fn target_type(&self) -> &str {
        "float"
    }

    fn priority(&self) -> i64 {
        10
    }

    fn convert_from(
        &self,
        source: &Value,
        _: &str,
        _: &Array,
        configuration: &PropertyMappingConfiguration,
        _: &Extbase,
    ) -> Result<Converted> {
        if is_empty_string(source)? {
            return Ok(Converted::Value(Value::Null));
        }
        let mut source = source.clone();
        if let Value::String(text) = &source {
            let option = |name| -> Result<Vec<u8>> {
                domain_object::string(&configuration.configuration_value(FLOAT_CONVERTER, name)?)
            };
            source = Value::String(string::str_replace(
                &[option("thousandsSeparator")?, option("decimalPoint")?],
                &[Vec::new(), b".".to_vec()],
                text,
            ));
        }
        Ok(match numeric(&source) {
            Some(php::Number::Int(int)) => Converted::Value(Value::Float(int as f64)),
            Some(php::Number::Float(float)) => Converted::Value(Value::Float(float)),
            None => not_convertible(
                "\"%s\" cannot be converted to a float value.",
                1332934124,
                source,
            ),
        })
    }
}

pub(super) struct IntegerConverter;

impl TypeConverter for IntegerConverter {
    fn source_types(&self) -> &[&str] {
        &["integer", "string"]
    }

    fn target_type(&self) -> &str {
        "integer"
    }

    fn priority(&self) -> i64 {
        10
    }

    fn convert_from(
        &self,
        source: &Value,
        _: &str,
        _: &Array,
        _: &PropertyMappingConfiguration,
        _: &Extbase,
    ) -> Result<Converted> {
        if is_empty_string(source)? {
            return Ok(Converted::Value(Value::Null));
        }
        Ok(match numeric(source) {
            Some(_) => Converted::Value(to_int(source, &mut Warnings(&mut Vec::new())).into()),
            None => not_convertible("\"%s\" is no integer.", 1332933658, source.clone()),
        })
    }
}

pub(super) struct StringConverter;

impl TypeConverter for StringConverter {
    fn source_types(&self) -> &[&str] {
        &["string", "integer"]
    }

    fn target_type(&self) -> &str {
        "string"
    }

    fn priority(&self) -> i64 {
        10
    }

    fn convert_from(
        &self,
        source: &Value,
        _: &str,
        _: &Array,
        _: &PropertyMappingConfiguration,
        _: &Extbase,
    ) -> Result<Converted> {
        Ok(Converted::Value(Value::String(domain_object::string(
            source,
        )?)))
    }
}

pub(super) struct EnumConverter;

impl TypeConverter for EnumConverter {
    fn source_types(&self) -> &[&str] {
        &["string", "integer", "float"]
    }

    fn target_type(&self) -> &str {
        "object"
    }

    fn priority(&self) -> i64 {
        20
    }

    /// The case with a loosely equal value, else with the name; null if there is none.
    fn convert_from(
        &self,
        source: &Value,
        target_type: &str,
        _: &Array,
        _: &PropertyMappingConfiguration,
        extbase: &Extbase,
    ) -> Result<Converted> {
        let Some(enumeration) = extbase.registry().enumeration(target_type) else {
            return Err(exception(
                "InvalidTargetException",
                1660834545,
                format!("TargetType \"{target_type}\" is not an enum."),
            ));
        };
        let with = |property: &str| {
            enumeration.cases().find(|case| match case {
                Value::Object(case) => case.property(property).is_some_and(|value| {
                    compare::equals(&value, source, &mut Warnings(&mut Vec::new()))
                }),
                _ => false,
            })
        };
        Ok(Converted::Value(
            with("value")
                .or_else(|| with("name"))
                .cloned()
                .unwrap_or(Value::Null),
        ))
    }
}
