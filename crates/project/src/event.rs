//! What a running project reports.

use serde::{Deserialize, Serialize};

/// What a running project does at the moment.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum State {
    Starting,
    /// The Rust code is compiled for the first time.
    Building,
    Running,
    /// There is no server until something is repaired.
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "event",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Event {
    State {
        state: State,
    },
    /// An answered request, without anything that can be secret.
    Request {
        method: String,
        path: String,
        status: u16,
        millis: u64,
        /// What is not ported, or the error.
        problem: Option<String>,
    },
    /// A file changed, which reloads the site or builds the Rust code.
    Changed {
        file: String,
        build: bool,
    },
    /// The crate Cargo compiles, with the number of the finished ones and of all.
    Compiling {
        name: String,
        done: u32,
        total: u32,
    },
    Built {
        millis: u64,
    },
    /// The output of the compiler.
    BuildFailed {
        output: String,
    },
    Reloaded {
        millis: u64,
    },
    /// The site does not boot, or the instance cannot be updated.
    Failed {
        message: String,
    },
    Note {
        text: String,
    },
}

/// An event with its time in seconds since 1970.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub time: i64,
    #[serde(flatten)]
    pub event: Event,
}

impl Record {
    pub fn now(event: Event) -> Self {
        let time = jiff::Timestamp::now().as_second();
        Self { time, event }
    }

    /// The time of day on this machine.
    pub fn clock(&self) -> String {
        local(self.time, "%H:%M:%S")
    }
}

/// A time on this machine, in the format of `strftime()`.
pub fn local(time: i64, format: &str) -> String {
    let time = jiff::Timestamp::from_second(time).unwrap_or_default();
    let time = time.to_zoned(jiff::tz::TimeZone::system());
    time.strftime(format).to_string()
}

impl Event {
    /// The event as text for logs and pipes, `None` if it only matters on a screen.
    pub fn text(&self) -> Option<String> {
        Some(match self {
            Event::Request {
                method,
                path,
                status,
                millis,
                problem,
            } => {
                let problem = problem.as_ref().map(|text| format!(": {text}"));
                let problem = problem.unwrap_or_default();
                format!("{method} {path} {status} {millis} ms{problem}")
            }
            Event::Changed { file, build: false } => format!("{file} changed"),
            Event::Changed { file, build: true } => format!("{file} changed, building ..."),
            Event::Built { millis } => format!("Built in {millis} ms"),
            Event::BuildFailed { output } => output.trim_end().to_string(),
            Event::Reloaded { millis } => format!("Reloaded in {millis} ms"),
            Event::Failed { message } => message.clone(),
            Event::Note { text } => text.clone(),
            Event::State { .. } | Event::Compiling { .. } => return None,
        })
    }
}
