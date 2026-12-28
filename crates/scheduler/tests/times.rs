//! Compares cron expressions and the times of tasks with EXT:scheduler, recorded by
//! `Build/Scripts/rustOracle.sh scheduler`.

use serde_json::{Value as Json, json};
use typo3_extbase::{Error, Result};
use typo3_php::Array;
use typo3_php::datetime::TimeZone;
use typo3_scheduler::cron::{CronCommand, normalize};
use typo3_scheduler::execution::Execution;

fn oracle(name: &str) -> Vec<Json> {
    let recording: Json = serde_json::from_str(include_str!("fixtures/oracle.json")).unwrap();
    recording[name].as_array().unwrap().clone()
}

fn result<T: Into<Json>>(result: Result<T>) -> Json {
    match result {
        Ok(value) => json!({"result": value.into()}),
        Err(Error::Exception(exception)) => json!({
            "exception": exception.class,
            "code": exception.code,
            "message": exception.message,
        }),
        Err(error) => panic!("{error}"),
    }
}

fn details(details: &Json) -> Array {
    let mut array = Array::new();
    for (name, value) in details.as_object().unwrap() {
        let value = match value {
            Json::Null => typo3_php::Value::Null,
            Json::Bool(value) => (*value).into(),
            Json::Number(value) => value.as_i64().unwrap().into(),
            value => value.as_str().unwrap().into(),
        };
        array.insert(name.as_str(), value);
    }
    array
}

/// All cases that differ.
fn compare(cases: impl Iterator<Item = (String, Json, Json)>) {
    let (mut count, mut differences) = (0, Vec::new());
    for (case, expected, actual) in cases {
        count += 1;
        if actual != expected {
            differences.push(format!("{case}\n  {expected}\n  {actual}"));
        }
    }
    let differing = differences.len();
    differences.truncate(20);
    let differences = differences.join("\n");
    assert!(
        differing == 0,
        "{differing} of {count} differ:\n{differences}"
    );
}

#[test]
fn expressions_are_normalized() {
    let mut unsupported = Vec::new();
    let mut cases = Vec::new();
    for mut expected in oracle("normalized") {
        let command = expected.as_object_mut().unwrap().remove("command").unwrap();
        match normalize(command.as_str().unwrap()) {
            Err(Error::Unsupported(what)) => unsupported.push(what),
            actual => cases.push((command.to_string(), expected, result(actual))),
        }
    }
    compare(cases.into_iter());
    // What PHP makes of months followed by a time zone
    unsupported.sort();
    let known = ["001", "3x", "9x", "mars"];
    let known = known.map(|month| format!("the month \"{month}\" in a cron expression"));
    assert_eq!(unsupported, known);
}

#[test]
fn expressions_have_their_next_time() {
    compare(oracle("next").into_iter().map(|case| {
        let zone = TimeZone::parse(case["zone"].as_str().unwrap()).unwrap();
        let command = case["command"].as_str().unwrap();
        let mut start = case["start"].as_i64().unwrap();
        let mut times = Vec::new();
        for _ in 0..4 {
            let next = CronCommand::new(command, start).and_then(|cron| cron.next(zone));
            let failed = next.is_err();
            start = *next.as_ref().unwrap_or(&0);
            times.push(result(next));
            if failed {
                break;
            }
        }
        let name = format!("{} {command} {}", case["zone"], case["start"]);
        (name, case["times"].clone(), times.into())
    }));
}

#[test]
fn intervals_have_their_next_time() {
    compare(oracle("executions").into_iter().map(|case| {
        let zone = TimeZone::parse(case["zone"].as_str().unwrap()).unwrap();
        let execution = Execution::from_details(&details(&case["details"]));
        let next = execution.next_interval(case["now"].as_i64().unwrap(), zone);
        (case.to_string(), case["result"].clone(), next.into())
    }));
}

#[test]
fn executions_know_their_next_time() {
    // Any time in the middle of a minute
    const NOW: i64 = 1_800_000_030;
    let zone = TimeZone::parse("UTC").unwrap();
    compare(oracle("relative").into_iter().map(|case| {
        let mut execution = Execution::from_details(&details(&case["details"]));
        for time in [&mut execution.start, &mut execution.end] {
            if *time != 0 {
                *time += NOW;
            }
        }
        let times = [(); 2].map(|()| result(execution.next(NOW, zone).map(|next| next - NOW)));
        assert_eq!(execution.is_recurring(), case["recurring"], "{case}");
        (
            case.to_string(),
            case["times"].clone(),
            times.to_vec().into(),
        )
    }));
}

#[test]
fn details_are_read_and_written() {
    compare(oracle("details").into_iter().map(|case| {
        let array = Execution::from_details(&details(&case["details"])).to_array();
        let json = typo3_php::format::json_encode(&array.into(), 0).unwrap();
        let actual = serde_json::from_slice(&json).unwrap();
        (case.to_string(), case["result"].clone(), actual)
    }));
}
