//! Compares the differences of texts with those `DiffUtility` rendered, recorded by
//! `Build/Scripts/rustOracle.sh backend-utility`.

use typo3_backend_utility::diff::{Granularity, diff};

#[test]
fn renders_the_differences_of_upstream() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/oracle.json");
    let recording = std::fs::read_to_string(path).expect("fixture exists");
    let cases: serde_json::Value = serde_json::from_str(&recording).expect("valid JSON");
    let mut failures = Vec::new();
    for case in cases.as_array().expect("cases") {
        let text = |name: &str| case[name].as_str().expect("text");
        for (name, granularity) in [
            ("word", Granularity::Word),
            ("character", Granularity::Character),
        ] {
            let actual = diff(text("from"), text("to"), granularity);
            if actual != text(name) {
                failures.push(format!(
                    "{name}: {:?} -> {:?}\n  {actual:?}\n  instead of\n  {:?}",
                    text("from"),
                    text("to"),
                    text(name)
                ));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} differences:\n{}",
        failures.len(),
        failures[..failures.len().min(5)].join("\n")
    );
}
