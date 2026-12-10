//! Dates of the backend: `BackendUtility::date()`, `datetime()`, `datetimesec()`, `time()`,
//! `calcAge()`, `dateTimeAge()` with `$GLOBALS['TYPO3_CONF_VARS']['SYS']['ddmmyy']` and
//! `['hhmm']`, and `DateFormatter::formatDateInterval()`.

use typo3_php::datetime::{DateTime, TimeZone};

use crate::php::{to_string, trim_explode};
use crate::{Context, Error};

/// PHP `date()` in the given time zone.
pub fn php_date(format: &str, timestamp: i64, timezone: TimeZone) -> String {
    String::from_utf8_lossy(&DateTime::new(timestamp, timezone).format(format.as_bytes()))
        .into_owned()
}

fn sys(ctx: &Context<'_>, name: &str, default: &str) -> String {
    ctx.auth
        .sys(&[name])
        .map(to_string)
        .unwrap_or_else(|| default.to_string())
}

/// `BackendUtility::date()`.
pub fn date(ctx: &Context<'_>, timestamp: i64) -> String {
    php_date(&sys(ctx, "ddmmyy", "d-m-y"), timestamp, ctx.timezone)
}

/// `BackendUtility::datetime()`.
pub fn datetime(ctx: &Context<'_>, timestamp: i64) -> String {
    let format = format!(
        "{} {}",
        sys(ctx, "ddmmyy", "d-m-y"),
        sys(ctx, "hhmm", "H:i")
    );
    php_date(&format, timestamp, ctx.timezone)
}

/// `BackendUtility::datetimesec()`.
pub fn datetimesec(ctx: &Context<'_>, timestamp: i64) -> String {
    let format = format!("{} H:i:s", sys(ctx, "ddmmyy", "d-m-y"));
    php_date(&format, timestamp, ctx.timezone)
}

/// `BackendUtility::time()`.
pub fn time(timestamp: i64, with_seconds: bool) -> String {
    let format = if with_seconds { "H:i:s" } else { "H:i" };
    php_date(format, timestamp, TimeZone::Utc)
}

/// The fields of a `DateInterval` the formatter reads.
#[derive(Debug, Clone, Copy)]
pub struct Interval {
    pub years: i64,
    pub days: i64,
    pub hours: i64,
    pub minutes: i64,
    pub invert: bool,
}

/// `$from->diff($to)` for two timestamps in a time zone without daylight saving changes.
pub fn diff(from: i64, to: i64, timezone: TimeZone) -> Interval {
    let invert = to < from;
    let (earlier, later) = if invert { (to, from) } else { (from, to) };
    let seconds = later - earlier;
    let parts = |timestamp: i64| -> Vec<i64> {
        php_date("Y n j G i s", timestamp, timezone)
            .split(' ')
            .map(|part| part.parse::<i64>().unwrap_or(0))
            .collect()
    };
    let (a, b) = (parts(earlier), parts(later));
    let mut years = b[0] - a[0];
    if (b[1], b[2], b[3], b[4], b[5]) < (a[1], a[2], a[3], a[4], a[5]) {
        years -= 1;
    }
    Interval {
        years: years.max(0),
        days: seconds / 86400,
        hours: seconds % 86400 / 3600,
        minutes: seconds % 3600 / 60,
        invert,
    }
}

/// `DateFormatter::formatDateInterval()`.
pub fn format_date_interval(interval: Interval, labels: &str) -> String {
    let mut labels = trim_explode("|", labels, true);
    if labels.len() == 4 {
        labels.extend(labels.clone());
    } else if labels.len() != 8 {
        labels = ["min", "hrs", "days", "yrs", "min", "hour", "day", "year"]
            .iter()
            .map(|label| label.to_string())
            .collect();
    }
    let mut sign = if interval.invert { "-" } else { "" };
    if interval.years > 0 {
        let label = if interval.years == 1 {
            &labels[7]
        } else {
            &labels[3]
        };
        return format!("{sign}{} {label}", interval.years);
    }
    if interval.days > 0 {
        let label = if interval.days == 1 {
            &labels[6]
        } else {
            &labels[2]
        };
        return format!("{sign}{} {label}", interval.days);
    }
    if interval.hours > 0 {
        let label = if interval.hours == 1 {
            &labels[5]
        } else {
            &labels[1]
        };
        return format!("{sign}{} {label}", interval.hours);
    }
    if interval.minutes == 0 {
        sign = "";
    }
    let label = if interval.minutes == 1 {
        &labels[4]
    } else {
        &labels[0]
    };
    format!("{sign}{} {label}", interval.minutes)
}

/// `BackendUtility::calcAge()`.
pub fn calc_age(ctx: &Context<'_>, seconds: i64, labels: &str) -> String {
    let now = ctx.auth.exec_time;
    let then = now - seconds;
    let sign = if then > now { "-" } else { "" };
    let mut interval = diff(now, then, ctx.timezone);
    interval.invert = false;
    format!("{sign}{}", format_date_interval(interval, labels))
}

/// `BackendUtility::dateTimeAge()`.
pub fn date_time_age(
    ctx: &Context<'_>,
    timestamp: i64,
    prefix: i64,
    kind: &str,
) -> Result<String, Error> {
    if timestamp == 0 {
        return Ok(String::new());
    }
    let label = ctx.sl(
        "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.minutesHoursDaysYears",
    )?;
    let age = format!(
        " ({})",
        calc_age(ctx, prefix * (ctx.auth.exec_time - timestamp), &label)
    );
    let date = if kind == "date" {
        date(ctx, timestamp)
    } else {
        datetime(ctx, timestamp)
    };
    Ok(format!("{date}{age}"))
}
