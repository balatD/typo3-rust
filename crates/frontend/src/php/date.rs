//! `date()`, `gmdate()` and the parts of `DateTime::diff()` that
//! `calcAge()` uses.

use typo3_php::datetime::default_timezone;

/// `date()` (`local`) or `gmdate()`.
pub fn date(format: &str, timestamp: i64, local: bool) -> String {
    match local {
        true => typo3_php::datetime::date(format, timestamp),
        false => typo3_authentication::php::gmdate(format, timestamp),
    }
}

/// The parts of the absolute `DateTime::diff()` between two timestamps that
/// `DateFormatter::formatDateInterval()` reads: years, total days, hours, minutes.
pub fn diff(a: i64, b: i64) -> (i64, i64, i64, i64) {
    let date = |time| typo3_php::datetime::DateTime::new(time, default_timezone());
    let diff = date(a).diff(&date(b));
    (diff.years, diff.days, diff.hours, diff.minutes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_dates() {
        assert_eq!(
            date("d.m.Y H:i:s D l N jS z W o t L", 1443780000, true),
            "02.10.2015 10:00:00 Fri Friday 5 2nd 274 40 2015 31 0"
        );
        assert_eq!(date("T e I O P p", 0, true), "UTC UTC 0 +0000 +00:00 Z");
        assert_eq!(date("T", 0, false), "GMT");
        assert_eq!(date("Y\\", 0, true), "1970\0");
        assert_eq!(
            date("c r U B", 1346500800, true),
            "2012-09-01T12:00:00+00:00 Sat, 01 Sep 2012 12:00:00 +0000 1346500800 541"
        );
    }
}
