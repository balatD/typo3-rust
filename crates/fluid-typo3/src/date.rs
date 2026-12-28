//! PHP's `DateTime`/`DateTimeImmutable` as template values and the part of `strtotime()` the
//! date ViewHelper needs: timestamps, ISO 8601 dates and simple relative formats. Other
//! formats and named time zones need timelib and its time zone database.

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
            (
                "timezone_type",
                Value::Int(match value.timezone {
                    TimeZone::Utc => 3,
                    TimeZone::Offset(_) => 1,
                }),
            ),
            ("timezone", Value::from(value.timezone.name())),
        ]
        .into_iter()
        .collect()
    }
}

/// `new DateTimeZone($name)` for the zones without database.
pub fn timezone(name: &str) -> Option<TimeZone> {
    if name.eq_ignore_ascii_case("utc") || name.eq_ignore_ascii_case("z") {
        return Some(TimeZone::Utc);
    }
    TimeZone::parse(name)
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn number(s: &str, digits: usize) -> Option<(i64, &str)> {
    if s.len() < digits || !s.as_bytes()[..digits].iter().all(u8::is_ascii_digit) {
        return None;
    }
    Some((s[..digits].parse().ok()?, &s[digits..]))
}

/// "YYYY-MM-DD[( |T)HH:MM[:SS]][zone]".
fn iso(text: &str) -> Option<i64> {
    let (year, rest) = number(text, 4)?;
    let rest = rest.strip_prefix('-')?;
    let (month, rest) = number(rest, 2)?;
    let rest = rest.strip_prefix('-')?;
    let (day, mut rest) = number(rest, 2)?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let mut seconds = 0;
    if let Some(time) = rest.strip_prefix(['T', 't', ' ']) {
        let (hour, after) = number(time, 2)?;
        let after = after.strip_prefix(':')?;
        let (minute, after) = number(after, 2)?;
        let (second, after) = match after.strip_prefix(':') {
            Some(s) => number(s, 2)?,
            None => (0, after),
        };
        if hour > 23 || minute > 59 || second > 59 {
            return None;
        }
        seconds = hour * 3600 + minute * 60 + second;
        rest = after;
    }
    let offset = match rest.trim_start() {
        "" => 0,
        zone => i64::from(timezone(zone)?.offset()),
    };
    Some(days_from_civil(year, month, day) * 86400 + seconds - offset)
}

/// "+1 day", "-2 hours", "3 weeks ago" relative to `base`.
fn relative(text: &str, base: i64) -> Option<i64> {
    let lower = text.to_ascii_lowercase();
    let mut words: Vec<&str> = lower.split_whitespace().collect();
    let ago = words.last() == Some(&"ago");
    if ago {
        words.pop();
    }
    let (amount, unit) = match words.as_slice() {
        [amount, unit] => (*amount, *unit),
        [joined] => {
            let split = joined.find(|c: char| c.is_ascii_alphabetic())?;
            (&joined[..split], &joined[split..])
        }
        _ => return None,
    };
    let sign = if amount.starts_with('-') { -1 } else { 1 };
    let digits = amount.trim_start_matches(['+', '-']);
    if digits.is_empty() || !digits.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let amount: i64 = digits.parse().ok()?;
    let delta = if ago { -sign * amount } else { sign * amount };
    match unit.trim_end_matches('s') {
        "month" => return Some(add_months(base, delta)),
        "year" => return Some(add_months(base, delta * 12)),
        _ => {}
    }
    let factor = match unit.trim_end_matches('s') {
        "sec" | "second" => 1,
        "min" | "minute" => 60,
        "hour" => 3600,
        "day" => 86400,
        "week" => 604800,
        _ => return None,
    };
    Some(base + delta * factor)
}

/// A day the month does not have is one of the next month, as in PHP.
fn add_months(base: i64, months: i64) -> i64 {
    let (days, time) = (base.div_euclid(86400), base.rem_euclid(86400));
    let date = DateTime::new(days * 86400, TimeZone::Utc);
    let part = |format: &[u8]| -> i64 {
        String::from_utf8_lossy(&date.format(format))
            .parse()
            .unwrap_or_default()
    };
    let month = part(b"Y") * 12 + part(b"n") - 1 + months;
    let first = days_from_civil(month.div_euclid(12), month.rem_euclid(12) + 1, 1);
    (first + part(b"j") - 1) * 86400 + time
}

/// `strtotime($text, $base)` for the supported formats; `Err` for the others.
pub fn strtotime(text: &str, base: i64) -> Result<i64> {
    let trimmed = text.trim();
    if let Some(timestamp) = trimmed.strip_prefix('@') {
        let (negative, digits) = match timestamp.strip_prefix('-') {
            Some(digits) => (true, digits),
            None => (false, timestamp.strip_prefix('+').unwrap_or(timestamp)),
        };
        if !digits.is_empty() && digits.bytes().all(|c| c.is_ascii_digit()) {
            let value: i64 = digits
                .parse()
                .map_err(|_| crate::unsupported(format!("strtotime(\"{text}\")")))?;
            return Ok(if negative { -value } else { value });
        }
    }
    let midnight = base - base.rem_euclid(86400);
    match trimmed.to_ascii_lowercase().as_str() {
        "now" | "" => return Ok(base),
        "today" | "midnight" => return Ok(midnight),
        "tomorrow" => return Ok(midnight + 86400),
        "yesterday" => return Ok(midnight - 86400),
        _ => {}
    }
    iso(trimmed)
        .or_else(|| relative(trimmed, base))
        .ok_or_else(|| crate::unsupported(format!("strtotime(\"{text}\")")))
}
