//! Date handling of `checkValueForDatetime()`: `DateTimeFactory` and
//! `QueryHelper::transformDateTimeToDatabaseValue()` with PHP's `DateTimeImmutable` semantics
//! for ISO 8601 and database notation, in UTC or a Central European time zone.

use typo3_php::{Array, Object, Value};

use crate::Error;
use crate::php::{self, get, string_at};

/// A time zone of the server (`date_default_timezone_get()`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeZone {
    Utc,
    /// CET/CEST with the daylight saving time rules of Germany since 1980
    /// (`Europe/Berlin` and the zones sharing its rules).
    CentralEurope,
}

impl TimeZone {
    /// The zone of a time zone identifier, `None` if the rules are not known.
    pub fn from_name(name: &str) -> Option<TimeZone> {
        match name {
            "UTC" | "Etc/UTC" | "GMT" | "Etc/GMT" | "Universal" | "Zulu" => Some(TimeZone::Utc),
            "Europe/Berlin" | "Europe/Amsterdam" | "Europe/Brussels" | "Europe/Copenhagen"
            | "Europe/Luxembourg" | "Europe/Madrid" | "Europe/Oslo" | "Europe/Paris"
            | "Europe/Rome" | "Europe/Stockholm" | "Europe/Vienna" | "Europe/Zurich"
            | "Europe/Prague" | "Europe/Warsaw" | "Europe/Budapest" | "CET" => {
                Some(TimeZone::CentralEurope)
            }
            _ => None,
        }
    }

    /// The UTC offset at a point in time.
    fn offset_at(self, timestamp: i64) -> i64 {
        match self {
            TimeZone::Utc => 0,
            TimeZone::CentralEurope => {
                let (year, _, _) = civil_from_days((timestamp + 3600).div_euclid(86400));
                match summer_time(year) {
                    Some((start, end)) if timestamp >= start && timestamp < end => 7200,
                    _ => 3600,
                }
            }
        }
    }

    /// The timestamp of a local time: a time in a gap moves forward, an ambiguous time takes
    /// the earlier offset, like PHP.
    fn timestamp_of_local(self, local: i64) -> i64 {
        match self {
            TimeZone::Utc => local,
            TimeZone::CentralEurope => {
                let summer = local - 7200;
                if self.offset_at(summer) == 7200 {
                    return summer;
                }
                let winter = local - 3600;
                if self.offset_at(winter) == 3600 {
                    return winter;
                }
                local - 3600
            }
        }
    }
}

/// The start and end of daylight saving time in a year, in UTC.
fn summer_time(year: i64) -> Option<(i64, i64)> {
    let last_sunday = |month: i64| {
        let last_day = days_from_civil(year, month + 1, 1) - 1;
        last_day - (last_day + 4).rem_euclid(7)
    };
    let start = match year {
        ..1980 => return None,
        1980 => days_from_civil(1980, 4, 6),
        _ => last_sunday(3),
    };
    let end = if year < 1996 {
        last_sunday(9)
    } else {
        last_sunday(10)
    };
    Some((start * 86400 + 3600, end * 86400 + 3600))
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Zone {
    Fixed(i64),
    Named(TimeZone),
}

/// A point in time with its time zone, like `DateTimeImmutable`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DateTime {
    pub timestamp: i64,
    zone: Zone,
}

impl DateTime {
    fn offset(&self) -> i64 {
        match self.zone {
            Zone::Fixed(offset) => offset,
            Zone::Named(zone) => zone.offset_at(self.timestamp),
        }
    }

    fn from_local(local: i64, zone: Zone) -> DateTime {
        let timestamp = match zone {
            Zone::Fixed(offset) => local - offset,
            Zone::Named(zone) => zone.timestamp_of_local(local),
        };
        DateTime { timestamp, zone }
    }

    fn parts(&self) -> (i64, i64, i64, i64, i64, i64) {
        let local = self.timestamp + self.offset();
        let days = local.div_euclid(86400);
        let seconds = local.rem_euclid(86400);
        let (year, month, day) = civil_from_days(days);
        (
            year,
            month,
            day,
            seconds / 3600,
            (seconds % 3600) / 60,
            seconds % 60,
        )
    }

    /// `setDate()` and `setTime()`.
    fn with(&self, date: Option<(i64, i64, i64)>, time: Option<(i64, i64, i64)>) -> DateTime {
        let (year, month, day, hour, minute, second) = self.parts();
        let (year, month, day) = date.unwrap_or((year, month, day));
        let (hour, minute, second) = time.unwrap_or((hour, minute, second));
        let local = days_from_civil(year, month, day) * 86400 + hour * 3600 + minute * 60 + second;
        DateTime::from_local(local, self.zone)
    }

    /// `setTimezone()`.
    fn in_zone(&self, zone: TimeZone) -> DateTime {
        DateTime {
            timestamp: self.timestamp,
            zone: Zone::Named(zone),
        }
    }

    fn format(&self, format: &str) -> String {
        let (year, month, day, hour, minute, second) = self.parts();
        match format {
            "Y-m-d" => format!("{year:04}-{month:02}-{day:02}"),
            "H:i:s" => format!("{hour:02}:{minute:02}:{second:02}"),
            _ => format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}"),
        }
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

fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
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
            fixed = Some(0);
            rest = "";
        } else if let Some(sign) = rest.chars().next().filter(|c| *c == '+' || *c == '-') {
            let zone: String = rest[1..].chars().filter(|c| *c != ':').collect();
            if zone.len() != 4 {
                return None;
            }
            let hours: i64 = zone[0..2].parse().ok()?;
            let minutes: i64 = zone[2..4].parse().ok()?;
            fixed = Some((hours * 3600 + minutes * 60) * if sign == '-' { -1 } else { 1 });
            rest = "";
        }
    }
    if !rest.is_empty() || hour > 24 || minute > 59 || second > 60 {
        return None;
    }
    let local = days_from_civil(year, month, day) * 86400 + hour * 3600 + minute * 60 + second;
    Some(DateTime::from_local(
        local,
        fixed.map_or(Zone::Named(zone), Zone::Fixed),
    ))
}

/// `DateTimeFactory::createFromTimestamp()`: the timestamp in the zone.
pub fn from_timestamp(timestamp: i64, zone: TimeZone) -> DateTime {
    DateTime {
        timestamp,
        zone: Zone::Named(zone),
    }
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
            let hours: i64 = digits.get(0..2).and_then(|h| h.parse().ok()).unwrap_or(0);
            let minutes: i64 = digits.get(2..4).and_then(|m| m.parse().ok()).unwrap_or(0);
            Zone::Fixed(sign * (hours * 3600 + minutes * 60))
        }
        2 => match timezone.to_ascii_uppercase().as_str() {
            "Z" | "UTC" | "GMT" => Zone::Fixed(0),
            "CET" => Zone::Fixed(3600),
            "CEST" => Zone::Fixed(7200),
            _ => {
                return Some(Err(Error::unsupported(format!(
                    "the time zone abbreviation {timezone}"
                ))));
            }
        },
        _ => match TimeZone::from_name(&timezone) {
            Some(zone) => Zone::Named(zone),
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
        DateTime::from_local(value, Zone::Named(zone))
    } else {
        from_timestamp(value, zone)
    };
    Some(match format.as_str() {
        "time" => {
            let (_, _, _, hour, minute, _) = datetime.parts();
            datetime.with(Some((1970, 1, 1)), Some((hour, minute, 0)))
        }
        "timesec" => datetime.with(Some((1970, 1, 1)), None),
        "date" => datetime.with(None, Some((0, 0, 0))),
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
    let datetime = if format == "time" {
        let (_, _, _, hour, minute, _) = datetime.parts();
        datetime.with(Some((1970, 1, 1)), Some((hour, minute, 0)))
    } else if format == "timesec" || persistence == Some("time") {
        datetime.with(Some((1970, 1, 1)), None)
    } else if format == "date" || persistence == Some("date") {
        datetime.with(None, Some((0, 0, 0)))
    } else {
        datetime
    };
    match persistence {
        Some("datetime") => Value::from(datetime.in_zone(zone).format("Y-m-d H:i:s")),
        Some("date") => Value::from(datetime.format("Y-m-d")),
        Some("time") => Value::from(datetime.format("H:i:s")),
        _ => {
            if format == "timesec" || format == "time" {
                let (_, _, _, hour, minute, second) = datetime.parts();
                Value::Int(hour * 3600 + minute * 60 + second)
            } else {
                Value::Int(datetime.timestamp)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BERLIN: TimeZone = TimeZone::CentralEurope;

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
            parse("2014-10-22T23:58:00", BERLIN).map(|d| d.timestamp),
            Some(1414015080)
        );
        assert_eq!(
            parse("2014-12-22T23:58:00", BERLIN).map(|d| d.timestamp),
            Some(1419289080)
        );
        assert_eq!(
            parse("2014-03-30T02:30:00", BERLIN).map(|d| d.timestamp),
            Some(1396143000)
        );
        let native = to_database_value(
            parse("2014-10-22T23:58:00Z", TimeZone::Utc),
            true,
            "datetime",
            Some("datetime"),
            BERLIN,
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
        let epoch = from_database_value(0, &config, BERLIN);
        assert_eq!(
            php::int(&to_database_value(epoch, true, "date", None, BERLIN)),
            -3600
        );
    }
}
