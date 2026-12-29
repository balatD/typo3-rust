//! `DateTimeImmutable::format()`, `date()` and `mktime()` of PHP 8.2/8.3 in "UTC", fixed offsets
//! ("+02:00", what `new DateTimeImmutable('@…')` creates) and the zones of the time zone database.
//!
//! The calendar arithmetic is a copy of `typo3-frontend`'s `php::date`, to be consolidated.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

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

/// A zone of the time zone database with its changes of the clock.
#[derive(Debug)]
pub struct NamedZone {
    name: String,
    zone: jiff::tz::TimeZone,
}

impl PartialEq for NamedZone {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
    }
}

impl Eq for NamedZone {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeZone {
    /// The identifier "UTC" (timelib zone type 3).
    Utc,
    /// A UTC offset in seconds (timelib zone type 1).
    Offset(i32),
    /// An identifier such as "Europe/Berlin" (timelib zone type 3).
    Named(&'static NamedZone),
}

thread_local! {
    static DEFAULT: Cell<TimeZone> = const { Cell::new(TimeZone::Utc) };
}

/// `date_default_timezone_get()`: the zone of the instance this thread serves.
pub fn default_timezone() -> TimeZone {
    DEFAULT.get()
}

/// `date_default_timezone_set()`.
pub fn set_default_timezone(timezone: TimeZone) {
    DEFAULT.set(timezone);
}

/// `Bootstrap::setDefaultTimezone()`: the zone `SYS.phpTimeZone` names, else UTC.
pub fn configured_timezone(name: &str) -> Option<TimeZone> {
    match name {
        "" | "0" => Some(TimeZone::Utc),
        name => TimeZone::parse(name),
    }
}

impl TimeZone {
    /// "UTC", an offset like "+05:30", "-0315" or "+02", or a name of the time zone database.
    pub fn parse(name: &str) -> Option<Self> {
        if name.eq_ignore_ascii_case("UTC") {
            return Some(TimeZone::Utc);
        }
        let (sign, digits) = match name.as_bytes().first()? {
            b'+' => (1, &name[1..]),
            b'-' => (-1, &name[1..]),
            _ => return Self::named(name),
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

    fn named(name: &str) -> Option<Self> {
        static ZONES: Mutex<BTreeMap<String, &'static NamedZone>> = Mutex::new(BTreeMap::new());
        let is_name = |c: u8| c.is_ascii_alphanumeric() || b"/_+-".contains(&c);
        if !name.bytes().all(is_name) {
            return None;
        }
        let mut zones = ZONES.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(zone) = zones.get(name) {
            return Some(TimeZone::Named(zone));
        }
        let zone = jiff::tz::TimeZone::get(name).ok()?;
        // There are a few hundred names, so the leaked ones stay few
        let named: &'static NamedZone = Box::leak(Box::new(NamedZone {
            name: zone.iana_name()?.to_string(),
            zone,
        }));
        zones.insert(name.to_string(), named);
        Some(TimeZone::Named(named))
    }

    fn info(zone: &NamedZone, timestamp: i64) -> jiff::tz::TimeZoneOffsetInfo<'_> {
        let timestamp = jiff::Timestamp::from_second(timestamp).unwrap_or(match timestamp < 0 {
            true => jiff::Timestamp::MIN,
            false => jiff::Timestamp::MAX,
        });
        zone.zone.to_offset_info(timestamp)
    }

    /// The offset to UTC in seconds at a time.
    pub fn offset_at(self, timestamp: i64) -> i32 {
        match self {
            TimeZone::Utc => 0,
            TimeZone::Offset(offset) => offset,
            TimeZone::Named(zone) => Self::info(zone, timestamp).offset().seconds(),
        }
    }

    /// `mktime()`: the timestamp of the time a clock of the zone shows, given in seconds from 1970-01-01
    /// 00:00:00. A time the change of the clock leaves out moves behind it. Of two equal ones it is the
    /// second east of UTC and the first west of it.
    pub fn timestamp_of(self, local: i64) -> i64 {
        self.resolve(local, None)
    }

    /// `mktime($hour, $minute, $second, $month, $day, $year)`: numbers beyond a unit count on in the next
    /// one, years up to 100 are those around 2000.
    pub fn mktime(self, [hour, minute, second, month, day, year]: [i64; 6]) -> i64 {
        let year = match year {
            0..70 => year + 2000,
            70..=100 => year + 1900,
            _ => year,
        };
        let year = year + (month - 1).div_euclid(12);
        let days = days_from_civil(year, (month - 1).rem_euclid(12) + 1, 1) + day - 1;
        self.timestamp_of(days * 86_400 + hour * 3600 + minute * 60 + second)
    }

    /// `timelib_get_time_zone_info()` for a local time, with whether the date is in summer time so far.
    pub(crate) fn resolve(self, local: i64, is_summer: Option<bool>) -> i64 {
        let TimeZone::Named(zone) = self else {
            return local - i64::from(self.offset_at(local));
        };
        let offset = |timestamp| i64::from(self.offset_at(timestamp));
        let current = offset(local);
        let after = offset(local - current);
        let (mut actual, mut transition) = (after, last_transition(zone, local - current));
        if let Some(is_summer) = is_summer
            && current == after
        {
            let is_current_summer = self.is_summer_time(local);
            if current >= 0 && is_summer && !is_current_summer {
                let earlier = offset(local - current - 7200);
                if earlier != after && transition.is_some_and(|time| local - earlier < time) {
                    actual = earlier;
                    transition = last_transition(zone, local - current - 7200);
                }
            } else if current <= 0 && is_current_summer && !is_summer {
                let later = offset(local - current + 7200);
                let time = last_transition(zone, local - current + 7200);
                if later != after && time.is_some_and(|time| local - later >= time) {
                    actual = later;
                    transition = time;
                }
            }
        }
        let timestamp = local - actual;
        let is_between =
            transition.is_some_and(|time| timestamp >= time + current - actual && timestamp < time);
        match current != actual && !is_between {
            true => timestamp,
            false => local - current,
        }
    }

    /// `DateTimeZone::getName()`, also what the "e" format character prints.
    pub fn name(self) -> String {
        match self {
            TimeZone::Utc => "UTC".to_string(),
            TimeZone::Offset(offset) => format_offset(offset, true),
            TimeZone::Named(zone) => zone.name.clone(),
        }
    }

    /// The `timezone_type` in the properties of a date.
    pub fn kind(self) -> i64 {
        match self {
            TimeZone::Offset(_) => 1,
            _ => 3,
        }
    }

    /// The "T" format character.
    fn abbreviation(self, timestamp: i64) -> String {
        match self {
            TimeZone::Utc => "UTC".to_string(),
            TimeZone::Offset(offset) => format!("GMT{}", format_offset(offset, false)),
            TimeZone::Named(zone) => Self::info(zone, timestamp).abbreviation().to_string(),
        }
    }

    /// The "I" format character.
    fn is_summer_time(self, timestamp: i64) -> bool {
        match self {
            TimeZone::Named(zone) => Self::info(zone, timestamp).dst().is_dst(),
            _ => false,
        }
    }
}

/// The last change of the clock at or before a time.
fn last_transition(zone: &NamedZone, timestamp: i64) -> Option<i64> {
    let after = jiff::Timestamp::from_second(timestamp + 1).ok()?;
    let transition = zone.zone.preceding(after).next()?;
    Some(transition.timestamp().as_second())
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

/// `date()`.
pub fn date(format: &str, timestamp: i64) -> String {
    let date = DateTime::new(timestamp, default_timezone()).format(format.as_bytes());
    String::from_utf8_lossy(&date).into_owned()
}

/// What the formatters of ages read of a `DateInterval`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Interval {
    pub years: i64,
    /// All days, not only those after the years
    pub days: i64,
    /// Only what is left without a whole day, which is all the formatters ask for
    pub hours: i64,
    pub minutes: i64,
    pub invert: bool,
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

pub(crate) fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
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
        self.timezone.offset_at(self.timestamp)
    }

    /// The date with this time on a clock of the zone, see [`TimeZone::timestamp_of`].
    pub fn from_local(local: i64, timezone: TimeZone) -> Self {
        Self::new(timezone.timestamp_of(local), timezone)
    }

    /// `setTime()` and `setDate()`: another time on a clock of the zone. Of two equal ones it is that in
    /// the summer or winter time the date is in now.
    pub fn with_local(&self, local: i64) -> Self {
        let is_summer = self.timezone.is_summer_time(self.timestamp);
        let timestamp = self.timezone.resolve(local, Some(is_summer));
        Self::new(timestamp, self.timezone)
    }

    /// The seconds from 1970-01-01 00:00:00 to the time a clock of the zone shows.
    pub fn local(&self) -> i64 {
        self.timestamp + i64::from(self.offset())
    }

    /// The time of the day on a clock of the zone in seconds.
    pub fn time_of_day(&self) -> i64 {
        self.local().rem_euclid(86_400)
    }

    /// `DateTimeInterface::format()`.
    pub fn format(&self, format: &[u8]) -> Vec<u8> {
        let offset = self.offset();
        let t = Local::new(self.local());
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
                b'I' => u8::from(self.timezone.is_summer_time(self.timestamp)).to_string(),
                b'O' => format_offset(offset, false),
                b'P' => format_offset(offset, true),
                b'p' if offset == 0 => "Z".to_string(),
                b'p' => format_offset(offset, true),
                b'T' => self.timezone.abbreviation(self.timestamp),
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

/// What `DateTime::createFromFormat()` collects; `None` is a field the text did not set.
#[derive(Default)]
struct Parsed {
    year: Option<i64>,
    month: Option<i64>,
    day: Option<i64>,
    hour: Option<i64>,
    minute: Option<i64>,
    second: Option<i64>,
    weekday: Option<i64>,
    timestamp: Option<i64>,
    timezone: Option<TimeZone>,
}

impl Parsed {
    /// `timelib_time_reset_unset_fields()`, the "|" of the format.
    fn reset_unset(&mut self) {
        self.year.get_or_insert(1970);
        self.month.get_or_insert(1);
        self.day.get_or_insert(1);
        for field in [&mut self.hour, &mut self.minute, &mut self.second] {
            field.get_or_insert(0);
        }
    }
}

/// Reads up to `max` digits; the first character has to be one.
fn digits<'a>(text: &mut &'a [u8], max: usize) -> Option<&'a [u8]> {
    let length = text
        .iter()
        .take(max)
        .take_while(|c| c.is_ascii_digit())
        .count();
    let (number, rest) = text.split_at(length);
    *text = rest;
    (length > 0).then_some(number)
}

fn number(digits: &[u8]) -> i64 {
    digits
        .iter()
        .fold(0, |number, digit| number * 10 + i64::from(digit - b'0'))
}

fn word<'a>(text: &mut &'a [u8], in_word: impl Fn(u8) -> bool) -> &'a [u8] {
    let length = text.iter().take_while(|&&c| in_word(c)).count();
    let (word, rest) = text.split_at(length);
    *text = rest;
    word
}

fn month_number(name: &[u8]) -> Option<i64> {
    const ROMAN: [&str; 12] = [
        "i", "ii", "iii", "iv", "v", "vi", "vii", "viii", "ix", "x", "xi", "xii",
    ];
    if name.eq_ignore_ascii_case(b"sept") {
        return Some(9);
    }
    [&MONTH_SHORT, &MONTH_FULL, &ROMAN]
        .iter()
        .find_map(|names| {
            names
                .iter()
                .position(|month| name.eq_ignore_ascii_case(month.as_bytes()))
        })
        .map(|month| month as i64 + 1)
}

fn weekday_number(name: &[u8]) -> Option<i64> {
    match name.to_ascii_lowercase().as_slice() {
        b"tues" => return Some(2),
        b"wednes" => return Some(3),
        b"thur" | b"thurs" => return Some(4),
        _ => {}
    }
    [&DAY_SHORT, &DAY_FULL]
        .iter()
        .find_map(|names| {
            names
                .iter()
                .position(|day| name.eq_ignore_ascii_case(day.as_bytes()))
        })
        .map(|day| day as i64)
}

/// The zone of a text; `Err` for abbreviations and names, which need the time zone database.
fn parse_zone(text: &mut &[u8]) -> Result<Option<TimeZone>, String> {
    let start = text.iter().take_while(|c| b" \t(".contains(c)).count();
    *text = &text[start..];
    if text.len() > 3 && text[..3].eq_ignore_ascii_case(b"gmt") && b"+-".contains(&text[3]) {
        *text = &text[3..];
    }
    let zone = match text.first() {
        Some(sign @ (b'+' | b'-')) => {
            let sign = if *sign == b'-' { -1 } else { 1 };
            *text = &text[1..];
            let offset = word(text, |c| c.is_ascii_digit() || c == b':');
            let parts: Vec<&[u8]> = match offset.split(|&c| c == b':').collect::<Vec<_>>()[..] {
                [hour] => match hour.len() {
                    1 | 2 => vec![hour],
                    3 | 4 => vec![&hour[..hour.len() - 2], &hour[hour.len() - 2..]],
                    6 => vec![&hour[..2], &hour[2..4], &hour[4..]],
                    _ => return Ok(None),
                },
                [hour, minute] if matches!(hour.len(), 1 | 2) && minute.len() == 2 => {
                    vec![hour, minute]
                }
                [hour, minute, second]
                    if hour.len() == 2 && minute.len() == 2 && second.len() == 2 =>
                {
                    vec![hour, minute, second]
                }
                _ => return Ok(None),
            };
            let seconds = parts
                .iter()
                .zip([3600, 60, 1])
                .map(|(part, unit)| number(part) as i32 * unit)
                .sum::<i32>();
            if seconds > 99 * 3600 + 59 * 60 {
                return Ok(None);
            }
            Some(TimeZone::Offset(sign * seconds))
        }
        Some(c) if c.is_ascii_alphabetic() => {
            let name = word(text, |c| !b" )\0".contains(&c));
            if name.contains(&b'/') {
                let name = String::from_utf8_lossy(name);
                return Ok(TimeZone::parse(&name));
            }
            if name != b"UTC" {
                return Err(format!("time zone {}", String::from_utf8_lossy(name)));
            }
            Some(TimeZone::Utc)
        }
        _ => None,
    };
    while text.first() == Some(&b')') {
        *text = &text[1..];
    }
    Ok(zone)
}

impl DateTime {
    /// `DateTime::createFromFormat($format, $text, $timezone)` at the time `now`: `Ok(None)` where
    /// PHP returns false, `Err` with what is not ported (named time zones, microseconds, days of
    /// the year).
    pub fn create_from_format(
        format: &[u8],
        text: &[u8],
        timezone: TimeZone,
        now: i64,
    ) -> Result<Option<Self>, String> {
        let mut parsed = Parsed::default();
        let mut format = format;
        let mut text = text;
        let mut allow_extra = false;
        while let (Some(&code), false) = (format.first(), text.is_empty()) {
            format = &format[1..];
            let field = match code {
                b'd' | b'j' => &mut parsed.day,
                b'm' | b'n' => &mut parsed.month,
                b'g' | b'h' | b'G' | b'H' => &mut parsed.hour,
                b'i' => &mut parsed.minute,
                b's' => &mut parsed.second,
                b'y' | b'Y' => &mut parsed.year,
                b'D' | b'l' => {
                    let name = word(&mut text, |c| !b"\0 ,\t;:/.-()".contains(&c));
                    let Some(weekday) = weekday_number(name) else {
                        // Relative units like "sec" or "week" would match, too.
                        return Err(format!(
                            "the day name \"{}\"",
                            String::from_utf8_lossy(name)
                        ));
                    };
                    parsed.weekday = Some(weekday);
                    continue;
                }
                b'M' | b'F' => {
                    let Some(month) = month_number(word(&mut text, |c| c.is_ascii_alphabetic()))
                    else {
                        return Ok(None);
                    };
                    parsed.month = Some(month);
                    continue;
                }
                b'S' => {
                    let suffix = text.get(..2).unwrap_or_default().to_ascii_lowercase();
                    if [b"nd", b"rd", b"st", b"th"].iter().any(|s| suffix == s[..]) {
                        text = &text[2..];
                    }
                    continue;
                }
                b'a' | b'A' => {
                    let Some(hour) = parsed.hour else {
                        return Ok(None);
                    };
                    let meridian = text[0].to_ascii_lowercase();
                    let dots = text.get(1) == Some(&b'.');
                    let m = usize::from(dots) + 1;
                    if !b"ap".contains(&meridian)
                        || !text.get(m).is_some_and(|c| c.eq_ignore_ascii_case(&b'm'))
                        || (dots && text.get(m + 1) != Some(&b'.'))
                    {
                        return Ok(None);
                    }
                    text = &text[m + 1 + usize::from(dots)..];
                    parsed.hour = Some(match (meridian, hour) {
                        (b'a', 12) => 0,
                        (b'p', 12) => 12,
                        (b'p', hour) => hour + 12,
                        (_, hour) => hour,
                    });
                    continue;
                }
                b'U' => {
                    let negative = text[0] == b'-';
                    let mut rest = &text[usize::from(b"+-".contains(&text[0]))..];
                    let Some(seconds) = digits(&mut rest, 24) else {
                        return Ok(None);
                    };
                    if seconds.len() > 15 {
                        return Err("timestamps with more than 15 digits".into());
                    }
                    text = rest;
                    let seconds = number(seconds);
                    parsed.timestamp = Some(if negative { -seconds } else { seconds });
                    continue;
                }
                b'e' | b'T' | b'O' | b'P' | b'p' => {
                    let Some(zone) = parse_zone(&mut text)? else {
                        return Ok(None);
                    };
                    parsed.timezone = Some(zone);
                    continue;
                }
                b'u' | b'v' => {
                    let Some(fraction) = digits(&mut text, if code == b'u' { 6 } else { 3 }) else {
                        return Ok(None);
                    };
                    if number(fraction) != 0 {
                        return Err("microseconds".into());
                    }
                    parsed.second.get_or_insert(0);
                    continue;
                }
                b'z' | b'x' | b'X' => {
                    return Err(format!("the date format \"{}\"", char::from(code)));
                }
                b' ' => {
                    word(&mut text, |c| c == b' ' || c == b'\t');
                    continue;
                }
                b'?' => {
                    text = &text[1..];
                    continue;
                }
                b'*' => {
                    word(&mut text, |c| !b" ,;:/.-()0123456789".contains(&c));
                    continue;
                }
                b'#' => {
                    if !b";:/.,-()".contains(&text[0]) {
                        return Ok(None);
                    }
                    text = &text[1..];
                    continue;
                }
                b'!' => {
                    parsed = Parsed::default();
                    parsed.reset_unset();
                    continue;
                }
                b'|' => {
                    parsed.reset_unset();
                    continue;
                }
                b'+' => {
                    allow_extra = true;
                    continue;
                }
                _ => {
                    let mut literal = code;
                    if code == b'\\' {
                        let Some(&escaped) = format.first() else {
                            return Ok(None);
                        };
                        format = &format[1..];
                        literal = escaped;
                    }
                    if text[0] != literal {
                        return Ok(None);
                    }
                    text = &text[1..];
                    continue;
                }
            };
            let Some(digits) = digits(&mut text, if code == b'Y' { 4 } else { 2 }) else {
                return Ok(None);
            };
            let value = number(digits);
            *field = Some(match code {
                b'i' | b's' if digits.len() != 2 => return Ok(None),
                b'g' | b'h' if !(1..=12).contains(&value) => return Ok(None),
                b'y' if value < 70 => value + 2000,
                b'y' => value + 1900,
                _ => value,
            });
        }
        if !text.is_empty() && !allow_extra {
            return Ok(None);
        }
        for code in format {
            match code {
                b'!' => {
                    parsed = Parsed::default();
                    parsed.reset_unset();
                }
                b'|' => parsed.reset_unset(),
                b'+' | b'*' | b' ' => {}
                _ => return Ok(None),
            }
        }
        if let Some(timestamp) = parsed.timestamp {
            let others = [
                parsed.year,
                parsed.month,
                parsed.day,
                parsed.hour,
                parsed.minute,
                parsed.second,
                parsed.weekday,
            ];
            if others.iter().any(Option::is_some) || parsed.timezone.is_some() {
                return Err("timestamps with further date parts".into());
            }
            return Ok(Some(DateTime::new(timestamp, TimeZone::Offset(0))));
        }
        let timezone = parsed.timezone.unwrap_or(timezone);
        let now = DateTime::new(now, timezone);
        let current = Local::new(now.local());
        let time = [parsed.hour, parsed.minute, parsed.second];
        let [hour, minute, second] = if time.iter().any(Option::is_some) {
            time.map(Option::unwrap_or_default)
        } else {
            [current.hour, current.minute, current.second]
        };
        let year = parsed.year.unwrap_or(current.year);
        let month = parsed.month.unwrap_or(current.month) - 1;
        let first = days_from_civil(year + month.div_euclid(12), month.rem_euclid(12) + 1, 1);
        let local = (first + parsed.day.unwrap_or(current.day) - 1) * 86_400
            + hour * 3600
            + minute * 60
            + second;
        let mut days = 0;
        if let Some(weekday) = parsed.weekday {
            days = (weekday - Local::new(local).day_of_week()).rem_euclid(7);
        }
        Ok(Some(DateTime::from_local(local + days * 86_400, timezone)))
    }

    /// `DateTime::setTime($hour, $minute, $second)`.
    pub fn with_time(&self, hour: i64, minute: i64, second: i64) -> Self {
        let midnight = self.local() - self.time_of_day();
        let local = midnight + hour * 3600 + minute * 60 + second;
        self.with_local(local)
    }

    /// `DateTimeInterface::diff()`.
    pub fn diff(&self, other: &DateTime) -> Interval {
        let invert = other.timestamp < self.timestamp;
        let (from, to) = if invert { (other, self) } else { (self, other) };
        let (a, b) = (Local::new(from.local()), Local::new(to.local()));
        let parts = |t: &Local| (t.month, t.day, t.hour, t.minute, t.second);
        let is_before = parts(&b) < parts(&a);
        let days = (to.local() - from.local()).max(0) / 86_400;
        let on_clock = to.local() - from.local();
        let changes = from.timezone.is_summer_time(from.timestamp)
            != to.timezone.is_summer_time(to.timestamp);
        let correction = i64::from(from.offset() - to.offset());
        // Within a day the time that has passed counts, unless both are summer or winter time. PHP does
        // not carry over the minutes of a change by half an hour ("23 hours, 60 minutes")
        let (hours, minutes) = match (days, changes) {
            (0, false) => (on_clock / 3600, on_clock % 3600 / 60),
            (0, true) if correction % 3600 > 0 && on_clock >= 0 => {
                (on_clock / 3600, (on_clock % 3600 + correction) / 60)
            }
            (0, true) => {
                let passed = to.timestamp - from.timestamp;
                (passed / 3600, passed % 3600 / 60)
            }
            _ => (0, 0),
        };
        Interval {
            years: (b.year - a.year - i64::from(is_before)).max(0),
            days,
            hours,
            minutes,
            invert,
        }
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
