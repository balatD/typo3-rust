//! What is known about the events of TYPO3 fits the original and the Rust code.

use std::collections::BTreeSet;
use std::path::Path;

use typo3_configuration::listeners::{ACCESS_EVENTS, DISPATCHED_EVENTS, Listener, sort};

fn sources(directory: &Path, extension: &str, found: &mut Vec<String>) {
    for entry in std::fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, extension, found);
        } else if path.extension().is_some_and(|name| name == extension) {
            found.push(std::fs::read_to_string(path).unwrap());
        }
    }
}

#[test]
fn events_exist_and_the_dispatched_ones_are_those_of_the_rust_code() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut php = Vec::new();
    for entry in std::fs::read_dir(crates.join("../typo3/sysext")).unwrap() {
        let classes = entry.unwrap().path().join("Classes");
        if classes.is_dir() {
            sources(&classes, "php", &mut php);
        }
    }
    for event in ACCESS_EVENTS.iter().chain(&DISPATCHED_EVENTS) {
        let (namespace, name) = event.rsplit_once('\\').unwrap();
        let exists = php.iter().any(|source| {
            source.contains(&format!("namespace {namespace};"))
                && ["\n", " "]
                    .iter()
                    .any(|end| source.contains(&format!("class {name}{end}")))
        });
        assert!(exists, "{event}");
    }

    let mut rust = Vec::new();
    for entry in std::fs::read_dir(crates).unwrap() {
        let path = entry.unwrap().path().join("src");
        if path.is_dir() && !path.starts_with(crates.join("configuration")) {
            sources(&path, "rs", &mut rust);
        }
    }
    let pattern = regex::Regex::new(r"\|\|\s*(?:\w+::)*(\w+Event) \{").unwrap();
    let dispatched: BTreeSet<&str> = rust
        .iter()
        .flat_map(|source| pattern.captures_iter(source))
        .map(|captures| captures.get(1).unwrap().as_str())
        .collect();
    let known: BTreeSet<&str> = DISPATCHED_EVENTS
        .iter()
        .map(|event| event.rsplit('\\').next().unwrap())
        .collect();
    assert_eq!(known, dispatched);
}

#[test]
fn listeners_of_access_events_come_first() {
    let listener = |event: &str, before: &str, after: &str| Listener {
        extension: "my_ext".into(),
        event: format!("TYPO3\\CMS\\{event}"),
        class: "My\\Listener".into(),
        method: "run".into(),
        before: before.into(),
        after: after.into(),
    };
    let mut listeners = [
        listener("Frontend\\Event\\AfterCacheableContentIsGeneratedEvent", "a, b", "c"),
        listener("Core\\Mail\\Event\\BeforeMailerSentMessageEvent", "", ""),
        listener(
            "IndexedSearch\\Event\\BeforeFinalSearchQueryIsExecutedEvent",
            "",
            "x",
        ),
        listener("Extbase\\Event\\Mvc\\BeforeActionCallEvent", "", ""),
    ];
    sort(&mut listeners);
    let lines = listeners.map(|listener| listener.to_string());
    assert_eq!(
        lines,
        [
            "my_ext: TYPO3\\CMS\\IndexedSearch\\Event\\BeforeFinalSearchQueryIsExecutedEvent: My\\Listener::run, after x: this check does not take place (the Rust code does not dispatch this event yet)",
            "my_ext: TYPO3\\CMS\\Extbase\\Event\\Mvc\\BeforeActionCallEvent: My\\Listener::run: this check does not take place (possible in Rust now)",
            "my_ext: TYPO3\\CMS\\Frontend\\Event\\AfterCacheableContentIsGeneratedEvent: My\\Listener::run, before a, b, after c (the Rust code does not dispatch this event yet)",
            "my_ext: TYPO3\\CMS\\Core\\Mail\\Event\\BeforeMailerSentMessageEvent: My\\Listener::run (possible in Rust now)",
        ]
    );
}
