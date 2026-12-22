//! `DateTimeConverter`.

use std::rc::Rc;

use typo3_fluid_typo3::date::{PhpDateTime, timezone};
use typo3_php::datetime::DateTime;
use typo3_php::operators::to_int;
use typo3_php::{Array, Key, Value, Warnings, php};

use super::DATE_TIME_CONVERTER;
use crate::domain_object;
use crate::error::Message;
use crate::property::{Converted, PropertyMappingConfiguration, TypeConverter, exception};
use crate::{Error, Extbase, Result, translation};

/// `\DateTimeInterface::W3C`.
const DEFAULT_FORMAT: &[u8] = b"Y-m-d\\TH:i:sP";
const NOT_RECOGNIZED: &str =
    "LLL:EXT:extbase/Resources/Private/Language/locallang.xlf:converter.datetime.notrecognized";

pub(super) struct DateTimeConverter;

/// `ctype_digit()`: small integers are taken as character codes.
fn is_digits(value: &Value) -> bool {
    match value {
        Value::String(text) => !text.is_empty() && text.iter().all(u8::is_ascii_digit),
        Value::Int(-128..=255) => matches!(value, Value::Int(48..=57)),
        Value::Int(int) => *int > 255,
        _ => false,
    }
}

fn int(value: &Value) -> i64 {
    to_int(value, &mut Warnings(&mut Vec::new()))
}

/// The date of an array source: "date", or "day", "month" and "year"; `Err` holds the message
/// for the user.
fn date_of(source: &Array) -> Result<std::result::Result<Vec<u8>, Message>> {
    let part = |name: &str| source.get(&Key::from(name)).filter(|v| !v.is_null());
    match part("date") {
        Some(Value::String(date)) => return Ok(Ok(date.clone())),
        Some(Value::Int(date)) => return Ok(Ok(php::int_to_string(*date))),
        _ => {}
    }
    match (part("year"), part("month"), part("day")) {
        (Some(year), Some(month), Some(day)) if [year, month, day].into_iter().all(is_digits) => {
            let [year, month, day] = [int(year), int(month), int(day)];
            if day < 1 || month < 1 || year < 1 {
                return Ok(Err(Message::error(
                    "Could not convert the given date parts into a DateTime object because one or more parts were 0.",
                    1333032779,
                )));
            }
            Ok(Ok(format!("{year}-{month}-{day}").into_bytes()))
        }
        _ => Err(exception(
            "TypeConverterException",
            1308003914,
            "Could not convert the given source into a DateTime object because it was not an array with a valid date as a string",
        )),
    }
}

/// `getDefaultDateFormat()`.
fn date_format(configuration: &PropertyMappingConfiguration) -> Result<Vec<u8>> {
    match configuration.configuration_value(DATE_TIME_CONVERTER, "dateFormat")? {
        Value::Null => Ok(DEFAULT_FORMAT.to_vec()),
        Value::String(format) => Ok(format),
        other => Err(exception(
            "InvalidPropertyMappingConfigurationException",
            1307719569,
            format!(
                "CONFIGURATION_DATE_FORMAT must be of type string, \"{}\" given",
                php::type_name(&other)
            ),
        )),
    }
}

impl TypeConverter for DateTimeConverter {
    fn source_types(&self) -> &[&str] {
        &["string", "integer", "array"]
    }

    fn target_type(&self) -> &str {
        "DateTime"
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
        extbase: &Extbase,
    ) -> Result<Converted> {
        let mut format = date_format(configuration)?;
        let parts = match source {
            Value::Array(parts) => Some(parts),
            _ => None,
        };
        let part = |name: &str| parts?.get(&Key::from(name)).filter(|v| !v.is_null());
        let date = match parts {
            Some(parts) => match date_of(parts)? {
                Ok(date) => date,
                Err(message) => return Ok(Converted::Error(Rc::new(message))),
            },
            None => domain_object::string(source)?,
        };
        match part("dateFormat") {
            Some(Value::String(own)) if own.is_empty() => {}
            Some(Value::String(own)) => format = own.clone(),
            Some(_) => {
                return Err(Error::unsupported("a dateFormat that is no string"));
            }
            None => {}
        }
        if date.is_empty() {
            return Ok(Converted::Value(Value::Null));
        }
        let not_recognized = |format: Vec<u8>| -> Result<Converted> {
            let message = translation::translate(extbase, NOT_RECOGNIZED, "", &Array::new())?;
            let arguments = [Value::String(date.clone()), Value::String(format)];
            Ok(Converted::Error(Rc::new(
                Message::validation_error(message.unwrap_or_default(), 1307719788)
                    .with_arguments(arguments.into_iter().collect()),
            )))
        };
        if date.contains(&0) {
            return not_recognized(format);
        }
        let mut zone = extbase.services().timezone();
        if let Some(name) = part("timezone") {
            let name = domain_object::string(name)?;
            let name = String::from_utf8_lossy(&name);
            if name.contains('\0') {
                return Err(exception(
                    "TypeConverterException",
                    1308240974,
                    format!("The specified timezone \"{name}\" is invalid."),
                ));
            }
            if !name.is_empty() {
                zone = timezone(&name).ok_or_else(|| {
                    Error::unsupported(format!("the time zone \"{name}\" of a date"))
                })?;
            }
        }
        let now = extbase.services().now();
        let created = DateTime::create_from_format(&format, &date, zone, now)
            .map_err(|what| Error::unsupported(format!("{what} in a date")))?;
        let Some(mut created) = created else {
            return not_recognized(format);
        };
        let time = ["hour", "minute", "second"].map(part);
        if time.iter().any(Option::is_some) {
            let [hour, minute, second] = time.map(|value| value.map_or(0, int));
            created = created.with_time(hour, minute, second);
        }
        Ok(Converted::Value(Value::object(PhpDateTime::new(
            created.timestamp,
            created.timezone,
            false,
        ))))
    }
}
