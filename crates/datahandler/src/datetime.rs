//! Date handling of `checkValueForDatetime()`: `DateTimeFactory` and
//! `QueryHelper::transformDateTimeToDatabaseValue()` with PHP's `DateTimeImmutable` semantics
//! for ISO 8601 and database notation.

use typo3_php::datetime::TimeZone;
use typo3_php::{Array, Object, Value};

use crate::Error;
use crate::php::{self, get, string_at};

/// A point in time with its time zone, like `DateTimeImmutable`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DateTime {
    pub timestamp: i64,
    zone: TimeZone,
}

impl DateTime {
    fn date(&self) -> typo3_php::datetime::DateTime {
        typo3_php::datetime::DateTime::new(self.timestamp, self.zone)
    }

    fn of(date: typo3_php::datetime::DateTime) -> Self {
        from_timestamp(date.timestamp, date.timezone)
    }

    fn from_local(local: i64, zone: TimeZone) -> DateTime {
        from_timestamp(zone.timestamp_of(local), zone)
    }

    /// `setTime()` with seconds of the day, on the date or on 1970-01-01.
    fn with_time(&self, seconds: i64, is_first_day: bool) -> DateTime {
        let date = self.date();
        let midnight = match is_first_day {
            true => 0,
            false => date.local() - date.time_of_day(),
        };
        Self::of(date.with_local(midnight + seconds))
    }

    fn format(&self, format: &str) -> String {
        String::from_utf8_lossy(&self.date().format(format.as_bytes())).into_owned()
    }
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let (year, month) = if month > 12 {
        (year + 1, month - 12)
    } else {
        (year, month)
    };
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// `new \DateTimeImmutable($value)` for ISO 8601 and database notation: values without offset
/// are local time of the zone.
pub fn parse(value: &str, zone: TimeZone) -> Option<DateTime> {
    let value = value.trim();
    let bytes = value.as_bytes();
    let number = |range: std::ops::Range<usize>| -> Option<i64> {
        let part = value.get(range)?;
        part.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| part.parse().ok())?
    };
    if bytes.len() < 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let mut rest = &value[10..];
    let (mut hour, mut minute, mut second) = (0, 0, 0);
    let mut fixed = None;
    if let Some(time) = rest.strip_prefix(['T', ' ']) {
        let numbers = |text: &str| text.parse::<i64>().ok();
        hour = numbers(time.get(0..2)?)?;
        if time.as_bytes().get(2) != Some(&b':') {
            return None;
        }
        minute = numbers(time.get(3..5)?)?;
        rest = &time[5..];
        if let Some(seconds) = rest.strip_prefix(':') {
            second = numbers(seconds.get(0..2)?)?;
            rest = &seconds[2..];
            if let Some(fraction) = rest.strip_prefix('.') {
                let digits = fraction.bytes().take_while(u8::is_ascii_digit).count();
                rest = &fraction[digits..];
            }
        }
        if rest == "Z" {
            fixed = Some(TimeZone::Utc);
            rest = "";
        } else if let Some(sign) = rest.chars().next().filter(|c| *c == '+' || *c == '-') {
            let zone: String = rest[1..].chars().filter(|c| *c != ':').collect();
            if zone.len() != 4 {
                return None;
            }
            let hours: i32 = zone[0..2].parse().ok()?;
            let minutes: i32 = zone[2..4].parse().ok()?;
            let offset = (hours * 3600 + minutes * 60) * if sign == '-' { -1 } else { 1 };
            fixed = Some(TimeZone::Offset(offset));
            rest = "";
        }
    }
    if !rest.is_empty() || hour > 24 || minute > 59 || second > 60 {
        return None;
    }
    let local = days_from_civil(year, month, day) * 86400 + hour * 3600 + minute * 60 + second;
    Some(DateTime::from_local(local, fixed.unwrap_or(zone)))
}

/// `DateTimeFactory::createFromTimestamp()`: the timestamp in the zone.
pub fn from_timestamp(timestamp: i64, zone: TimeZone) -> DateTime {
    DateTime { timestamp, zone }
}

/// A `DateTime` or `DateTimeImmutable` object in a data map, with the properties PHP exposes:
/// the local time and the time zone (type 1 an offset like `+01:00`, type 2 an abbreviation,
/// type 3 an identifier).
#[derive(Debug, Clone, PartialEq)]
pub struct DateTimeObject {
    pub class: String,
    /// `Y-m-d H:i:s.u` in the time zone of the object.
    pub date: String,
    pub timezone_type: i64,
    pub timezone: String,
}

impl Object for DateTimeObject {
    fn class_name(&self) -> &str {
        &self.class
    }

    fn properties(&self) -> Array {
        let mut properties = Array::new();
        properties.insert("date", Value::from(self.date.as_str()));
        properties.insert("timezone_type", Value::Int(self.timezone_type));
        properties.insert("timezone", Value::from(self.timezone.as_str()));
        properties
    }
}

/// The point in time of a `DateTimeInterface` value, `None` for other values.
pub fn from_object(value: &Value) -> Option<Result<DateTime, Error>> {
    let Value::Object(object) = value else {
        return None;
    };
    if !matches!(object.class_name(), "DateTime" | "DateTimeImmutable") {
        return None;
    }
    let properties = object.properties();
    let date = string_at(&properties, "date");
    let timezone = string_at(&properties, "timezone");
    let zone = match get(&properties, "timezone_type").map_or(3, php::int) {
        1 => {
            let sign = if timezone.starts_with('-') { -1 } else { 1 };
            let digits: String = timezone.chars().filter(char::is_ascii_digit).collect();
            let hours: i32 = digits.get(0..2).and_then(|h| h.parse().ok()).unwrap_or(0);
            let minutes: i32 = digits.get(2..4).and_then(|m| m.parse().ok()).unwrap_or(0);
            TimeZone::Offset(sign * (hours * 3600 + minutes * 60))
        }
        2 => match timezone.to_ascii_uppercase().as_str() {
            "Z" | "UTC" | "GMT" => TimeZone::Offset(0),
            "CET" => TimeZone::Offset(3600),
            "CEST" => TimeZone::Offset(7200),
            _ => {
                return Some(Err(Error::unsupported(format!(
                    "the time zone abbreviation {timezone}"
                ))));
            }
        },
        _ => match TimeZone::parse(&timezone) {
            Some(zone) => zone,
            None => return Some(Err(Error::unsupported(format!("the time zone {timezone}")))),
        },
    };
    let local = parse(date.get(0..19).unwrap_or(&date), TimeZone::Utc)?;
    Some(Ok(DateTime::from_local(local.timestamp, zone)))
}

fn persistence_type(config: &Array) -> Option<String> {
    let db_type = string_at(config, "dbType");
    ["date", "datetime", "time"]
        .contains(&db_type.as_str())
        .then_some(db_type)
}

fn empty_format(persistence: Option<&str>) -> Option<&'static str> {
    match persistence {
        Some("date") => Some("0000-00-00"),
        Some("datetime") => Some("0000-00-00 00:00:00"),
        Some("time") => Some("00:00:00"),
        _ => None,
    }
}

/// `DateTimeFactory::getFormatFromTCAConfig()`.
pub fn format_from_config(config: &Array) -> String {
    let format = get(config, "format").map(php::string);
    let persistence = persistence_type(config);
    let format_is = |names: &[&str]| format.as_deref().is_some_and(|f| names.contains(&f));
    if format_is(&["datetime", "datetimesec", "date"]) && persistence.as_deref() == Some("time") {
        return "timesec".into();
    }
    if format_is(&["time", "timesec", "datetime", "datetimesec"])
        && persistence.as_deref() == Some("date")
    {
        return "date".into();
    }
    if format_is(&["datetime", "date", "time", "timesec", "datetimesec"]) {
        return format.unwrap_or_default();
    }
    match persistence.as_deref() {
        Some("time") => "timesec".into(),
        Some(persistence) => persistence.into(),
        None => "datetime".into(),
    }
}

/// `DateTimeFactory::createFromDatabaseValueAndTCAConfig()` of an integer value.
pub fn from_database_value(value: i64, config: &Array, zone: TimeZone) -> Option<DateTime> {
    let persistence = persistence_type(config);
    let is_nullable = get(config, "nullable").map_or(persistence.is_some(), Value::to_bool);
    let format = format_from_config(config);
    let empty_value = if is_nullable {
        None
    } else {
        Some(empty_format(persistence.as_deref()).map_or(Value::Int(0), Value::from))
    };
    if empty_value.is_some_and(|empty| php::identical(&empty, &Value::Int(value))) {
        return None;
    }
    let datetime = if format == "time" || format == "timesec" {
        DateTime::from_local(value, zone)
    } else {
        from_timestamp(value, zone)
    };
    Some(match format.as_str() {
        "time" => datetime.with_time(datetime.date().time_of_day() / 60 * 60, true),
        "timesec" => datetime.with_time(datetime.date().time_of_day(), true),
        "date" => datetime.with_time(0, false),
        _ => datetime,
    })
}

/// `QueryHelper::transformDateTimeToDatabaseValue()`; native datetime values are stored in the
/// local time of the zone.
pub fn to_database_value(
    datetime: Option<DateTime>,
    is_nullable: bool,
    format: &str,
    persistence: Option<&str>,
    zone: TimeZone,
) -> Value {
    let Some(datetime) = datetime else {
        if is_nullable {
            return Value::Null;
        }
        return match empty_format(persistence) {
            Some(empty) => Value::from(empty),
            None if persistence.is_none() => Value::Int(0),
            None => Value::Null,
        };
    };
    let time = datetime.date().time_of_day();
    let datetime = if format == "time" {
        datetime.with_time(time / 60 * 60, true)
    } else if format == "timesec" || persistence == Some("time") {
        datetime.with_time(time, true)
    } else if format == "date" || persistence == Some("date") {
        datetime.with_time(0, false)
    } else {
        datetime
    };
    match persistence {
        Some("datetime") => {
            Value::from(from_timestamp(datetime.timestamp, zone).format("Y-m-d H:i:s"))
        }
        Some("date") => Value::from(datetime.format("Y-m-d")),
        Some("time") => Value::from(datetime.format("H:i:s")),
        _ => {
            if format == "timesec" || format == "time" {
                Value::Int(datetime.date().time_of_day())
            } else {
                Value::Int(datetime.timestamp)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn berlin() -> TimeZone {
        TimeZone::parse("Europe/Berlin").unwrap()
    }

    #[test]
    fn parses_iso_and_database_dates() {
        let utc = TimeZone::Utc;
        assert_eq!(
            parse("1970-01-01T00:00:00", utc).map(|d| d.timestamp),
            Some(0)
        );
        assert_eq!(
            parse("2016-01-01 10:11:12", utc).map(|d| d.timestamp),
            Some(1451643072)
        );
        assert_eq!(
            parse("1999-11-11T12:11:11+01:00", utc).map(|d| d.timestamp),
            Some(942318671)
        );
        assert_eq!(
            parse("2016-01-01", utc).map(|d| d.timestamp),
            Some(1451606400)
        );
        assert!(parse("garbage", utc).is_none());
    }

    #[test]
    fn local_times_follow_daylight_saving_time() {
        assert_eq!(
            parse("2014-10-22T23:58:00", berlin()).map(|d| d.timestamp),
            Some(1414015080)
        );
        assert_eq!(
            parse("2014-12-22T23:58:00", berlin()).map(|d| d.timestamp),
            Some(1419289080)
        );
        assert_eq!(
            parse("2014-03-30T02:30:00", berlin()).map(|d| d.timestamp),
            Some(1396143000)
        );
        let native = to_database_value(
            parse("2014-10-22T23:58:00Z", TimeZone::Utc),
            true,
            "datetime",
            Some("datetime"),
            berlin(),
        );
        assert_eq!(php::string(&native), "2014-10-23 01:58:00");
    }

    #[test]
    fn converts_to_database_values() {
        let utc = TimeZone::Utc;
        let datetime = parse("2016-01-01 10:11:12", utc);
        assert_eq!(
            php::int(&to_database_value(datetime, false, "date", None, utc)),
            1451606400
        );
        assert_eq!(
            php::int(&to_database_value(datetime, false, "timesec", None, utc)),
            36672
        );
        assert_eq!(
            php::string(&to_database_value(
                datetime,
                true,
                "datetime",
                Some("datetime"),
                utc
            )),
            "2016-01-01 10:11:12"
        );
        let mut config = Array::new();
        config.insert("nullable", Value::Bool(true));
        let epoch = from_database_value(0, &config, berlin());
        assert_eq!(
            php::int(&to_database_value(epoch, true, "date", None, berlin())),
            -3600
        );
    }
}
