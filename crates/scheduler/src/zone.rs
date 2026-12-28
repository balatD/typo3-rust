//! The functions of PHP that depend on `date_default_timezone_get()`.

use jiff::civil::DateTime;
use jiff::tz::{Offset, TimeZone};
use jiff::{Span, Timestamp};
use typo3_extbase::Error;

/// The time zone of the server.
#[derive(Debug, Clone)]
pub struct Zone(TimeZone);

impl Zone {
    /// A name such as "Europe/Berlin", as this machine knows it.
    pub fn named(name: &str) -> Result<Self, Error> {
        let zone = TimeZone::get(name);
        zone.map(Self)
            .map_err(|_| Error::unsupported(format!("the time zone {name}")))
    }

    pub fn of(zone: typo3_php::datetime::TimeZone) -> Self {
        let offset = Offset::from_seconds(zone.offset()).unwrap_or(Offset::UTC);
        Self(TimeZone::fixed(offset))
    }

    /// The local time of a timestamp.
    pub(crate) fn local(&self, timestamp: i64) -> DateTime {
        let timestamp = Timestamp::from_second(timestamp).unwrap_or_default();
        self.0.to_datetime(timestamp)
    }

    /// `mktime()`: a time that a clock change leaves out is moved behind it, of two equal ones the first
    /// one counts.
    pub(crate) fn timestamp(&self, local: DateTime) -> i64 {
        let timestamp = self.0.to_timestamp(local);
        timestamp.map_or(0, Timestamp::as_second)
    }

    /// `mktime(0, 0, 0)` of the day of a timestamp.
    pub(crate) fn midnight(&self, timestamp: i64) -> i64 {
        self.timestamp(self.local(timestamp).date().to_datetime(Default::default()))
    }

    /// `DateTimeImmutable::modify('+<days> days')`: a day on which the time does not exist changes it
    /// for the days after it, too.
    pub(crate) fn add_days(&self, local: DateTime, days: i64) -> DateTime {
        let next = local.checked_add(Span::new().days(days)).unwrap_or(local);
        self.local(self.timestamp(next))
    }
}
