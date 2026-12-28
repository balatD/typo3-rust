//! `CronCommand` and `NormalizeCommand`.

use typo3_extbase::Error;
use typo3_php::datetime::{DateTime, TimeZone};

use crate::exception;

type Result<T> = std::result::Result<T, Error>;

fn invalid<T>(code: i64, message: &str) -> Result<T> {
    exception("InvalidArgumentException", code, message)
}

/// `MathUtility::canBeInterpretedAsInteger()` of a text.
pub(crate) fn as_integer(text: &str) -> Option<i64> {
    let number: i64 = text.parse().ok()?;
    (number.to_string() == text).then_some(number)
}

/// `NormalizeCommand::normalize()`: five fields with lists of numbers or "*".
pub fn normalize(command: &str) -> Result<String> {
    let command = command.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B']);
    let command = match command {
        "@yearly" | "@annually" => "0 0 1 1 *",
        "@monthly" => "0 0 1 * *",
        "@weekly" => "0 0 * * 0",
        "@daily" | "@midnight" => "0 0 * * *",
        "@hourly" => "0 * * * *",
        command => command,
    };
    let fields: Vec<&str> = command.split(' ').collect();
    let [minute, hour, day, month, weekday] = fields[..] else {
        return invalid(
            1291227373,
            "Unable to split given cron command to five fields.",
        );
    };
    let fields = [
        integer_field(minute, 0, 59)?,
        integer_field(hour, 0, 23)?,
        integer_field(day, 1, 31)?,
        integer_field(&named_field(month, month_number)?, 1, 12)?,
        integer_field(&named_field(weekday, weekday_number)?, 1, 7)?,
    ];
    Ok(fields.join(" "))
}

/// `normalizeMonthAndWeekdayField()`: numbers instead of names.
fn named_field(expression: &str, number: fn(&str) -> Result<i64>) -> Result<String> {
    if expression == "*" {
        return Ok(expression.to_string());
    }
    let range = |range: &str| {
        let mut bounds = range.split('-');
        let (left, right) = (bounds.next(), bounds.next());
        let (left, right) = (left.unwrap_or(""), right.unwrap_or(""));
        Ok::<_, Error>(format!("{}-{}", number(left)?, number(right)?))
    };
    let mut fields = Vec::new();
    for element in expression.split(',') {
        fields.push(if let Some((left, right)) = element.split_once('/') {
            let left = match left {
                left if left.contains('-') => range(left)?,
                "*" => left.to_string(),
                left => number(left)?.to_string(),
            };
            let right = right.split('/').next().unwrap_or("");
            format!("{left}/{right}")
        } else if element.contains('-') {
            range(element)?
        } else {
            number(element)?.to_string()
        });
    }
    Ok(fields.join(","))
}

/// `normalizeIntegerField()`.
fn integer_field(expression: &str, lowest: i64, highest: i64) -> Result<String> {
    if expression == "*" {
        return Ok(expression.to_string());
    }
    let mut numbers = Vec::new();
    for element in expression.split(',') {
        if let Some((left, right)) = element.split_once('/') {
            let left = match left {
                "*" => (lowest..=highest).collect(),
                left => range(left)?,
            };
            let right = right.split('/').next().unwrap_or("");
            numbers.extend(every(&left, right)?);
        } else if element.contains('-') {
            numbers.extend(range(element)?);
        } else if let Some(number) = as_integer(element) {
            numbers.push(number);
        } else if element.len() == 2 && element.starts_with('0') {
            numbers.push(element[1..].parse().unwrap_or(0));
        } else {
            return invalid(1291429389, "Unable to normalize integer field.");
        }
    }
    numbers.sort_unstable();
    numbers.dedup();
    if numbers.first().is_some_and(|number| *number < lowest) {
        return invalid(
            1291470084,
            "Lowest element in list is smaller than allowed.",
        );
    }
    if numbers.last().is_some_and(|number| *number > highest) {
        return invalid(1291470170, "An element in the list is higher than allowed.");
    }
    let numbers: Vec<String> = numbers.iter().map(ToString::to_string).collect();
    Ok(numbers.join(","))
}

/// `convertRangeToListOfValues()`.
fn range(range: &str) -> Result<Vec<i64>> {
    if range.is_empty() {
        return invalid(
            1291234985,
            "Unable to convert range to list of values with empty string.",
        );
    }
    let mut bounds = Vec::new();
    for bound in range.split('-') {
        match as_integer(bound) {
            Some(bound) => bounds.push(bound),
            None => return invalid(1291237668, "Unable to convert value to integer."),
        }
    }
    match bounds[..] {
        [single] => Ok(vec![single]),
        [left, right] if left > right => invalid(
            1291237145,
            "Unable to convert range to list: Left integer must not be greater than right integer.",
        ),
        [left, right] => Ok((left..=right).collect()),
        _ => invalid(1291234986, "Unable to convert range to list of values."),
    }
}

/// `reduceListOfValuesByStepValue()`: every n-th number of the list.
fn every(numbers: &[i64], step: &str) -> Result<Vec<i64>> {
    if step.is_empty() {
        return invalid(
            1291414956,
            "Unable to convert step values: Right part of / is empty.",
        );
    }
    let Some(step) = as_integer(step) else {
        return invalid(
            1291414957,
            "Unable to convert step values: Right part must be a single integer.",
        );
    };
    let count = match usize::try_from(step) {
        Ok(step) if step > 0 => step,
        // A step that is never reached again
        _ => usize::MAX,
    };
    Ok(numbers.iter().copied().step_by(count).collect())
}

const MONTHS: [&str; 12] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];

/// `normalizeMonth()`: what `strtotime('2010-<month>-01')` takes.
fn month_number(month: &str) -> Result<i64> {
    let name = month.to_ascii_lowercase();
    let known = MONTHS
        .iter()
        .position(|known| *known == name || known[..3] == name);
    let known = known.or((name == "sept").then_some(8));
    let digits = name.bytes().take_while(u8::is_ascii_digit).count();
    if let Some(position) = known {
        return Ok(position as i64 + 1);
    }
    let number: Option<i64> = name[..digits].parse().ok();
    let number = number.filter(|number| digits <= 2 && (1..=12).contains(number));
    let rest = &name[digits..];
    if let (Some(number), "") = (number, rest) {
        return Ok(number);
    }
    // PHP reads the rest as a time zone, or three digits as the day of the year
    let is_zone = |rest: &str| rest.bytes().all(|c| c.is_ascii_lowercase());
    let begins = |known: &&str| name.starts_with(&known[..3]) && is_zone(&name[3..]);
    if number.is_some() && is_zone(rest)
        || digits == 3 && rest.is_empty()
        || MONTHS.iter().any(begins)
    {
        return Err(Error::unsupported(format!(
            "the month \"{month}\" in a cron expression"
        )));
    }
    invalid(1291083486, "Unable to convert given month name.")
}

/// `normalizeWeekday()`: a number, or a name `strtotime('next <weekday>')` takes.
fn weekday_number(weekday: &str) -> Result<i64> {
    if weekday == "0" {
        return Ok(7);
    }
    let start: String = weekday.chars().take_while(char::is_ascii_digit).collect();
    // PHP compares texts that are no numbers letter by letter, "3x" is between "1" and "7"
    let is_within = match weekday.parse::<f64>() {
        Ok(number) => (1.0..=7.0).contains(&number),
        Err(_) => ("1".."7").contains(&weekday),
    };
    if let (true, Ok(number @ 1..)) = (is_within, start.parse::<i64>()) {
        return Ok(number);
    }
    Ok(match weekday.to_ascii_lowercase().as_str() {
        "mon" | "monday" => 1,
        "tue" | "tues" | "tuesday" => 2,
        "wed" | "wednesday" => 3,
        "thu" | "thur" | "thurs" | "thursday" => 4,
        "fri" | "friday" => 5,
        "sat" | "saturday" => 6,
        "sun" | "sunday" => 7,
        _ => return invalid(1291163589, "Unable to convert given weekday name."),
    })
}

/// `mktime(0, 0, 0)` of the day of a timestamp.
fn midnight(zone: TimeZone, timestamp: i64) -> i64 {
    let date = DateTime::new(timestamp, zone);
    zone.timestamp_of(date.local() - date.time_of_day())
}

/// `CronCommand`: the next time an expression matches.
pub struct CronCommand {
    sections: [Vec<i64>; 5],
    is_any: [bool; 5],
    timestamp: i64,
}

impl CronCommand {
    /// Begins with the minute after the timestamp.
    pub fn new(command: &str, timestamp: i64) -> Result<Self> {
        let command = normalize(command)?;
        let fields: Vec<&str> = command.split(' ').collect();
        let numbers = |index: usize| -> Vec<i64> {
            let field = fields[index].split(',');
            field.filter_map(|number| number.parse().ok()).collect()
        };
        Ok(Self {
            sections: std::array::from_fn(numbers),
            is_any: std::array::from_fn(|index| fields[index] == "*"),
            timestamp: (timestamp + 60).div_euclid(60) * 60,
        })
    }

    fn matches(&self, section: usize, number: i64) -> bool {
        self.is_any[section] || self.sections[section].contains(&number)
    }

    /// `calculateNextValue()`.
    pub fn next(&self, zone: TimeZone) -> Result<i64> {
        let mut timestamp = self.timestamp;
        let mut count = 0;
        loop {
            count += 1;
            if count > 2880 {
                return exception(
                    "RuntimeException",
                    1291494126,
                    "Unable to determine next execution timestamp: Hour and minute combination is invalid.",
                );
            }
            let time = DateTime::new(timestamp, zone).time_of_day();
            if self.matches(0, time % 3600 / 60) && self.matches(1, time / 3600) {
                break;
            }
            timestamp += 60;
        }
        let mut count = 0;
        loop {
            count += 1;
            // Four years, for the 29th of February
            if count > 1464 {
                return exception(
                    "RuntimeException",
                    1291501280,
                    "Unable to determine next execution timestamp: Day of month, month and day of week combination is invalid.",
                );
            }
            if self.is_day(zone, timestamp) {
                return Ok(timestamp);
            }
            // The next day, also after one with 25 hours
            let midnight = midnight(zone, timestamp);
            timestamp += self::midnight(zone, midnight + 25 * 3600) - midnight;
        }
    }

    /// `dayMatchesCronCommand()`: with both a day of the month and of the week one of them is enough.
    fn is_day(&self, zone: TimeZone, timestamp: i64) -> bool {
        let date = DateTime::new(timestamp, zone).format(b"j n N");
        let date = String::from_utf8_lossy(&date).into_owned();
        let mut parts = date.split(' ').map(|part| part.parse().unwrap_or(0));
        let [day, month, weekday] = std::array::from_fn(|_| parts.next().unwrap_or(0));
        if !self.matches(3, month) {
            return false;
        }
        let day = self.matches(2, day);
        let weekday = self.matches(4, weekday);
        match (self.is_any[2], self.is_any[4]) {
            (true, true) => true,
            (any_day, any_weekday) => day && !any_day || weekday && !any_weekday,
        }
    }
}
