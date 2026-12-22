//! The validators of simple values.

use typo3_php::operators::to_int;
use typo3_php::{Array, Value, Warnings, compare, pcre, php, string};

use super::object::gettype;
use super::{AbstractValidator, SupportedOption, Validation, invalid_options};
use crate::domain_object;
use crate::{Error, Result};

fn messages(names: &[&'static str]) -> Vec<SupportedOption> {
    names
        .iter()
        .map(|name| SupportedOption::new(name, Value::Null))
        .collect()
}

fn bytes(value: &Value) -> Option<&[u8]> {
    match value {
        Value::String(text) => Some(text),
        _ => None,
    }
}

fn is_numeric(value: &Value) -> bool {
    match value {
        Value::Int(_) | Value::Float(_) => true,
        _ => bytes(value).is_some_and(|text| php::is_numeric(text).is_some()),
    }
}

fn less(a: &Value, b: &Value) -> bool {
    compare::compare(a, b, &mut Warnings(&mut Vec::new())) < 0
}

fn matches(regex: &str, text: &[u8]) -> bool {
    matches!(pcre::preg_match(regex.as_bytes(), text), Ok(Some(_)))
}

/// Defines a validator with one message that checks a value with a function.
macro_rules! checked {
    ($name:ident, $label:literal, $code:literal, $check:expr) => {
        pub(super) struct $name;

        impl AbstractValidator for $name {
            fn supported_options(&self) -> Vec<SupportedOption> {
                messages(&["message"])
            }

            fn is_valid(&self, value: &Value, validation: &Validation) -> Result<()> {
                let check: fn(&Value) -> Result<bool> = $check;
                if !check(value)? {
                    let message = validation.message("message", $label, &Array::new())?;
                    validation.add_error(message, $code);
                }
                Ok(())
            }
        }
    };
}

checked!(
    Alphanumeric,
    "validator.alphanumeric.notvalid",
    1221551320,
    |value| Ok(bytes(value).is_some_and(|text| matches("/^[\\pL\\d]*$/u", text)))
);

checked!(
    EmailAddress,
    "validator.emailaddress.notvalid",
    1221559976,
    |value| {
        let Some(email) = bytes(value) else {
            return Ok(false);
        };
        if email.contains(&b'\\') && !email.starts_with(b"\"") {
            return Err(Error::unsupported(
                "email addresses with escaped characters",
            ));
        }
        Ok(typo3_html::utility::valid_email(email))
    }
);

checked!(Float, "validator.float.notvalid", 1221560288, |value| {
    Ok(matches!(value, Value::Float(_))
        || bytes(value).is_some_and(|text| text.contains(&b'.') && matches("/^[0-9.e+-]+$/", text)))
});

checked!(Integer, "validator.integer.notvalid", 1221560494, |value| {
    Ok(is_integer(value))
});

checked!(Number, "validator.number.notvalid", 1221563685, |value| {
    Ok(is_numeric(value))
});

checked!(
    StringType,
    "validator.string.notvalid",
    1238108067,
    |value| Ok(bytes(value).is_some())
);

checked!(Text, "validator.text.notvalid", 1221565786, |value| {
    let text = domain_object::string(value)?;
    Ok(bytes(value).is_some_and(|value| value == string::strip_tags(&text, None)))
});

checked!(Url, "validator.url.notvalid", 1238108078, |value| {
    let Some(url) = bytes(value) else {
        return Ok(false);
    };
    typo3_html::utility::is_valid_url(url)
        .map_err(|error| Error::unsupported(format!("{error} of the URL validator")))
});

/// `filter_var($value, FILTER_VALIDATE_INT) !== false`.
fn is_integer(value: &Value) -> bool {
    let Ok(text) = domain_object::string(value) else {
        return false;
    };
    if matches!(value, Value::Array(_)) {
        return false;
    }
    let blank = |c: &u8| b" \t\n\r\x0b\0".contains(c);
    let start = text.iter().take_while(|c| blank(c)).count();
    let end = text.iter().rev().take_while(|c| blank(c)).count();
    let Some(text) = text.get(start..text.len() - end) else {
        return false;
    };
    let digits = text
        .strip_prefix(b"-")
        .or(text.strip_prefix(b"+"))
        .unwrap_or(text);
    !digits.is_empty()
        && digits.iter().all(u8::is_ascii_digit)
        && (digits == b"0" || digits[0] != b'0')
        && std::str::from_utf8(text).is_ok_and(|text| text.parse::<i64>().is_ok())
}

pub(super) struct Boolean;

impl AbstractValidator for Boolean {
    fn supported_options(&self) -> Vec<SupportedOption> {
        messages(&["is", "notTrueMessage", "notFalseMessage"])
    }

    fn is_valid(&self, value: &Value, validation: &Validation) -> Result<()> {
        let expected = validation.option("is");
        if expected.is_null() {
            return Ok(());
        }
        let expected = match &domain_object::string(expected)?.to_ascii_lowercase()[..] {
            b"true" | b"1" => true,
            b"false" | b"" | b"0" => false,
            _ => {
                validation.add_error("The given expectation is not valid.", 1361959227);
                return Ok(());
            }
        };
        let (option, label, code) = match value {
            Value::Bool(value) if *value == expected => return Ok(()),
            Value::Bool(_) if expected => {
                ("notTrueMessage", "validator.boolean.nottrue", 1361959228)
            }
            Value::Bool(_) => ("notFalseMessage", "validator.boolean.notfalse", 1361959229),
            _ => ("notTrueMessage", "validator.boolean.nottrue", 1361959230),
        };
        validation.add_error(validation.message(option, label, &Array::new())?, code);
        Ok(())
    }
}

pub(super) struct DateTime;

impl AbstractValidator for DateTime {
    fn supported_options(&self) -> Vec<SupportedOption> {
        messages(&["message"])
    }

    fn is_valid(&self, value: &Value, validation: &Validation) -> Result<()> {
        if let Value::Object(object) = value
            && object.instance_of("DateTimeInterface")
        {
            return Ok(());
        }
        let arguments: Array = [gettype(value)].into_iter().collect();
        let message = validation.message("message", "validator.datetime.notvalid", &arguments)?;
        validation.add_error_with(message, 1238087674, arguments);
        Ok(())
    }
}

pub(super) struct NotEmpty;

impl AbstractValidator for NotEmpty {
    fn accepts_empty_values(&self) -> bool {
        false
    }

    fn supported_options(&self) -> Vec<SupportedOption> {
        messages(&["nullMessage", "emptyMessage"])
    }

    fn is_valid(&self, value: &Value, validation: &Validation) -> Result<()> {
        let (option, label, code) = match value {
            Value::Null => ("nullMessage", "validator.notempty.null", 1221560910),
            Value::String(text) if text.is_empty() => {
                ("emptyMessage", "validator.notempty.empty", 1221560718)
            }
            Value::Array(array) if array.is_empty() => {
                ("emptyMessage", "validator.notempty.empty", 1347992400)
            }
            Value::Object(object) if object.count() == Some(0) => {
                ("emptyMessage", "validator.notempty.empty", 1347992453)
            }
            _ => return Ok(()),
        };
        validation.add_error(validation.message(option, label, &Array::new())?, code);
        Ok(())
    }
}

pub(super) struct NumberRange;

impl AbstractValidator for NumberRange {
    fn supported_options(&self) -> Vec<SupportedOption> {
        let mut options = vec![
            SupportedOption::new("minimum", 0),
            SupportedOption::new("maximum", i64::MAX),
        ];
        options.extend(messages(&["notValidMessage", "notInRangeMessage"]));
        options
    }

    fn is_valid(&self, value: &Value, validation: &Validation) -> Result<()> {
        if !is_numeric(value) {
            let message = validation.message(
                "notValidMessage",
                "validator.numberrange.notvalid",
                &Array::new(),
            )?;
            validation.add_error(message, 1221563685);
            return Ok(());
        }
        let mut minimum = validation.option("minimum");
        let mut maximum = validation.option("maximum");
        if less(maximum, minimum) {
            std::mem::swap(&mut minimum, &mut maximum);
        }
        if less(value, minimum) || less(maximum, value) {
            let arguments: Array = [minimum.clone(), maximum.clone()].into_iter().collect();
            let message = validation.message(
                "notInRangeMessage",
                "validator.numberrange.range",
                &arguments,
            )?;
            validation.add_error_with(message, 1221561046, arguments);
        }
        Ok(())
    }
}

pub(super) struct RegularExpression;

impl AbstractValidator for RegularExpression {
    fn supported_options(&self) -> Vec<SupportedOption> {
        let mut options = vec![SupportedOption::new("regularExpression", "").required()];
        options.extend(messages(&["message"]));
        options
    }

    fn is_valid(&self, value: &Value, validation: &Validation) -> Result<()> {
        let regex = domain_object::string(validation.option("regularExpression"))?;
        let Some(text) = bytes(value) else {
            return Err(Error::new(
                typo3_php::Error::TYPE_ERROR,
                0,
                format!(
                    "preg_match(): Argument #2 ($subject) must be of type string, {} given",
                    php::value_name(value)
                ),
            ));
        };
        match pcre::preg_match(&regex, text) {
            Ok(Some(_)) => Ok(()),
            Ok(None) => {
                let label = "validator.regularexpression.nomatch";
                let message = validation.message("message", label, &Array::new())?;
                validation.add_error(message, 1221565130);
                Ok(())
            }
            Err(_) => Err(invalid_options(
                1298273089,
                format!(
                    "regularExpression \"{}\" in RegularExpressionValidator contained an error.",
                    String::from_utf8_lossy(&regex)
                ),
            )),
        }
    }
}

pub(super) struct StringLength;

impl AbstractValidator for StringLength {
    fn supported_options(&self) -> Vec<SupportedOption> {
        let mut options = vec![
            SupportedOption::new("minimum", 0),
            SupportedOption::new("maximum", i64::MAX),
        ];
        options.extend(messages(&[
            "betweenMessage",
            "lessMessage",
            "exceedMessage",
        ]));
        options
    }

    fn is_valid(&self, value: &Value, validation: &Validation) -> Result<()> {
        let minimum = validation.option("minimum");
        let maximum = validation.option("maximum");
        if less(maximum, minimum) {
            return Err(invalid_options(
                1238107096,
                "The 'maximum' is shorter than the 'minimum' in the StringLengthValidator.",
            ));
        }
        let text = match value {
            Value::Object(object) if !object.has_method("__toString") => {
                validation.add_error(
                    "The given object could not be converted to a string.",
                    1238110957,
                );
                return Ok(());
            }
            Value::Object(_) | Value::String(_) => domain_object::string(value)?,
            _ => {
                validation.add_error("The given value was not a valid string.", 1269883975);
                return Ok(());
            }
        };
        let length = Value::Int(typo3_php::mbstring::mb_strlen_utf8(&text) as i64);
        if !less(&length, minimum) && !less(maximum, &length) {
            return Ok(());
        }
        let has_minimum = less(&Value::Int(0), minimum);
        let (option, label, code, arguments) =
            if has_minimum && less(maximum, &Value::Int(i64::MAX)) {
                (
                    "betweenMessage",
                    "validator.stringlength.between",
                    1428504122,
                    vec![minimum.clone(), maximum.clone()],
                )
            } else if has_minimum {
                (
                    "lessMessage",
                    "validator.stringlength.less",
                    1238108068,
                    vec![minimum.clone()],
                )
            } else {
                (
                    "exceedMessage",
                    "validator.stringlength.exceed",
                    1238108069,
                    vec![maximum.clone()],
                )
            };
        let arguments: Array = arguments.into_iter().collect();
        let message = validation.message(option, label, &arguments)?;
        validation.add_error_with(message, code, arguments);
        Ok(())
    }
}

/// `(int)$value`.
pub(super) fn int(value: &Value) -> i64 {
    to_int(value, &mut Warnings(&mut Vec::new()))
}
