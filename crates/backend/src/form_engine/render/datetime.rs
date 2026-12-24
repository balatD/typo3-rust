//! The `\DateTimeImmutable` values of datetime fields: `DateTimeFactory::createFromDatabaseValueAndTCAConfig()`
//! as `DatabaseRowDateTimeFields` applies it, and their formatting for elements and record titles.

use typo3_php::datetime::{DateTime, TimeZone};
use typo3_php::{Array, Key, Object, Value};

use crate::Error;
use crate::form_engine::{FormEngine, string_of};

/// A `DateTimeImmutable` in the time zone of the server.
#[derive(Debug, Clone, Copy)]
pub(crate) struct DateTimeValue(pub DateTime);

impl Object for DateTimeValue {
    fn class_name(&self) -> &str {
        "DateTimeImmutable"
    }

    fn instance_of(&self, class: &str) -> bool {
        ["DateTimeImmutable", "DateTimeInterface"]
            .iter()
            .any(|name| name.eq_ignore_ascii_case(class))
    }
}

impl DateTimeValue {
    pub fn timestamp(&self) -> i64 {
        self.0.timestamp
    }

    /// `format()`.
    pub fn format(&self, format: &str) -> String {
        String::from_utf8_lossy(&self.0.format(format.as_bytes())).into_owned()
    }
}

/// The date of a value of the database row, `None` for `null`.
pub(crate) fn as_datetime(value: &Value) -> Option<DateTimeValue> {
    match value {
        Value::Object(object) if object.class_name() == "DateTimeImmutable" => {
            let properties = object.properties();
            let timestamp = properties
                .get(&Key::from("timestamp"))
                .map(crate::php::to_int)?;
            let offset = properties
                .get(&Key::from("offset"))
                .map(crate::php::to_int)?;
            Some(DateTimeValue(DateTime::new(timestamp, zone(offset as i32))))
        }
        _ => None,
    }
}

fn zone(offset: i32) -> TimeZone {
    if offset == 0 {
        TimeZone::Utc
    } else {
        TimeZone::Offset(offset)
    }
}

/// The zone of the server time zone; time zones with transitions are not ported here.
pub(crate) fn server_zone(timezone: &str) -> Result<TimeZone, Error> {
    match timezone {
        "UTC" | "Etc/UTC" | "Universal" | "Zulu" => Ok(TimeZone::Utc),
        other => TimeZone::parse(other).ok_or_else(|| {
            Error::unsupported(format!("dates of FormEngine in the time zone {other}"))
        }),
    }
}

/// The datetime object of the database row as PHP value; it keeps its timestamp and zone
/// offset as properties.
struct StoredDateTime {
    timestamp: i64,
    offset: i32,
}

impl Object for StoredDateTime {
    fn class_name(&self) -> &str {
        "DateTimeImmutable"
    }

    fn properties(&self) -> Array {
        let mut properties = Array::new();
        properties.insert("timestamp", self.timestamp);
        properties.insert("offset", i64::from(self.offset));
        properties
    }

    fn call_method(&self, name: &str, _: Vec<Value>) -> Result<Value, typo3_php::Error> {
        if name.eq_ignore_ascii_case("getTimestamp") {
            return Ok(Value::Int(self.timestamp));
        }
        Err(typo3_php::Error::new(
            typo3_php::Error::ERROR,
            format!("Call to undefined method DateTimeImmutable::{name}()"),
        ))
    }

    fn instance_of(&self, class: &str) -> bool {
        ["DateTimeImmutable", "DateTimeInterface"]
            .iter()
            .any(|name| name.eq_ignore_ascii_case(class))
    }
}

/// `DateTimeFactory::createFromDatabaseValueAndTCAConfig()`, `null` for empty values and for
/// invalid ones (`InvalidArgumentException`).
pub(crate) fn from_database(value: &Value, config: &Array, timezone: &str) -> Result<Value, Error> {
    if value.is_null() || matches!(value, Value::String(s) if s.is_empty()) {
        return Ok(Value::Null);
    }
    let db_type = string_of(config, "dbType");
    let persistence = ["date", "datetime", "time"].contains(&db_type.as_str());
    if persistence {
        return Err(Error::unsupported(
            "native date and time columns in FormEngine",
        ));
    }
    let nullable = config
        .get(&Key::from("nullable"))
        .is_some_and(Value::to_bool);
    let format = typo3_datahandler::datetime::format_from_config(config);
    if !typo3_backend_utility::php::can_be_interpreted_as_integer(value) {
        return Err(Error::unsupported("datetime values that are no timestamps"));
    }
    let integer = crate::php::to_int(value);
    if !nullable && integer == 0 {
        return Ok(Value::Null);
    }
    let zone = server_zone(timezone)?;
    let offset = i64::from(zone.offset());
    let local = match format.as_str() {
        "time" => {
            let seconds = integer.rem_euclid(86400);
            seconds - seconds % 60
        }
        "timesec" => integer.rem_euclid(86400),
        "date" => (integer + offset).div_euclid(86400) * 86400,
        _ => integer + offset,
    };
    Ok(Value::object(StoredDateTime {
        timestamp: local - offset,
        offset: zone.offset(),
    }))
}

/// `TcaRecordTitle::getRecordTitleForDatetimeType()`.
pub(crate) fn record_title(
    engine: &FormEngine<'_, '_, '_>,
    value: &Value,
    config: &Array,
) -> Result<String, Error> {
    let Some(datetime) = as_datetime(value) else {
        return Ok(String::new());
    };
    let format = typo3_datahandler::datetime::format_from_config(config);
    Ok(match format.as_str() {
        "date" => {
            let mut suffix = String::new();
            if !config
                .get(&Key::from("disableAgeDisplay"))
                .is_some_and(Value::to_bool)
            {
                let now = engine.shell.scope.globals.exec_time;
                let interval = typo3_backend_utility::date::diff(
                    now,
                    datetime.timestamp(),
                    engine.utility.timezone,
                );
                let labels = engine.sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.minutesHoursDaysYears")?;
                suffix = format!(
                    " ({})",
                    typo3_backend_utility::date::format_date_interval(interval, &labels)
                );
            }
            format!(
                "{}{suffix}",
                typo3_backend_utility::date::date(&engine.utility, datetime.timestamp())
            )
        }
        "time" => datetime.format("H:i"),
        "timesec" => datetime.format("H:i:s"),
        "datetime" => typo3_backend_utility::date::datetime(&engine.utility, datetime.timestamp()),
        "datetimesec" => {
            typo3_backend_utility::date::datetimesec(&engine.utility, datetime.timestamp())
        }
        _ => String::new(),
    })
}
