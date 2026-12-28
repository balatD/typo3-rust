//! `date()`, `gmdate()`, TYPO3's `DateFormatter::strftime()` and the parts of `DateTime::diff()` that
//! `calcAge()` uses.

use typo3_php::datetime::default_timezone;

use crate::Error;

const DAY_SHORT: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const DAY_FULL: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];
const MONTH_SHORT: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const MONTH_FULL: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// A broken-down time.
#[derive(Debug, Clone, Copy)]
pub struct DateTime {
    pub timestamp: i64,
    pub year: i64,
    pub month: i64,
    pub day: i64,
    pub hour: i64,
    pub minute: i64,
    pub second: i64,
}

fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year.rem_euclid(400);
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

pub fn is_leap(year: i64) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

impl DateTime {
    /// The time a clock of the default time zone shows.
    pub fn from_timestamp(timestamp: i64) -> Self {
        let local = typo3_php::datetime::DateTime::new(timestamp, default_timezone()).local();
        Self::from_local(timestamp, local)
    }

    fn from_local(timestamp: i64, local: i64) -> Self {
        let days = local.div_euclid(86_400);
        let seconds = local.rem_euclid(86_400);
        let (year, month, day) = civil_from_days(days);
        DateTime {
            timestamp,
            year,
            month,
            day,
            hour: seconds / 3600,
            minute: seconds % 3600 / 60,
            second: seconds % 60,
        }
    }

    /// 0 = Sunday.
    fn day_of_week(&self) -> i64 {
        (days_from_civil(self.year, self.month, self.day) + 4).rem_euclid(7)
    }

    /// 0-based.
    pub fn day_of_year(&self) -> i64 {
        days_from_civil(self.year, self.month, self.day) - days_from_civil(self.year, 1, 1)
    }
}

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

/// `DateFormatter::strftime()` for a timestamp in the default time zone; `locale` is the system locale
/// (`setlocale(LC_TIME, 0)`). Locale-dependent formats are only available for English.
pub fn strftime(format: &str, timestamp: i64, locale: &str) -> Result<String, Error> {
    let t = DateTime::from_timestamp(timestamp);
    let b = format.as_bytes();
    let mut out = String::with_capacity(format.len() * 2);
    let mut last = 0;
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'%' || (i > 0 && b[i - 1] == b'%') {
            i += 1;
            continue;
        }
        let mut j = i + 1;
        let prefix = match b.get(j) {
            Some(&p @ (b'_' | b'#' | b'-')) => {
                j += 1;
                Some(p)
            }
            _ => None,
        };
        let Some(&letter) = b.get(j).filter(|c| c.is_ascii_alphabetic()) else {
            i += 1;
            continue;
        };
        out.push_str(&format[last..i]);
        let result = strftime_conversion(letter, &t, locale)?;
        out.push_str(&match prefix {
            Some(b'_') => {
                let zeros = result
                    .bytes()
                    .take(result.len().saturating_sub(1))
                    .take_while(|c| *c == b'0')
                    .count();
                format!("{}{}", " ".repeat(zeros), &result[zeros..])
            }
            Some(_) => {
                let zeros = result
                    .bytes()
                    .take(result.len().saturating_sub(1))
                    .take_while(|c| *c == b'0')
                    .count();
                result[zeros..].to_string()
            }
            None => result,
        });
        i = j + 1;
        last = i;
    }
    out.push_str(&format[last..]);
    Ok(out.replace("%%", "%"))
}

fn strftime_conversion(letter: u8, t: &DateTime, locale: &str) -> Result<String, Error> {
    let php = |format: &str| date(format, t.timestamp, true);
    let week_from = |first_weekday: i64| {
        let jan1 = days_from_civil(t.year, 1, 1) * 86_400;
        let jan1 = DateTime::from_local(jan1, jan1);
        let offset = (first_weekday - jan1.day_of_week()).rem_euclid(7);
        let weeks = 1.0 + (t.day_of_year() - offset) as f64 / 7.0;
        format!("{:02}", weeks as i64)
    };
    let hour12 = if t.hour % 12 != 0 { t.hour % 12 } else { 12 };
    let meridiem = if t.hour >= 12 { "PM" } else { "AM" };
    let intl = |pattern: &str| -> Result<String, Error> {
        let icu_locale = locale
            .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '-'))
            .next()
            .unwrap_or("");
        let english = matches!(locale, "C" | "POSIX") || icu_locale.starts_with("en");
        if !english {
            return Err(Error::Unsupported(format!(
                "strftime %{} for locale \"{locale}\"",
                letter as char
            )));
        }
        Ok(match pattern {
            "EEE" => DAY_SHORT[t.day_of_week() as usize].to_string(),
            "EEEE" => DAY_FULL[t.day_of_week() as usize].to_string(),
            "MMM" => MONTH_SHORT[t.month as usize - 1].to_string(),
            "MMMM" => MONTH_FULL[t.month as usize - 1].to_string(),
            // ICU 72+ (CLDR 42+) English: LONG date with SHORT time, SHORT date, MEDIUM time.
            "c" => format!(
                "{} {}, {} at {}:{:02}\u{202F}{}",
                MONTH_FULL[t.month as usize - 1],
                t.day,
                t.year,
                hour12,
                t.minute,
                meridiem
            ),
            "x" => format!("{}/{}/{:02}", t.month, t.day, t.year.rem_euclid(100)),
            "X" => format!(
                "{}:{:02}:{:02}\u{202F}{}",
                hour12, t.minute, t.second, meridiem
            ),
            _ => return Err(Error::Unsupported(format!("strftime %{}", letter as char))),
        })
    };
    Ok(match letter {
        b'a' => intl("EEE")?,
        b'A' => intl("EEEE")?,
        b'b' | b'h' => intl("MMM")?,
        b'B' => intl("MMMM")?,
        b'c' => intl("c")?,
        b'x' => intl("x")?,
        b'X' => intl("X")?,
        b'd' => php("d"),
        b'e' => format!("{:>2}", t.day),
        b'j' => format!("{:03}", t.day_of_year() + 1),
        b'u' => php("N"),
        b'w' => php("w"),
        b'U' => week_from(0),
        b'V' => php("W"),
        b'W' => week_from(1),
        b'm' => php("m"),
        b'C' => (t.year as f64 / 100.0).floor().to_string(),
        b'g' => {
            let year = php("o");
            year[year.len().saturating_sub(2)..].to_string()
        }
        b'G' => php("o"),
        b'y' => php("y"),
        b'Y' => php("Y"),
        b'H' => php("H"),
        b'k' => format!("{:>2}", t.hour),
        b'I' => php("h"),
        b'l' => format!("{:>2}", php("g")),
        b'M' => php("i"),
        b'p' => php("A"),
        b'P' => php("a"),
        b'r' => php("h:i:s A"),
        b'R' => php("H:i"),
        b'S' => php("s"),
        b'T' => php("H:i:s"),
        b'z' => php("O"),
        b'Z' => php("T"),
        b'D' => php("m/d/Y"),
        b'F' => php("Y-m-d"),
        b's' => php("U"),
        b'n' => "\n".to_string(),
        b't' => "\t".to_string(),
        other => {
            return Err(Error::exception(
                1679091475,
                format!("Format \"%{}\" is unknown in time format", other as char),
            ));
        }
    })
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

    #[test]
    fn formats_strftime() {
        assert_eq!(
            strftime("%d-%m-%Y %e %j %a %B %%d %_d %-m", 1346500800, "C").unwrap(),
            "01-09-2012  1 245 Sat September %d  1 9"
        );
    }
}
