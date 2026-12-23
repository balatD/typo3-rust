//! Dates as property values: what `DataMapper` does with `DateTimeFactory` and `QueryHelper`.

use std::rc::Rc;

use typo3_datahandler::php::{can_be_interpreted_as_integer, empty, int, string};
use typo3_fluid_typo3::date::{PhpDateTime, strtotime};
use typo3_php::datetime::{DateTime, TimeZone};
use typo3_php::{Array, Object, Value};

use super::ColumnMap;
use crate::{Extbase, Result, ValueClass};

const DAY: i64 = 86400;

/// An object of a subclass of `DateTime` or `DateTimeImmutable`. For ports it is the
/// [`PhpDateTime`] it extends.
struct CustomDateTime {
    class: Rc<str>,
    value: PhpDateTime,
}

impl Object for CustomDateTime {
    fn class_name(&self) -> &str {
        &self.class
    }

    fn properties(&self) -> Array {
        self.value.properties()
    }

    fn has_method(&self, name: &str) -> bool {
        self.value.has_method(name)
    }

    fn call_method(&self, name: &str, arguments: Vec<Value>) -> Result<Value, typo3_php::Error> {
        self.value.call_method(name, arguments)
    }

    fn instance_of(&self, class: &str) -> bool {
        class.eq_ignore_ascii_case(&self.class) || self.value.instance_of(class)
    }

    fn php_clone(&self) -> Option<Value> {
        let date = self.value.get();
        (!self.value.is_immutable()).then(|| {
            Value::object(Self {
                class: self.class.clone(),
                value: PhpDateTime::new(date.timestamp, date.timezone, false),
            })
        })
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        self.value.as_any()
    }
}

/// The date a `DateTimeInterface` value holds.
pub(crate) fn date_of(value: &Value) -> Option<DateTime> {
    match value {
        Value::Object(object) => Some(object.as_any()?.downcast_ref::<PhpDateTime>()?.get()),
        _ => None,
    }
}

/// `is_subclass_of($class, \DateTimeInterface::class)`.
pub(super) fn is_date_class(extbase: &Extbase, class: &str) -> bool {
    ["DateTime", "DateTimeImmutable"].contains(&class)
        || matches!(
            extbase.registry().value_class(class),
            Some(ValueClass::DateTime { .. })
        )
}

/// A date object of a class [`is_date_class`] accepts.
pub fn create_date(extbase: &Extbase, class: &str, date: DateTime) -> Value {
    let new = |immutable| PhpDateTime::new(date.timestamp, date.timezone, immutable);
    match extbase.registry().value_class(class) {
        Some(ValueClass::DateTime { class, immutable }) => Value::object(CustomDateTime {
            class,
            value: new(immutable),
        }),
        _ => Value::object(new(class == "DateTimeImmutable")),
    }
}

/// The empty value of a native date field (`QueryHelper::getDateTimeFormats()`).
pub(super) fn empty_format(storage: Option<&str>) -> Option<&'static str> {
    match storage {
        Some("date") => Some("0000-00-00"),
        Some("datetime") => Some("0000-00-00 00:00:00"),
        Some("time") => Some("00:00:00"),
        _ => None,
    }
}

/// `mapDateTime()`: the date of a database value.
pub(super) fn from_database(
    value: &Value,
    column: &ColumnMap,
    consistent: bool,
    timezone: TimeZone,
) -> Result<Option<DateTime>> {
    let offset = i64::from(timezone.offset());
    let local_time = |text: &str| Ok::<_, crate::Error>(strtotime(text, 0)? - offset);
    let storage = column.date_time_storage_format.as_deref();
    let text = string(value);
    if !consistent {
        if empty(Some(value))
            || ["0000-00-00", "0000-00-00 00:00:00", "00:00:00"].contains(&text.as_str())
        {
            return Ok(None);
        }
        return Ok(Some(match storage {
            Some(_) => DateTime::new(local_time(&text)?, timezone),
            None => DateTime::new(int(value), TimeZone::Offset(timezone.offset())),
        }));
    }
    let format = column.date_time_format.as_deref().unwrap_or("datetime");
    create_from_database_value(value, column.is_nullable, format, storage, timezone)
}

/// `DateTimeFactory::createFromDatabaseValue()` with the options of the field.
pub fn create_from_database_value(
    value: &Value,
    is_nullable: bool,
    format: &str,
    storage: Option<&str>,
    timezone: TimeZone,
) -> Result<Option<DateTime>> {
    let offset = i64::from(timezone.offset());
    let local_time = |text: &str| Ok::<_, crate::Error>(strtotime(text, 0)? - offset);
    let text = string(value);
    if text.is_empty() {
        return Ok(None);
    }
    let is_time = format == "time" || format == "timesec";
    let empty_value = empty_format(storage).unwrap_or("0");
    if text == empty_value && (!is_nullable || matches!(storage, Some("date" | "datetime"))) {
        return Ok(None);
    }
    let timestamp = if !can_be_interpreted_as_integer(value) {
        if storage == Some("time") {
            local_time(&format!("1970-01-01 {text}"))?
        } else {
            local_time(&text)?
        }
    } else if is_time {
        int(value) - offset
    } else {
        int(value)
    };
    Ok(Some(DateTime::new(
        normalize(timestamp, offset, format, storage),
        timezone,
    )))
}

/// The local date or time a format reduces a point in time to.
fn normalize(timestamp: i64, offset: i64, format: &str, storage: Option<&str>) -> i64 {
    let local = timestamp + offset;
    let time = local.rem_euclid(DAY);
    if format == "time" {
        time - time % 60 - offset
    } else if format == "timesec" || storage == Some("time") {
        time - offset
    } else if format == "date" || storage == Some("date") {
        local - time - offset
    } else {
        timestamp
    }
}

/// `QueryHelper::transformDateTimeToDatabaseValue()`.
pub(super) fn to_database(
    date: Option<DateTime>,
    is_nullable: bool,
    format: &str,
    storage: Option<&str>,
    timezone: TimeZone,
) -> Value {
    let Some(date) = date else {
        return match empty_format(storage) {
            _ if is_nullable => Value::Null,
            Some(empty) => empty.into(),
            None => 0.into(),
        };
    };
    let offset = i64::from(date.offset());
    let timestamp = normalize(date.timestamp, offset, format, storage);
    let own = DateTime::new(timestamp, date.timezone);
    match storage {
        // Native values are in the local time of the server.
        Some("datetime") => DateTime::new(timestamp, timezone)
            .format(b"Y-m-d H:i:s")
            .into(),
        Some("date") => own.format(b"Y-m-d").into(),
        Some("time") => own.format(b"H:i:s").into(),
        _ if format == "time" || format == "timesec" => (timestamp + offset).into(),
        _ => timestamp.into(),
    }
}

/// The value of `getPlainValue()` without `extbase.consistentDateTimeHandling`.
pub(super) fn to_legacy_value(date: DateTime, column: Option<&ColumnMap>) -> Value {
    let storage = column.and_then(|column| column.date_time_storage_format.as_deref());
    let format: &[u8] = match storage {
        Some("datetime") => b"Y-m-d H:i:s",
        Some("date") => b"Y-m-d",
        Some("time") => b"H:i",
        _ => b"U",
    };
    date.format(format).into()
}
