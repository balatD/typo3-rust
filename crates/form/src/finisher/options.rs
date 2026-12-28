//! `AbstractFinisher::parseOption()`: options with placeholders and translations.

use typo3_extbase::Result;
use typo3_extbase::reflection::ObjectAccess;
use typo3_fluid_typo3::php::{value_to_bytes, value_to_string};
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use super::{Execution, finisher_exception};
use crate::array::value_by_path;
use crate::elements::illegal_offset;
use crate::form_value::display_value;
use crate::translation_frontend::translate_finisher_option;

/// `/^{([^}]+)}$/`: the name of a text that is one placeholder.
fn single_placeholder(text: &[u8]) -> Option<&[u8]> {
    let text = text.strip_suffix(b"\n").unwrap_or(text);
    let name = text.strip_prefix(b"{")?.strip_suffix(b"}")?;
    (!name.is_empty() && !name.contains(&b'}')).then_some(name)
}

impl Execution<'_> {
    /// `parseOption()`.
    pub fn option(&self, name: &str) -> Result<Value> {
        self.parsed_option(name, false)
    }

    /// `parseOptionAsDisplayValue()`: with the labels of chosen options and formatted dates.
    pub fn display_option(&self, name: &str) -> Result<Value> {
        self.parsed_option(name, true)
    }

    fn parsed_option(&self, name: &str, for_display: bool) -> Result<Value> {
        if name == "translation" {
            return Ok(Value::Null);
        }
        let options = self.options.borrow().clone();
        let default = value_by_path(&self.class.default_options(), name).unwrap_or(Value::Null);
        let value = value_by_path(&options, name).filter(|value| !value.is_null());
        let value = value.unwrap_or_else(|| default.clone());
        if !matches!(value, Value::String(_) | Value::Array(_)) {
            return Ok(value);
        }
        let mut value = self.substitute(&value, for_display)?;
        if let Value::String(text) = &value {
            let translation = options.array_at(&["translation"]);
            let translated = translate_finisher_option(
                self.runtime(),
                &self.identifier,
                name,
                &String::from_utf8_lossy(text),
                &translation.cloned().unwrap_or_default(),
            )?;
            value = self.substitute(&translated.into(), for_display)?;
        }
        if !value.to_bool() && !default.is_null() {
            return Ok(default);
        }
        Ok(value)
    }

    /// `substituteReferences()`: a text that is one placeholder becomes its value, which may be a
    /// list; in other texts the values are inserted.
    fn substitute(&self, value: &Value, for_display: bool) -> Result<Value> {
        let text = match value {
            Value::Array(array) => {
                let mut result = Array::new();
                for (key, item) in array.iter() {
                    let key = match self.substitute(&key.to_value(), for_display)? {
                        Value::Int(key) => Key::Int(key),
                        Value::Array(_) | Value::Object(_) => return Err(illegal_offset()),
                        key => Key::from_bytes(&value_to_bytes(&key)?),
                    };
                    result.insert(key, self.substitute(item, for_display)?);
                }
                return Ok(result.into());
            }
            Value::String(text) => text,
            value => return Ok(value.clone()),
        };
        if let Some(name) = single_placeholder(text) {
            return self.reference(&String::from_utf8_lossy(name), for_display);
        }
        let mut result = Vec::new();
        let mut rest: &[u8] = text;
        while let Some(start) = rest.iter().position(|byte| *byte == b'{') {
            let after = &rest[start + 1..];
            let Some(length) = after.iter().position(|byte| *byte == b'}') else {
                break;
            };
            if length == 0 {
                result.extend(&rest[..=start]);
                rest = after;
                continue;
            }
            result.extend(&rest[..start]);
            let name = String::from_utf8_lossy(&after[..length]);
            match self.reference(&name, for_display)? {
                Value::Array(values) => {
                    let mut texts = Vec::new();
                    flatten(&values, &mut texts)?;
                    result.extend(texts.join(&b", "[..]));
                }
                value => result.extend(value_to_bytes(&value)?),
            }
            rest = &after[length + 1..];
        }
        result.extend(rest);
        Ok(Value::String(result))
    }

    /// `resolveReference()`.
    fn reference(&self, property: &str, for_display: bool) -> Result<Value> {
        let value = self.runtime_reference(property)?;
        match self.element_of(property).filter(|_| for_display) {
            Some(element) => display_value(&element, &value, self.runtime()),
            None => Ok(value),
        }
    }

    /// `resolveRuntimeReference()`: a value of the form, then one of an earlier finisher.
    fn runtime_reference(&self, property: &str) -> Result<Value> {
        if property == "__currentTimestamp" {
            return Ok(self.extbase().services().now().into());
        }
        let mut value = ObjectAccess::get_property_path(&self.runtime().to_value(), property)?;
        if value.is_null() {
            let variables = Value::Object(self.context.variables.clone());
            value = ObjectAccess::get_property_path(&variables, property)?;
        } else if let Value::Object(_) = value
            && let Some(element) = self.element_of(property)
            && let Some(text) = element.class().value_to_string(&element, &value)?
        {
            value = text.into();
        }
        match &value {
            Value::Null => Ok(format!("{{{property}}}").into()),
            Value::Object(object) if object.to_php_string().is_none() => Err(finisher_exception(
                1574362327,
                format!("Cannot convert object value of \"{property}\" to string"),
            )),
            _ => Ok(value),
        }
    }
}

/// `arrayToString()`.
fn flatten(values: &Array, texts: &mut Vec<Vec<u8>>) -> Result<()> {
    for value in values.values() {
        match value {
            Value::Array(nested) => flatten(nested, texts)?,
            Value::Object(object) if object.to_php_string().is_none() => {
                return Err(finisher_exception(
                    1787754756,
                    format!(
                        "Cannot convert object value of type \"{}\" to string",
                        object.class_name()
                    ),
                ));
            }
            value => texts.push(value_to_string(value)?.into_bytes()),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::single_placeholder;

    #[test]
    fn finds_texts_that_are_one_placeholder() {
        for (text, name) in [
            ("{name}", Some("name")),
            ("{name}\n", Some("name")),
            ("{{name}", Some("{name")),
            ("{}", None),
            ("{a}{b}", None),
            (" {a}", None),
            ("{a", None),
        ] {
            assert_eq!(single_placeholder(text.as_bytes()), name.map(str::as_bytes));
        }
    }
}
