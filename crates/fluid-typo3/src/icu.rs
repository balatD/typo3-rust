//! `DateFormatter::format()` and `DateFormatter::strftime()`: dates in the languages of TYPO3 as ICU writes them,
//! with data that `oracle/DatePatternOracleTest.php` reads from ICU 78 (Unicode CLDR, see `icu_dates.LICENSE`).

use std::collections::HashMap;
use std::sync::LazyLock;

use typo3_php::datetime::{DateTime, TimeZone};

use crate::{Exception, Result, unsupported};

/// Values by the lowercase locale and their name. A locale has those of its parents, too.
static DATA: LazyLock<HashMap<(String, &str), &str>> = LazyLock::new(|| {
    include_str!("icu_dates.tsv")
        .lines()
        .filter_map(|line| {
            let (locale, value) = line.split_once('\t')?;
            let (name, value) = value.split_once('\t')?;
            Some(((locale.to_ascii_lowercase(), name), value))
        })
        .collect()
});

/// ICU changes to the Julian calendar before 1582-10-15.
const GREGORIAN_CHANGE: i64 = -12_219_292_800;

fn value(locale: &str, name: &str) -> Option<&'static str> {
    let locale = locale.replace('-', "_").to_ascii_lowercase();
    let mut key = (locale.split('.').next()?.to_string(), name);
    loop {
        if let Some(value) = DATA.get(&key) {
            return Some(value);
        }
        let parent = key.0.rfind('_')?;
        key.0.truncate(parent);
    }
}

fn entry(locale: &str, name: &str, index: i64) -> Option<&'static str> {
    value(locale, name)?.split('|').nth(index as usize)
}

/// `DateFormatter::format()`: a name such as "LONGDATE", the number of a style or a pattern.
pub fn format(format: &str, date: DateTime, locale: &str) -> Result<String> {
    let error = || unsupported(format!("the ICU date format \"{format}\" in {locale}"));
    if date.timestamp < GREGORIAN_CHANGE {
        return Err(error());
    }
    let locale = if locale == "C" { "en-US" } else { locale };
    let name = match format {
        "0" => "full".to_string(),
        "1" => "long".to_string(),
        "2" => "medium".to_string(),
        "3" => "short".to_string(),
        _ => format.to_ascii_lowercase(),
    };
    let pattern = match name.as_str() {
        "full" | "fulldate" | "fulltime" | "long" | "longdate" | "longtime" | "medium"
        | "mediumdate" | "mediumtime" | "short" | "shortdate" | "shorttime" => {
            value(locale, &name).filter(|pattern| !pattern.is_empty())
        }
        _ if format.parse::<i64>().is_ok() => None,
        _ => Some(format),
    };
    pattern
        .and_then(|pattern| format_pattern(pattern, date, locale))
        .ok_or_else(error)
}

/// A pattern of `IntlDateFormatter`; `None` with fields or locales there is no data for.
fn format_pattern(pattern: &str, date: DateTime, locale: &str) -> Option<String> {
    let mut out = String::new();
    let mut quoted = false;
    let mut rest = pattern;
    while let Some(letter) = rest.chars().next() {
        let length = rest.chars().take_while(|c| *c == letter).count();
        if letter == '\'' {
            // Two quotes are one quote, inside of a quoted text as well
            if length > 1 {
                out.push(letter);
                rest = &rest[2..];
            } else {
                quoted = !quoted;
                rest = &rest[1..];
            }
        } else if quoted || !letter.is_ascii_alphabetic() {
            out.push(letter);
            rest = &rest[letter.len_utf8()..];
        } else {
            out.push_str(&field(letter, length, date, locale)?);
            rest = &rest[length..];
        }
    }
    Some(out)
}

fn field(letter: char, length: usize, date: DateTime, locale: &str) -> Option<String> {
    let php = |format: &str| String::from_utf8(date.format(format.as_bytes())).ok();
    let number = |format: &str| php(format)?.parse::<i64>().ok();
    let digits = |number: i64| -> Option<String> {
        if value(locale, "digits").is_none() {
            // Languages with nothing but the pattern of short dates have one if their digits are Latin
            value(locale, "shortdate").filter(|pattern| !pattern.is_empty())?;
            return Some(format!("{number:0length$}"));
        }
        format!("{number:0length$}")
            .bytes()
            .map(|digit| entry(locale, "digits", i64::from(digit.wrapping_sub(b'0'))))
            .collect()
    };
    let name = |name: &str, index: i64| entry(locale, name, index).map(str::to_string);
    let weekday = number("w")?;
    let first_weekday = || entry(locale, "week", 0)?.parse::<i64>().ok();
    let year = |year: i64| match length {
        2 => digits(year.rem_euclid(100)),
        _ => digits(year),
    };
    let hour = number("G")?;
    match (letter, length) {
        ('G', 1..=3) => name("G", 0),
        ('G', 4 | 5) => name(&"G".repeat(length), 0),
        ('y' | 'u', _) if letter == 'y' || length != 2 => year(number("Y")?),
        ('Y', _) => year(week_of_year(locale, date)?.0),
        ('w', 1 | 2) => digits(week_of_year(locale, date)?.1),
        ('Q' | 'q', 1 | 2) => digits((number("n")? - 1) / 3 + 1),
        ('M' | 'L', 1 | 2) => digits(number("n")?),
        ('M' | 'L', 3..=5) => name(&letter.to_string().repeat(length), number("n")? - 1),
        ('d', 1 | 2) => digits(number("j")?),
        ('D', 1..=3) => digits(number("z")? + 1),
        ('E', 1..=3) => name("EEE", weekday),
        ('E' | 'c', 4..=6) | ('c', 3) => name(&letter.to_string().repeat(length), weekday),
        ('e', 1 | 2) | ('c', 1) => digits((weekday + 1 - first_weekday()?).rem_euclid(7) + 1),
        ('e', 3..=6) => name(&"E".repeat(length), weekday),
        ('a', 1..=3) => name("a", hour / 12),
        ('a', 4 | 5) => name(&"a".repeat(length), hour / 12),
        ('B', 1..=3) => name("B", hour),
        ('H', 1 | 2) => digits(hour),
        ('h', 1 | 2) => digits(number("g")?),
        ('K', 1 | 2) => digits(hour % 12),
        ('k', 1 | 2) => digits(if hour == 0 { 24 } else { hour }),
        ('m', 1 | 2) => digits(number("i")?),
        ('s', 1 | 2) => digits(number("s")?),
        ('z', 1..=3) => zone_name("z", date, locale),
        ('z', 4) => zone_name("zzzz", date, locale),
        ('Z', 1..=3) | ('x', 2 | 4) => php("O"),
        ('x', 3 | 5) => php("P"),
        ('Z' | 'X', 5) | ('X', 3) => php("p").map(|offset| offset.replace("+00:00", "Z")),
        ('X', 1 | 2 | 4) if date.offset() == 0 => Some("Z".into()),
        ('X', 2 | 4) => php("O"),
        ('X' | 'x', 1) => php("O").map(|offset| match offset.strip_suffix("00") {
            Some(hours) => hours.to_string(),
            None => offset,
        }),
        _ => None,
    }
}

/// The year the week belongs to and its number, `Calendar::computeWeekFields()`.
fn week_of_year(locale: &str, date: DateTime) -> Option<(i64, i64)> {
    let number = |format: &str| {
        String::from_utf8(date.format(format.as_bytes()))
            .ok()?
            .parse::<i64>()
            .ok()
    };
    let first: i64 = entry(locale, "week", 0)?.parse().ok()?;
    let minimal_days: i64 = entry(locale, "week", 1)?.parse().ok()?;
    let year = number("Y")?;
    let day = number("z")? + 1;
    let weekday = number("w")? + 1;
    let days = |year: i64| 365 + i64::from(year % 4 == 0 && (year % 100 != 0 || year % 400 == 0));
    let week = |day: i64| {
        let start = (weekday - first - day + 1).rem_euclid(7);
        (day + start - 1) / 7 + i64::from(7 - start >= minimal_days)
    };
    let relative = (weekday - first).rem_euclid(7);
    let number = week(day);
    if number == 0 {
        return Some((year - 1, week(day + days(year - 1))));
    }
    let last = days(year);
    if day >= last - 5 {
        let last_relative = (relative + last - day).rem_euclid(7);
        if 6 - last_relative >= minimal_days && day + 7 - relative > last {
            return Some((year + 1, 1));
        }
    }
    Some((year, number))
}

fn zone_name(style: &str, date: DateTime, locale: &str) -> Option<String> {
    let (like, since) = DATA
        .get(&("zone".to_string(), date.timezone.name().as_str()))?
        .split_once('|')?;
    if since != "0" && date.timestamp < since.parse().ok()? {
        return None;
    }
    let winter = match like {
        "Europe/Berlin" => 3600,
        "Europe/Athens" => 7200,
        _ => 0,
    };
    let index = i64::from(date.offset() != winter);
    entry(locale, &format!("{like} {style}"), index).map(str::to_string)
}

/// `DateFormatter::strftime()`; `locale` is never empty.
pub fn strftime(format: &str, date: DateTime, locale: &str) -> Result<String> {
    let end = locale
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
        .unwrap_or(locale.len());
    let locale = match &locale[..end] {
        "C" | "POSIX" => "en-US",
        locale => locale,
    };
    let mut out = String::with_capacity(format.len() * 2);
    let bytes = format.as_bytes();
    let (mut last, mut index) = (0, 0);
    while index < bytes.len() {
        let start = index;
        index += 1;
        if bytes[start] != b'%' || (start > 0 && bytes[start - 1] == b'%') {
            continue;
        }
        let prefix = bytes.get(index).filter(|c| b"_#-".contains(c));
        let position = index + usize::from(prefix.is_some());
        let Some(&letter) = bytes.get(position).filter(|c| c.is_ascii_alphabetic()) else {
            continue;
        };
        out.push_str(&format[last..start]);
        let result = strftime_field(letter, date, locale)?;
        let is_whitespace = prefix.is_some() && matches!(letter, b'n' | b't');
        let zeros = result.len() - result.trim_start_matches('0').len();
        let zeros = zeros.min(result.len().saturating_sub(1));
        match prefix {
            Some(b'_') if !is_whitespace => {
                out.push_str(&" ".repeat(zeros));
                out.push_str(&result[zeros..]);
            }
            Some(_) => out.push_str(&result[zeros..]),
            None => out.push_str(&result),
        }
        index = position + 1;
        last = index;
    }
    out.push_str(&format[last..]);
    Ok(out.replace("%%", "%"))
}

fn strftime_field(letter: u8, date: DateTime, locale: &str) -> Result<String> {
    let php = |format: &str| String::from_utf8_lossy(&date.format(format.as_bytes())).into_owned();
    let number = |format: &str| php(format).parse::<i64>().unwrap_or(0);
    let icu = |name: &str| {
        let pattern = match name {
            "longshort" | "shortdate" | "mediumtime" => value(locale, name).unwrap_or_default(),
            name => name,
        };
        format_pattern(pattern, date, locale)
            .filter(|text| !text.is_empty())
            .ok_or_else(|| {
                unsupported(format!(
                    "strftime %{} for the locale {locale}",
                    letter as char
                ))
            })
    };
    let week_from = |first_weekday: i64| {
        let day = number("z");
        let first_of_year = (number("w") - day).rem_euclid(7);
        let first = (first_weekday - first_of_year).rem_euclid(7);
        format!("{:02}", (day - first + 7) / 7)
    };
    Ok(match letter {
        b'a' => icu("EEE")?,
        b'A' => icu("EEEE")?,
        b'b' | b'h' => icu("MMM")?,
        b'B' => icu("MMMM")?,
        b'c' => icu("longshort")?,
        b'x' => icu("shortdate")?,
        b'X' => icu("mediumtime")?,
        b'd' => php("d"),
        b'e' => format!("{:>2}", php("j")),
        b'j' => format!("{:03}", number("z") + 1),
        b'u' => php("N"),
        b'w' => php("w"),
        b'U' => week_from(0),
        b'V' => php("W"),
        b'W' => week_from(1),
        b'm' => php("m"),
        b'C' => number("Y").div_euclid(100).to_string(),
        b'g' => {
            let year = php("o");
            year[year.len().saturating_sub(2)..].to_string()
        }
        b'G' => php("o"),
        b'y' => php("y"),
        b'Y' => php("Y"),
        b'H' => php("H"),
        b'k' => format!("{:>2}", php("G")),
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
            return Err(Exception::new(
                "InvalidArgumentException",
                format!("Format \"%{}\" is unknown in time format", other as char),
                1679091475,
            ));
        }
    })
}

/// The time a date object shows, with its zone.
pub(crate) fn date_of(object: &dyn typo3_php::Object) -> Result<DateTime> {
    let format = |format: &str| {
        let value = object.call_method("format", vec![typo3_php::Value::from(format)])?;
        crate::php::value_to_string(&value)
    };
    let timestamp = format("U")?.parse().unwrap_or(0);
    let zone = format("e")?;
    let zone =
        TimeZone::parse(&zone).ok_or_else(|| unsupported(format!("the time zone {zone}")))?;
    Ok(DateTime::new(timestamp, zone))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Recorded by `oracle/DatePatternOracleTest.php`.
    #[test]
    fn formats_dates_like_icu() {
        let recorded: Vec<(String, String, i64, String, String)> =
            serde_json::from_str(include_str!("../tests/fixtures/icu-dates.json")).unwrap();
        assert!(recorded.len() > 10_000);
        let mut failures = Vec::new();
        for (locale, zone, timestamp, pattern, expected) in &recorded {
            let date = DateTime::new(*timestamp, TimeZone::parse(zone).unwrap());
            let actual = match pattern.contains('%') {
                true => strftime(pattern, date, locale),
                false => format(pattern, date, locale),
            };
            match actual {
                Ok(actual) if actual == *expected => {}
                Ok(actual) => failures.push(format!(
                    "{locale} {pattern} {timestamp} {zone}: {actual} / {expected}"
                )),
                Err(error) => {
                    let digits = expected.bytes().any(|byte| byte.is_ascii_digit());
                    // Roman months and eras
                    let known = ["haw", "haw-US", "shn-TH"].contains(&locale.as_str());
                    if pattern != "shortdate" || digits && !known {
                        failures.push(format!("{locale} {zone}: {} / {expected}", error.message));
                    }
                }
            }
        }
        let count = failures.len();
        failures.truncate(40);
        assert_eq!(count, 0, "{}", failures.join("\n"));
    }

    #[test]
    fn what_there_is_no_data_for_is_an_error() {
        let date = |timestamp, zone| DateTime::new(timestamp, TimeZone::parse(zone).unwrap());
        let now = date(1_733_300_000, "UTC");
        for (pattern, date, locale) in [
            ("QQQQ", now, "de"),
            ("d. MMMM", now, "ta-IN"),
            ("full", now, "xx"),
            ("full", date(1_733_300_000, "America/New_York"), "en-US"),
            ("full", date(0, "Europe/Vilnius"), "en-US"),
            ("y", date(-12_300_000_000, "UTC"), "de"),
            ("7", now, "de"),
            ("d", now, ""),
        ] {
            assert!(format(pattern, date, locale).is_err(), "{pattern} {locale}");
        }
        assert!(strftime("%A", now, "ta").is_err());
    }

    #[test]
    fn formats_strftime() {
        let date = DateTime::new(1_346_500_800, TimeZone::Utc);
        let text = "%d-%m-%Y %e %j %a %B %%d %_d %-m ä %";
        let expected = "01-09-2012  1 245 Sat September %d  1 9 ä %";
        assert_eq!(strftime(text, date, "C").unwrap(), expected);
        assert!(strftime("%q", date, "de").is_err());
    }
}
