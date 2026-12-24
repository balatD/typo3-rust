//! The calls of the upstream unit tests, recorded by `oracle/upstream_tests.php`.

mod common;

use common::{difference, json};
use serde_json::Value as Json;
use typo3_configuration::extension_management::{
    execute_positioned_string_insertion, remove_duplicates_for_insertion,
};
use typo3_configuration::localconf::Localconf;
use typo3_configuration::tca::{enrichment::enrich, preparation::prepare};
use typo3_configuration::{Array, Context, Error, Instance, Key, TimeZone, Value, run};
use typo3_core::PackageManager;

fn array(value: &Json) -> Array {
    json(value).as_array().cloned().unwrap()
}

/// Runs a recorded call and returns what it changes or returns.
fn call(call: &Json) -> Result<Value, Error> {
    let method = call["method"].as_str().unwrap();
    let arguments = &call["arguments"];
    let string = |name: &str| arguments[name].as_str().unwrap_or_default();
    let conf = array(&call["conf"]);
    let packages = PackageManager::default();
    let instance = Instance {
        packages: &packages,
        conf: &conf,
        now: 0,
        timezone: TimeZone::Utc,
        locales: &[],
        env: &Default::default(),
        context: "Production",
    };
    match method {
        "enrich" => {
            let mut tca = array(&arguments["tca"]);
            enrich(instance, &mut tca)?;
            Ok(tca.into())
        }
        "prepare" => {
            let is_flex_form = arguments["isFlexForm"].as_bool().unwrap_or(false);
            prepare(array(&arguments["tca"]), is_flex_form, &conf).map(Value::Array)
        }
        "executePositionedStringInsertion" => execute_positioned_string_insertion(
            string("list"),
            string("insertionList"),
            string("insertionPosition"),
        )
        .map(Value::String),
        "removeDuplicatesForInsertion" => {
            remove_duplicates_for_insertion(string("insertionList"), string("list"))
                .map(Value::String)
        }
        operation => {
            let before = &call["before"];
            let localconf = before["services"].is_array() || before["services"].is_object();
            let mut context = Context {
                instance,
                tca: if localconf {
                    Array::new()
                } else {
                    array(before)
                },
                localconf: localconf.then(|| Localconf {
                    conf: array(&before["conf"]),
                    services: array(&before["services"]),
                    ..Localconf::default()
                }),
            };
            let operation: Array = [(Key::from(operation), json(arguments))]
                .into_iter()
                .collect();
            run(&mut context, &Array::list([operation.into()]).into())?;
            Ok(match context.localconf {
                None => context.tca.into(),
                Some(localconf) => Value::Array(
                    [
                        (Key::from("conf"), localconf.conf.into()),
                        (Key::from("services"), localconf.services.into()),
                    ]
                    .into_iter()
                    .collect(),
                ),
            })
        }
    }
}

#[test]
fn calls_of_the_upstream_tests_have_the_recorded_results() {
    let calls: Vec<Json> =
        serde_json::from_str(include_str!("fixtures/upstream_tests.json")).expect("valid JSON");
    assert_eq!(calls.len(), 785);
    let mut failures = Vec::new();
    for recorded in &calls {
        let returns = matches!(
            recorded["method"].as_str(),
            Some(
                "enrich"
                    | "prepare"
                    | "executePositionedStringInsertion"
                    | "removeDuplicatesForInsertion"
            )
        );
        let expected = &recorded[if returns { "result" } else { "after" }];
        let failure = match (call(recorded), recorded["code"].as_i64()) {
            (Ok(actual), None) => difference(&actual, &json(expected)),
            (Err(error), Some(code)) if error.code == code => None,
            (actual, code) => Some(format!(": {actual:?}, expected code {code:?}")),
        };
        failures.extend(
            failure.map(|failure| {
                format!("{} {}{failure}", recorded["method"], recorded["arguments"])
            }),
        );
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
