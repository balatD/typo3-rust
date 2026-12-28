//! PHP's `DateTime`/`DateTimeImmutable` as template values, and `strtotime()`.

use std::cell::Cell;

use typo3_php::datetime::{DateTime, TimeZone};
use typo3_php::{Array, Object, Value};

use crate::Result;

/// A `DateTime` (mutable) or `DateTimeImmutable` object.
#[derive(Debug)]
pub struct PhpDateTime {
    value: Cell<DateTime>,
    immutable: bool,
}

impl PhpDateTime {
    pub fn new(timestamp: i64, timezone: TimeZone, immutable: bool) -> Self {
        Self {
            value: Cell::new(DateTime::new(timestamp, timezone)),
            immutable,
        }
    }

    pub fn get(&self) -> DateTime {
        self.value.get()
    }

    pub fn is_immutable(&self) -> bool {
        self.immutable
    }

    /// Changes a mutable object, like `DateTime::modify()`.
    pub fn set(&self, value: DateTime) {
        self.value.set(value);
    }

    /// `DateTime::setTimezone()` on a mutable object.
    pub fn set_timezone(&self, timezone: TimeZone) {
        let mut value = self.value.get();
        value.timezone = timezone;
        self.value.set(value);
    }
}

impl Object for PhpDateTime {
    fn class_name(&self) -> &str {
        if self.immutable {
            "DateTimeImmutable"
        } else {
            "DateTime"
        }
    }

    fn php_clone(&self) -> Option<Value> {
        (!self.immutable).then(|| {
            Value::object(PhpDateTime {
                value: self.value.clone(),
                immutable: false,
            })
        })
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn instance_of(&self, class: &str) -> bool {
        class.eq_ignore_ascii_case(self.class_name())
            || class.eq_ignore_ascii_case("DateTimeInterface")
    }

    fn has_method(&self, name: &str) -> bool {
        matches!(
            name.to_ascii_lowercase().as_str(),
            "format" | "gettimestamp" | "getoffset" | "settimezone"
        )
    }

    fn call_method(
        &self,
        name: &str,
        arguments: Vec<Value>,
    ) -> std::result::Result<Value, typo3_php::Error> {
        let value = self.value.get();
        Ok(match name.to_ascii_lowercase().as_str() {
            "format" => {
                let format = match arguments.first() {
                    Some(Value::String(format)) => format.clone(),
                    _ => Vec::new(),
                };
                Value::String(value.format(&format))
            }
            "gettimestamp" => Value::Int(value.timestamp),
            "settimezone" => {
                let name = match arguments.first() {
                    Some(Value::String(name)) => String::from_utf8_lossy(name).into_owned(),
                    _ => String::new(),
                };
                let zone = timezone(&name).ok_or_else(|| {
                    typo3_php::Error::new(crate::UNSUPPORTED, format!("time zone {name}"))
                })?;
                if self.immutable {
                    return Ok(Value::object(PhpDateTime::new(value.timestamp, zone, true)));
                }
                self.set_timezone(zone);
                Value::Null
            }
            _ => Value::Int(i64::from(value.offset())),
        })
    }

    fn serialized_properties(&self) -> Option<Array> {
        Some(self.properties())
    }

    fn properties(&self) -> Array {
        let value = self.value.get();
        [
            ("date", Value::String(value.format(b"Y-m-d H:i:s.u"))),
            ("timezone_type", Value::Int(value.timezone.kind())),
            ("timezone", Value::from(value.timezone.name())),
        ]
        .into_iter()
        .collect()
    }
}

/// `new DateTimeZone($name)`.
pub fn timezone(name: &str) -> Option<TimeZone> {
    if name.eq_ignore_ascii_case("z") {
        return Some(TimeZone::Utc);
    }
    TimeZone::parse(name)
}

/// `strtotime($text, $base)` for the supported formats; `Err` for the others.
pub fn strtotime(text: &str, base: i64) -> Result<i64> {
    typo3_php::strtotime::strtotime(text, base, typo3_php::datetime::default_timezone())
        .ok_or_else(|| crate::unsupported(format!("strtotime(\"{text}\")")))
}
