//! `Mvc\Validation`: the validators of the form framework besides those of Extbase.

use typo3_extbase::validation::{AbstractValidator, SupportedOption, Validation};
use typo3_extbase::{Error, Result};
use typo3_fluid_typo3::date::{PhpDateTime, strtotime};
use typo3_fluid_typo3::php::{format_size, php_empty, php_trim, to_int, value_to_string};
use typo3_php::datetime::DateTime;
use typo3_php::{Array, Value};

use crate::class;
use crate::upload::{self, PseudoFile};

pub(crate) const EMPTY: &str = class!("Mvc\\Validation\\EmptyValidator");
pub(crate) const COUNT: &str = class!("Mvc\\Validation\\CountValidator");
pub(crate) const DATE_RANGE: &str = class!("Mvc\\Validation\\DateRangeValidator");
pub(crate) const FILE_SIZE: &str = class!("Mvc\\Validation\\FileSizeValidator");
pub(crate) const MIME_TYPE: &str = class!("Mvc\\Validation\\MimeTypeValidator");

/// `instanceof ObjectStorageElementValidatorInterface`.
pub(crate) fn validates_each_file(class: &str) -> bool {
    [FILE_SIZE, MIME_TYPE].contains(&class)
}

fn message(validation: &Validation, code: i64, arguments: Array) -> Result<String> {
    validation.translate(&format!("validation.error.{code}"), "form", &arguments)
}

/// `addError()` with the translated message; `arguments` replace its placeholders.
fn add_error(validation: &Validation, code: i64, arguments: Array) -> Result<()> {
    let message = message(validation, code, arguments.clone())?;
    validation.add_error_with(message, code, arguments);
    Ok(())
}

pub(crate) struct Empty;

impl AbstractValidator for Empty {
    fn is_valid(&self, value: &Value, validation: &Validation) -> Result<()> {
        if value.to_bool() {
            add_error(validation, 1476396435, Array::new())?;
        }
        Ok(())
    }
}

pub(crate) struct Count;

impl AbstractValidator for Count {
    fn supported_options(&self) -> Vec<SupportedOption> {
        vec![
            SupportedOption::new("minimum", 0),
            SupportedOption::new("maximum", i64::MAX),
        ]
    }

    fn is_valid(&self, value: &Value, validation: &Validation) -> Result<()> {
        let count = match value {
            Value::Array(array) => Some(array.len() as i64),
            Value::Object(object) => object.count(),
            _ => None,
        };
        let Some(count) = count else {
            return add_error(validation, 1475002976, Array::new());
        };
        let options = ["minimum", "maximum"].map(|name| validation.option(name).clone());
        let limits = options.each_ref().map(to_int);
        if count < limits[0] || count > limits[1] {
            let message = message(validation, 1475002994, limits.into_iter().collect())?;
            validation.add_error_with(message, 1475002994, options.into_iter().collect());
        }
        Ok(())
    }
}

pub(crate) struct DateRange;

/// `DateRangeValidatorPatterns::RFC3339_FULL_DATE_PCRE`; as in PHP, a line break may follow.
pub(crate) fn is_absolute_date(value: &str) -> bool {
    let value = value.strip_suffix('\n').unwrap_or(value).as_bytes();
    let number = |range: std::ops::Range<usize>| {
        let digits = value.get(range)?;
        let is_number = digits.iter().all(u8::is_ascii_digit);
        is_number.then(|| std::str::from_utf8(digits).ok()?.parse::<u32>().ok())?
    };
    value.len() == 10
        && value[4] == b'-'
        && value[7] == b'-'
        && number(0..4).is_some()
        && number(5..7).is_some_and(|month| (1..=12).contains(&month))
        && number(8..10).is_some_and(|day| (1..=31).contains(&day))
}

/// `DateRangeValidatorPatterns::parseRelativeDateExpression()`, such as "today" or "-18 years".
pub(crate) fn relative_date(
    value: &str,
    extbase: &typo3_extbase::Extbase,
) -> Result<Option<DateTime>> {
    let trimmed = php_trim(value);
    if trimmed.is_empty() || is_absolute_date(trimmed) {
        return Ok(None);
    }
    let services = extbase.services();
    let timestamp = strtotime(trimmed, services.now()).map_err(Error::from)?;
    Ok(Some(DateTime::new(timestamp, services.timezone())))
}

/// `new DateTime()` of an absolute or relative date.
pub(crate) fn parse_date(value: &str, extbase: &typo3_extbase::Extbase) -> Result<DateTime> {
    if let Some(date) = relative_date(value, extbase)? {
        return Ok(date);
    }
    let services = extbase.services();
    let (now, zone) = (services.now(), services.timezone());
    let date = match php_trim(value) {
        "" => Some(DateTime::new(now, zone)),
        text => DateTime::create_from_format(b"!Y-m-d", text.as_bytes(), zone, now)
            .map_err(Error::unsupported)?,
    };
    date.ok_or_else(|| Error::unsupported(format!("the date \"{value}\"")))
}

impl DateRange {
    /// `validateOptions()` of one option: the date at midnight, `None` without one and `Err` with
    /// an option that is no date.
    fn limit(
        validation: &Validation,
        name: &str,
        format: &str,
    ) -> Result<std::result::Result<Option<DateTime>, ()>> {
        let option = value_to_string(validation.option(name))?;
        if php_empty(&option) {
            return Ok(Ok(None));
        }
        let services = validation.extbase.services();
        let parsed = DateTime::create_from_format(
            format.as_bytes(),
            option.as_bytes(),
            services.timezone(),
            services.now(),
        );
        let date = match parsed.map_err(Error::unsupported)? {
            Some(date) => Some(date),
            None => relative_date(&option, validation.extbase)?,
        };
        Ok(match date {
            Some(date) => Ok(Some(date.with_time(0, 0, 0))),
            None => Err(()),
        })
    }
}

impl AbstractValidator for DateRange {
    fn supported_options(&self) -> Vec<SupportedOption> {
        vec![
            SupportedOption::new("minimum", ""),
            SupportedOption::new("maximum", ""),
            SupportedOption::new("format", "Y-m-d"),
        ]
    }

    /// The date of the element is at midnight afterwards, as in the original.
    fn is_valid(&self, value: &Value, validation: &Validation) -> Result<()> {
        let format = value_to_string(validation.option("format"))?;
        let mut limits = Vec::new();
        for name in ["minimum", "maximum"] {
            match Self::limit(validation, name, &format)? {
                Ok(limit) => limits.push(limit),
                Err(()) => return add_error(validation, 1748345955, Array::new()),
            }
        }
        let date = match value {
            Value::Object(object) => object
                .as_any()
                .and_then(|object| object.downcast_ref::<PhpDateTime>())
                .filter(|date| !date.is_immutable()),
            _ => None,
        };
        let Some(date) = date else {
            let r#type: Array = [Value::from(gettype(value))].into_iter().collect();
            let message = message(validation, 1521293685, r#type)?;
            validation.add_error(message, 1521293685);
            return Ok(());
        };
        date.set(date.get().with_time(0, 0, 0));
        let timestamp = date.get().timestamp;
        for (limit, code, is_outside) in [
            (
                limits[0],
                1521293687,
                (|date, limit| date < limit) as fn(i64, i64) -> bool,
            ),
            (limits[1], 1521293686, |date, limit| date > limit),
        ] {
            if let Some(limit) = limit
                && is_outside(timestamp, limit.timestamp)
            {
                let limit = Value::from(limit.format(format.as_bytes()));
                add_error(validation, code, [limit].into_iter().collect())?;
            }
        }
        Ok(())
    }
}

/// The size of a file and its type and name, before or after it is stored.
struct FileValue {
    size: Option<i64>,
    mime_type: Option<String>,
    extension: String,
}

fn file_value(value: &Value) -> Result<Option<FileValue>> {
    if let Some(file) = PseudoFile::of(value) {
        return Ok(Some(FileValue {
            size: Some(file.size).filter(|size| *size != 0),
            mime_type: file.mime_type.clone(),
            extension: upload::extension_of(&file.name),
        }));
    }
    let file = upload::reference(value).map(upload::PseudoFileReference::value);
    let file = file.transpose()?.flatten();
    Ok(file.map(|(size, mime_type, extension)| FileValue {
        size: Some(size),
        mime_type: Some(mime_type),
        extension,
    }))
}

/// `getBytesFromSizeMeasurement()` of a text like "10K", `None` in another format.
fn bytes(measurement: &str) -> Option<i64> {
    let measurement = measurement.strip_suffix('\n').unwrap_or(measurement);
    let (number, unit) = measurement.split_at_checked(measurement.len().checked_sub(1)?)?;
    let exponent = "BKMG".find(&unit.to_ascii_uppercase())?;
    let has_digits = number.ends_with(|c: char| c.is_ascii_digit());
    let digits = number.replacen('.', "", 1);
    if !has_digits || !digits.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some((number.parse::<f64>().ok()? * 1024f64.powi(exponent as i32)) as i64)
}

const SIZES: &str = " Bytes| Kilobyte| Megabyte| Gigabyte";

pub(crate) struct FileSize;

impl AbstractValidator for FileSize {
    fn supported_options(&self) -> Vec<SupportedOption> {
        vec![
            SupportedOption::new("minimum", "0B"),
            SupportedOption::new("maximum", format!("{}B", i64::MAX)),
        ]
    }

    fn is_valid(&self, value: &Value, validation: &Validation) -> Result<()> {
        let mut limits = Vec::new();
        for (name, code) in [("minimum", 1505304205), ("maximum", 1505304206)] {
            let option = value_to_string(validation.option(name))?;
            limits.push(bytes(&option).ok_or_else(|| {
                invalid_options(
                    code,
                    format!("The option \"{name}\" has an invalid format. Valid formats are something like this: \"10B|K|M|G\"."),
                )
            })?);
        }
        let Some(file) = file_value(value)? else {
            return add_error(validation, 1505303626, Array::new());
        };
        let size = file.size.unwrap_or(0);
        for (is_outside, limit, code) in [
            (size < limits[0], limits[0], 1505305752),
            (size > limits[1], limits[1], 1505305753),
        ] {
            if is_outside {
                let limit = Value::from(format_size(limit, SIZES));
                add_error(validation, code, [limit].into_iter().collect())?;
            }
        }
        Ok(())
    }
}

pub(crate) struct MimeType;

impl AbstractValidator for MimeType {
    fn supported_options(&self) -> Vec<SupportedOption> {
        vec![SupportedOption::new("allowedMimeTypes", Value::Null).required()]
    }

    fn is_valid(&self, value: &Value, validation: &Validation) -> Result<()> {
        let allowed: Vec<&str> = match validation.option("allowedMimeTypes") {
            Value::Array(types) if !types.is_empty() => {
                types.values().filter_map(Value::as_str).collect()
            }
            _ => {
                return Err(invalid_options(
                    1471713296,
                    "The option \"allowedMimeTypes\" must be an array with at least one item.",
                ));
            }
        };
        let Some(file) = file_value(value)? else {
            return add_error(validation, 1471708997, Array::new());
        };
        let mime_type = file.mime_type.as_deref();
        if !mime_type.is_some_and(|mime_type| allowed.contains(&mime_type)) {
            let mime_type = mime_type.map_or(Value::Null, Value::from);
            return add_error(validation, 1471708998, [mime_type].into_iter().collect());
        }
        // A PDF with the name "text.txt" is not accepted where only PDFs are allowed.
        let of_extension = typo3_resource::mime::mime_types_for_file_extension(&file.extension);
        if !of_extension
            .iter()
            .any(|mime_type| allowed.contains(&mime_type.as_str()))
        {
            let extension = Value::from(file.extension);
            return add_error(validation, 1613126216, [extension].into_iter().collect());
        }
        Ok(())
    }
}

fn invalid_options(code: i64, message: impl Into<String>) -> Error {
    let class = "TYPO3\\CMS\\Extbase\\Validation\\Exception\\InvalidValidationOptionsException";
    Error::new(class, code, message)
}

/// `gettype()`.
pub(crate) fn gettype(value: &Value) -> &'static str {
    match value {
        Value::Null => "NULL",
        Value::Bool(_) => "boolean",
        Value::Int(_) => "integer",
        Value::Float(_) => "double",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

#[cfg(test)]
mod tests {
    use super::{bytes, is_absolute_date};

    #[test]
    fn knows_absolute_dates() {
        for date in ["2024-01-31", "0000-12-01", "2024-02-30", "2024-01-01\n"] {
            assert!(is_absolute_date(date), "{date}");
        }
        for text in [
            "2024-01-32",
            "2024-01-00",
            "2024-13-01",
            "2024-00-01",
            "24-01-01",
            "2024-1-1",
            "2024/01/01",
            "+2024-01-0",
            "2024-01-01 ",
            "today",
            "",
        ] {
            assert!(!is_absolute_date(text), "{text}");
        }
    }

    #[test]
    fn reads_file_sizes() {
        for (text, size) in [
            ("0B", Some(0)),
            ("10K", Some(10 * 1024)),
            ("1.5m", Some(1024 * 1024 * 3 / 2)),
            (".5G", Some(1024 * 1024 * 1024 / 2)),
            ("9223372036854775807B", Some(i64::MAX)),
            ("10", None),
            ("K", None),
            ("1.K", None),
            ("1.2.3K", None),
            ("-1K", None),
            ("1 K", None),
            ("", None),
        ] {
            assert_eq!(bytes(text), size, "{text}");
        }
    }
}
