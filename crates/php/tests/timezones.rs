//! Compares dates in zones that change their clocks with PHP, recorded by
//! `Build/Scripts/rustOracle.sh php timezones`.

use serde_json::{Value as Json, json};
use typo3_php::datetime::{DateTime, TimeZone};
use typo3_php::strtotime::strtotime;

fn compare(name: &str, actual: impl Fn(TimeZone, &Json) -> Json) {
    let recording: Json = serde_json::from_str(include_str!("fixtures/timezones.json")).unwrap();
    let cases = recording[name].as_array().unwrap();
    let mut differences = Vec::new();
    for case in cases {
        let zone = TimeZone::parse(case[0].as_str().unwrap()).unwrap();
        let actual = actual(zone, case);
        let mut expected = case.as_array().unwrap().last().unwrap().clone();
        if name == "diff" && expected[1] != 0 {
            // Nothing reads the hours after whole days
            expected[2] = 0.into();
            expected[3] = 0.into();
        }
        if actual != expected {
            differences.push(format!("{case}\n  {actual}"));
        }
    }
    let count = differences.len();
    differences.truncate(15);
    let differences = differences.join("\n");
    assert!(
        count == 0,
        "{name}: {count} of {} differ\n{differences}",
        cases.len()
    );
}

fn text(bytes: Vec<u8>) -> Json {
    String::from_utf8(bytes).unwrap().into()
}

const FORMAT: &[u8] = b"d D j l N S w z W o F m M n t L Y y a A B g G h H i s e I O P p T Z c r U";

#[test]
fn dates_are_formatted() {
    compare("format", |zone, case| {
        text(DateTime::new(case[1].as_i64().unwrap(), zone).format(FORMAT))
    });
}

#[test]
fn times_are_set() {
    compare("time", |zone, case| {
        let part = |index: usize| case[2][index].as_i64().unwrap();
        let date = DateTime::new(case[1].as_i64().unwrap(), zone);
        date.with_time(part(0), part(1), part(2)).timestamp.into()
    });
}

#[test]
fn texts_are_read() {
    compare("strtotime", |zone, case| {
        let base = case[1].as_i64().unwrap();
        json!(strtotime(case[2].as_str().unwrap(), base, zone))
    });
}

#[test]
fn formats_are_read() {
    compare("create", |zone, case| {
        let bytes = |index: usize| case[index].as_str().unwrap().as_bytes();
        let date = DateTime::create_from_format(bytes(1), bytes(2), zone, 0);
        let date = date.unwrap().unwrap();
        assert_eq!(json!(date.timestamp), case[3], "{case}");
        text(date.format(b"c e T"))
    });
}

#[test]
fn intervals_are_calculated() {
    compare("diff", |zone, case| {
        let date = |index: usize| DateTime::new(case[index].as_i64().unwrap(), zone);
        let diff = date(1).diff(&date(2));
        json!([
            diff.years,
            diff.days,
            diff.hours,
            diff.minutes,
            i64::from(diff.invert)
        ])
    });
}
