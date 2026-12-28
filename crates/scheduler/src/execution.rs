//! `Execution`: when a task runs.

use typo3_extbase::{Error, Result};
use typo3_php::datetime::{DateTime, TimeZone};
use typo3_php::{Array, Key, Value};

use crate::cron::CronCommand;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Execution {
    pub start: i64,
    pub end: i64,
    pub interval: i64,
    /// Whether the task may run several times at once.
    pub multiple: bool,
    pub cron: String,
    pub is_new_single: bool,
}

const DAY: i64 = 86400;

fn is_empty(text: &str) -> bool {
    text.is_empty() || text == "0"
}

impl Execution {
    /// `createFromDetails()`.
    pub fn from_details(details: &Array) -> Self {
        let value = |name: &str| details.get(&Key::from(name));
        let int = |name: &str| value(name).map_or(0, typo3_fluid_typo3::php::to_int);
        let is = |name: &str| value(name).is_some_and(Value::to_bool);
        let cron = value("cronCmd").filter(|value| !value.is_null());
        let cron = cron.and_then(|cron| typo3_fluid_typo3::php::value_to_string(cron).ok());
        Self {
            start: int("start"),
            end: int("end"),
            interval: int("interval"),
            multiple: is("multiple"),
            cron: cron.unwrap_or_default(),
            is_new_single: is("isNewSingleExecution"),
        }
    }

    /// `createSingleExecution()`.
    pub fn single(timestamp: i64) -> Self {
        Self {
            start: timestamp,
            is_new_single: true,
            ..Self::default()
        }
    }

    /// `createRecurringExecution()`: by an interval in seconds or, if there is one, by a cron expression.
    pub fn recurring(start: i64, interval: i64, end: i64, multiple: bool, cron: &str) -> Self {
        let has_cron = !is_empty(cron);
        Self {
            start,
            end,
            multiple,
            interval: if has_cron { 0 } else { interval },
            cron: if has_cron { cron.into() } else { String::new() },
            is_new_single: false,
        }
    }

    /// `toArray()`.
    pub fn to_array(&self) -> Array {
        let mut details = Array::new();
        details.insert("start", self.start);
        details.insert("end", self.end);
        details.insert("interval", self.interval);
        details.insert("multiple", self.multiple);
        details.insert("cronCmd", self.cron.as_str());
        details.insert("isNewSingleExecution", self.is_new_single);
        details
    }

    pub fn is_recurring(&self) -> bool {
        self.interval != 0 || !is_empty(&self.cron)
    }

    /// `getNextExecution()`: the time of the next run; the first call for a new single task is its start.
    pub fn next(&mut self, now: i64, zone: TimeZone) -> Result<i64> {
        if std::mem::take(&mut self.is_new_single) {
            return Ok(self.start);
        }
        let out_of_bounds = |code, message| Err(Error::new("OutOfBoundsException", code, message));
        if self.end != 0 && self.end < now {
            return out_of_bounds(1250715544, "Task is past end date.");
        }
        if self.start >= now {
            return Ok(self.start);
        }
        let next = if !is_empty(&self.cron) {
            CronCommand::new(&self.cron, now)?.next(zone)?
        } else if self.interval == 0 {
            self.start
        } else {
            self.next_interval(now, zone)
        };
        if self.end != 0 && next > self.end {
            return out_of_bounds(1250715528, "Next execution date is past end date.");
        }
        Ok(next)
    }

    /// `calculateNextIntervalExecution()`: intervals of whole days keep the time of the day.
    pub fn next_interval(&self, now: i64, zone: TimeZone) -> i64 {
        let (start, interval) = (self.start, self.interval);
        if interval % DAY != 0 {
            return now + interval - (now - start) % interval;
        }
        let days = interval / DAY;
        let steps = ((now - start) / interval - 1).max(0);
        let start = DateTime::new(start, zone);
        let mut next = start.with_local(start.local() + steps * days * DAY);
        while next.timestamp <= now {
            // A day on which the time does not exist changes it for the days after it, too
            next = next.with_local(next.local() + days * DAY);
        }
        next.timestamp
    }
}
