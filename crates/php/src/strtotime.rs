//! The part of `strtotime()` TYPO3 and its data need: timestamps, dates as ISO 8601 and databases write
//! them, and simple relative formats. Others need timelib.

use crate::datetime::{DateTime, TimeZone, days_from_civil};

fn number(s: &str, digits: usize) -> Option<(i64, &str)> {
    if s.len() < digits || !s.as_bytes()[..digits].iter().all(u8::is_ascii_digit) {
        return None;
    }
    Some((s[..digits].parse().ok()?, &s[digits..]))
}

/// "YYYY-MM-DD[( |T)HH:MM[:SS]][zone]".
fn iso(text: &str, now: DateTime) -> Option<i64> {
    let (year, rest) = number(text, 4)?;
    let rest = rest.strip_prefix('-')?;
    let (month, rest) = number(rest, 2)?;
    let rest = rest.strip_prefix('-')?;
    let (day, mut rest) = number(rest, 2)?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let mut seconds = 0;
    if let Some(time) = rest.strip_prefix(['T', 't', ' ']) {
        let (hour, after) = number(time, 2)?;
        let after = after.strip_prefix(':')?;
        let (minute, after) = number(after, 2)?;
        let (second, after) = match after.strip_prefix(':') {
            Some(s) => number(s, 2)?,
            None => (0, after),
        };
        if hour > 23 || minute > 59 || second > 59 {
            return None;
        }
        seconds = hour * 3600 + minute * 60 + second;
        rest = after;
    }
    let local = days_from_civil(year, month, day) * 86400 + seconds;
    Some(match rest.trim_start() {
        "" => now.timezone.timestamp_of(local),
        "Z" | "z" => local,
        // timelib takes the first of two equal times when the text names the zone
        zone => TimeZone::parse(zone)?.resolve(local, Some(true)),
    })
}

/// "+1 day", "-2 hours", "3 weeks ago" relative to `base`, all on the clock of the zone: an hour later may
/// be two hours or none away.
fn relative(text: &str, base: DateTime) -> Option<i64> {
    let lower = text.to_ascii_lowercase();
    let mut words: Vec<&str> = lower.split_whitespace().collect();
    let ago = words.last() == Some(&"ago");
    if ago {
        words.pop();
    }
    let (amount, unit) = match words.as_slice() {
        [amount, unit] => (*amount, *unit),
        [joined] => {
            let split = joined.find(|c: char| c.is_ascii_alphabetic())?;
            (&joined[..split], &joined[split..])
        }
        _ => return None,
    };
    let sign = if amount.starts_with('-') { -1 } else { 1 };
    let digits = amount.trim_start_matches(['+', '-']);
    if digits.is_empty() || !digits.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let amount: i64 = digits.parse().ok()?;
    let delta = if ago { -sign * amount } else { sign * amount };
    let on_clock = |local| Some(base.timezone.timestamp_of(local));
    match unit.trim_end_matches('s') {
        "month" => on_clock(add_months(base.local(), delta)),
        "year" => on_clock(add_months(base.local(), delta * 12)),
        "sec" | "second" => on_clock(base.local() + delta),
        "min" | "minute" => on_clock(base.local() + delta * 60),
        "hour" => on_clock(base.local() + delta * 3600),
        "day" => on_clock(base.local() + delta * 86400),
        "week" => on_clock(base.local() + delta * 604800),
        _ => None,
    }
}

/// A day the month does not have is one of the next month, as in PHP.
fn add_months(local: i64, months: i64) -> i64 {
    let (days, time) = (local.div_euclid(86400), local.rem_euclid(86400));
    let date = DateTime::new(days * 86400, TimeZone::Utc);
    let part = |format: &[u8]| -> i64 {
        String::from_utf8_lossy(&date.format(format))
            .parse()
            .unwrap_or_default()
    };
    let month = part(b"Y") * 12 + part(b"n") - 1 + months;
    let first = days_from_civil(month.div_euclid(12), month.rem_euclid(12) + 1, 1);
    (first + part(b"j") - 1) * 86400 + time
}

/// `strtotime($text, $base)` in a time zone; `None` for formats that are not ported, not for wrong ones.
pub fn strtotime(text: &str, base: i64, timezone: TimeZone) -> Option<i64> {
    let trimmed = text.trim();
    if let Some(timestamp) = trimmed.strip_prefix('@') {
        let (sign, digits) = match timestamp.strip_prefix('-') {
            Some(digits) => (-1, digits),
            None => (1, timestamp.strip_prefix('+').unwrap_or(timestamp)),
        };
        if !digits.is_empty() && digits.bytes().all(|c| c.is_ascii_digit()) {
            return Some(sign * digits.parse::<i64>().ok()?);
        }
    }
    let now = DateTime::new(base, timezone);
    let midnight = now.local() - now.time_of_day();
    match trimmed.to_ascii_lowercase().as_str() {
        "now" | "" => Some(timezone.timestamp_of(now.local())),
        "today" | "midnight" => Some(timezone.timestamp_of(midnight)),
        "tomorrow" => Some(timezone.timestamp_of(midnight + 86400)),
        "yesterday" => Some(timezone.timestamp_of(midnight - 86400)),
        _ => iso(trimmed, now).or_else(|| relative(trimmed, now)),
    }
}
