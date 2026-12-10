//! `DateTimeImmutable::format()` and `date()` of PHP 8.2/8.3 for the time zones that need no
//! time zone database: "UTC" (`date_default_timezone_set('UTC')`) and fixed offsets ("+02:00",
//! what `new DateTimeImmutable('@…')` and `DateTimeZone('+02:00')` create).
//!
//! The calendar arithmetic is a copy of `typo3-frontend`'s `php::date`, to be consolidated.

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

/// A time zone without transitions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeZone {
    /// The identifier "UTC" (timelib zone type 3).
    Utc,
    /// A UTC offset in seconds (timelib zone type 1).
    Offset(i32),
}

impl TimeZone {
    /// Parses "UTC" or an offset like "+05:30", "-0315" or "+02".
    pub fn parse(name: &str) -> Option<Self> {
        if name == "UTC" {
            return Some(TimeZone::Utc);
        }
        let (sign, digits) = match name.as_bytes().first()? {
            b'+' => (1, &name[1..]),
            b'-' => (-1, &name[1..]),
            _ => return None,
        };
        let digits = digits.replace(':', "");
        if !digits.bytes().all(|c| c.is_ascii_digit()) || !(1..=4).contains(&digits.len()) {
            return None;
        }
        let (hours, minutes) = if digits.len() <= 2 {
            (digits.parse::<i32>().ok()?, 0)
        } else {
            let split = digits.len() - 2;
            (
                digits[..split].parse::<i32>().ok()?,
                digits[split..].parse::<i32>().ok()?,
            )
        };
        Some(TimeZone::Offset(sign * (hours * 3600 + minutes * 60)))
    }

    /// The offset to UTC in seconds.
    pub fn offset(self) -> i32 {
        match self {
            TimeZone::Utc => 0,
            TimeZone::Offset(offset) => offset,
        }
    }

    /// `DateTimeZone::getName()`, also what the "e" format character prints.
    pub fn name(self) -> String {
        match self {
            TimeZone::Utc => "UTC".to_string(),
            TimeZone::Offset(offset) => format_offset(offset, true),
        }
    }

    /// The abbreviation of the "T" format character.
    fn abbreviation(self) -> String {
        match self {
            TimeZone::Utc => "UTC".to_string(),
            TimeZone::Offset(offset) => format!("GMT{}", format_offset(offset, false)),
        }
    }
}

/// "+05:30" or "+0530"; seconds of the offset are not printed.
fn format_offset(offset: i32, colon: bool) -> String {
    let sign = if offset < 0 { '-' } else { '+' };
    let hours = (offset / 3600).abs();
    let minutes = (offset % 3600 / 60).abs();
    if colon {
        format!("{sign}{hours:02}:{minutes:02}")
    } else {
        format!("{sign}{hours:02}{minutes:02}")
    }
}

/// A `DateTimeImmutable` without microseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DateTime {
    pub timestamp: i64,
    pub timezone: TimeZone,
}

/// The broken-down local time.
struct Local {
    year: i64,
    month: i64,
    day: i64,
    hour: i64,
    minute: i64,
    second: i64,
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

fn is_leap(year: i64) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        2 if is_leap(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

impl Local {
    fn new(seconds: i64) -> Self {
        let (year, month, day) = civil_from_days(seconds.div_euclid(86_400));
        let rest = seconds.rem_euclid(86_400);
        Local {
            year,
            month,
            day,
            hour: rest / 3600,
            minute: rest % 3600 / 60,
            second: rest % 60,
        }
    }

    /// 0 = Sunday.
    fn day_of_week(&self) -> i64 {
        (days_from_civil(self.year, self.month, self.day) + 4).rem_euclid(7)
    }

    fn iso_day_of_week(&self) -> i64 {
        match self.day_of_week() {
            0 => 7,
            d => d,
        }
    }

    /// 0-based.
    fn day_of_year(&self) -> i64 {
        days_from_civil(self.year, self.month, self.day) - days_from_civil(self.year, 1, 1)
    }

    fn iso_week(&self) -> (i64, i64) {
        let weeks_in_year = |year: i64| {
            let jan1 = (days_from_civil(year, 1, 1) + 4).rem_euclid(7);
            if jan1 == 4 || (jan1 == 3 && is_leap(year)) {
                53
            } else {
                52
            }
        };
        let week = (self.day_of_year() + 1 - self.iso_day_of_week() + 10) / 7;
        if week < 1 {
            (weeks_in_year(self.year - 1), self.year - 1)
        } else if week > weeks_in_year(self.year) {
            (1, self.year + 1)
        } else {
            (week, self.year)
        }
    }
}

fn english_suffix(day: i64) -> &'static str {
    if (10..=19).contains(&day) {
        return "th";
    }
    match day % 10 {
        1 => "st",
        2 => "nd",
        3 => "rd",
        _ => "th",
    }
}

impl DateTime {
    pub fn new(timestamp: i64, timezone: TimeZone) -> Self {
        Self {
            timestamp,
            timezone,
        }
    }

    /// `DateTimeInterface::getOffset()`.
    pub fn offset(&self) -> i32 {
        self.timezone.offset()
    }

    /// `DateTimeInterface::format()`.
    pub fn format(&self, format: &[u8]) -> Vec<u8> {
        let offset = self.timezone.offset();
        let t = Local::new(self.timestamp + i64::from(offset));
        let hour12 = if t.hour % 12 != 0 { t.hour % 12 } else { 12 };
        let mut out: Vec<u8> = Vec::with_capacity(format.len() * 2);
        let mut i = 0;
        while i < format.len() {
            let piece = match format[i] {
                b'd' => format!("{:02}", t.day),
                b'D' => DAY_SHORT[t.day_of_week() as usize].to_string(),
                b'j' => t.day.to_string(),
                b'l' => DAY_FULL[t.day_of_week() as usize].to_string(),
                b'S' => english_suffix(t.day).to_string(),
                b'w' => t.day_of_week().to_string(),
                b'N' => t.iso_day_of_week().to_string(),
                b'z' => t.day_of_year().to_string(),
                b'W' => format!("{:02}", t.iso_week().0),
                b'o' => t.iso_week().1.to_string(),
                b'F' => MONTH_FULL[t.month as usize - 1].to_string(),
                b'm' => format!("{:02}", t.month),
                b'M' => MONTH_SHORT[t.month as usize - 1].to_string(),
                b'n' => t.month.to_string(),
                b't' => days_in_month(t.year, t.month).to_string(),
                b'L' => u8::from(is_leap(t.year)).to_string(),
                b'y' => format!("{:02}", t.year % 100),
                b'Y' => format!("{}{:04}", if t.year < 0 { "-" } else { "" }, t.year.abs()),
                b'x' => format!(
                    "{}{:04}",
                    if t.year < 0 {
                        "-"
                    } else if t.year >= 10000 {
                        "+"
                    } else {
                        ""
                    },
                    t.year.abs()
                ),
                b'X' => format!("{}{:04}", if t.year < 0 { "-" } else { "+" }, t.year.abs()),
                b'a' => if t.hour >= 12 { "pm" } else { "am" }.to_string(),
                b'A' => if t.hour >= 12 { "PM" } else { "AM" }.to_string(),
                b'B' => {
                    let mut beat = ((self.timestamp % 86_400) + 3600) * 10;
                    if beat < 0 {
                        beat += 864_000;
                    }
                    format!("{:03}", (beat / 864) % 1000)
                }
                b'g' => hour12.to_string(),
                b'G' => t.hour.to_string(),
                b'h' => format!("{hour12:02}"),
                b'H' => format!("{:02}", t.hour),
                b'i' => format!("{:02}", t.minute),
                b's' => format!("{:02}", t.second),
                b'u' => "000000".to_string(),
                b'v' => "000".to_string(),
                b'e' => self.timezone.name(),
                b'I' => "0".to_string(),
                b'O' => format_offset(offset, false),
                b'P' => format_offset(offset, true),
                b'p' if offset == 0 => "Z".to_string(),
                b'p' => format_offset(offset, true),
                b'T' => self.timezone.abbreviation(),
                b'Z' => offset.to_string(),
                b'c' => format!(
                    "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{}",
                    t.year,
                    t.month,
                    t.day,
                    t.hour,
                    t.minute,
                    t.second,
                    format_offset(offset, true)
                ),
                b'r' => format!(
                    "{}, {:02} {} {:04} {:02}:{:02}:{:02} {}",
                    DAY_SHORT[t.day_of_week() as usize],
                    t.day,
                    MONTH_SHORT[t.month as usize - 1],
                    t.year,
                    t.hour,
                    t.minute,
                    t.second,
                    format_offset(offset, false)
                ),
                b'U' => self.timestamp.to_string(),
                b'\\' => {
                    i += 1;
                    // A trailing backslash makes PHP copy the terminating NUL byte.
                    out.push(format.get(i).copied().unwrap_or(0));
                    i += 1;
                    continue;
                }
                other => {
                    out.push(other);
                    i += 1;
                    continue;
                }
            };
            out.extend_from_slice(piece.as_bytes());
            i += 1;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_like_php() {
        let format =
            b"d D j l N S w z W F m M n t L o X x Y y a A B g G h H i s u v e I O P p T Z c r U";
        let utc = DateTime::new(1_700_000_000, TimeZone::Utc);
        assert_eq!(
            String::from_utf8(utc.format(format)).unwrap(),
            "14 Tue 14 Tuesday 2 th 2 317 46 November 11 Nov 11 30 0 2023 +2023 2023 2023 23 pm PM 967 10 22 10 22 13 20 000000 000 UTC 0 +0000 +00:00 Z UTC 0 2023-11-14T22:13:20+00:00 Tue, 14 Nov 2023 22:13:20 +0000 1700000000"
        );
        let offset = DateTime::new(1_700_000_000, TimeZone::parse("+05:30").unwrap());
        assert_eq!(
            String::from_utf8(offset.format(format)).unwrap(),
            "15 Wed 15 Wednesday 3 th 3 318 46 November 11 Nov 11 30 0 2023 +2023 2023 2023 23 am AM 967 3 3 03 03 43 20 000000 000 +05:30 0 +0530 +05:30 +05:30 GMT+0530 19800 2023-11-15T03:43:20+05:30 Wed, 15 Nov 2023 03:43:20 +0530 1700000000"
        );
        let negative = DateTime::new(-86_400, TimeZone::parse("-03:15").unwrap());
        assert_eq!(
            String::from_utf8(negative.format(b"c T e Z")).unwrap(),
            "1969-12-30T20:45:00-03:15 GMT-0315 -03:15 -11700"
        );
    }
}
