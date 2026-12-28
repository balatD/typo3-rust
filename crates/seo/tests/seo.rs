//! Replays what EXT:seo does with pages, recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/seo/oracle/SeoOracleTest.php`: canonical links,
//! hreflang and meta tags, titles, images and sitemaps with the page cache after each request.

#[path = "../../frontend/tests/common/mod.rs"]
mod common;
mod listeners;
#[path = "../../frontend/tests/common/sequence.rs"]
#[allow(dead_code)]
mod sequence;
#[path = "../../extbase/tests/uploads/mod.rs"]
mod uploads;

use regex::Regex;
use sequence::{run_scenario, user_functions};
use serde_json::Value as Json;
use typo3_frontend::{ExtbaseSettings, Instance};

/// Scenarios with a class that has no Rust code: an error that names it, where PHP skips the class.
const WITHOUT_RUST: [(&str, &str); 2] = [
    (
        "title: class that is no provider",
        "the page title provider TYPO3\\CMS\\RustOracleSeo\\NoProvider",
    ),
    (
        "sitemap: class that is no provider",
        "the sitemap provider TYPO3\\CMS\\RustOracleSeo\\NoProvider",
    ),
];

fn prepare(environment: &Json, scenario: &Json, instance: &mut Instance) {
    let mut functions = user_functions();
    typo3_seo::register_user_functions(&mut functions);
    instance.set_user_functions(functions);
    let array = |json: &Json| json.as_object().map(common::php_array).unwrap_or_default();
    let mode = scenario["configuration"]["EXTCONF"]["rust_oracle_seo"].as_str();
    let mut settings = ExtbaseSettings::new(
        [typo3_seo::extension(), listeners::extension(mode)],
        array(&environment["confVars"]["EXTCONF"]),
        Default::default(),
    );
    let hooks = environment["metaTagHooks"].as_array().unwrap().iter();
    settings.meta_tag_hooks = hooks.map(common::string).collect();
    instance.set_extbase(settings);
}

/// The recording without the records and root pages for other user groups, which the original lists
/// for everybody.
fn without_restricted_records(name: &str, scenario: &Json) -> Json {
    let mut scenario = scenario.clone();
    let hidden: &[(usize, &str)] = match name {
        "access: records" => &[(1, "3306|3307"), (3, "3308")],
        "sitemap: options of records" => &[(0, "3307"), (1, "3306|3307")],
        "sitemap: options of pages" => &[(4, "")],
        _ => return scenario,
    };
    for (step, records) in hidden {
        let response = &mut scenario["steps"][step]["response"];
        let address = match *records {
            "" => "http://access\\.local/members</loc>".to_string(),
            records => format!("[^<]*(?:r|%5Bid%5D)=(?:{records})&amp;"),
        };
        let entry = format!(
            r"(?s)        \n            <url>\n                <loc>{address}.*?</url>\n        \n    \n"
        );
        let entry = Regex::new(&entry).unwrap();
        let body = common::string(&response["body"]);
        let expected = records.split('|').count();
        assert_eq!(entry.find_iter(&body).count(), expected, "{name} #{step}");
        let body = entry.replace_all(&body, "").into_owned();
        response["headers"]["Content-Length"] = vec![body.len().to_string()].into();
        response["body"] = body.into();
        if records.is_empty() {
            // No link, no cache tag
            for entry in scenario["steps"][step]["database"]["cache"]
                .as_array_mut()
                .unwrap()
            {
                let tags = entry["tags"].as_array_mut().unwrap();
                tags.retain(|tag| tag != "pages_3007");
            }
        }
    }
    scenario
}

fn differences(fixture: &Json) -> Option<String> {
    let filter = std::env::var("SCENARIO").unwrap_or_default();
    let environment = &fixture["environment"];
    let scenarios = fixture["scenarios"].as_object().unwrap().iter();
    let without_rust = |name: &str| WITHOUT_RUST.iter().any(|(scenario, _)| *scenario == name);
    let scenarios: Vec<_> = scenarios
        .filter(|(name, _)| name.contains(&filter) && !without_rust(name))
        .collect();
    let replay = |(name, scenario): &(&String, &Json)| {
        let scenario = without_restricted_records(name, scenario);
        run_scenario(environment, name, &scenario, &|instance| {
            prepare(environment, &scenario, instance)
        })
    };
    let differences: Vec<Vec<String>> = std::thread::scope(|scope| {
        let chunks = scenarios.chunks(scenarios.len().div_ceil(4).max(1));
        let threads: Vec<_> = chunks
            .map(|chunk| scope.spawn(|| chunk.iter().map(replay).collect::<Vec<_>>()))
            .collect();
        let results = threads.into_iter().map(|thread| thread.join().unwrap());
        results.flatten().collect()
    });
    let failed = differences.iter().filter(|list| !list.is_empty()).count();
    let server = environment["server"].as_str().unwrap_or("SQLite");
    (failed > 0).then(|| {
        format!(
            "on {server}: {failed} of {} scenarios differ:\n{}",
            scenarios.len(),
            differences.concat().join("\n\n")
        )
    })
}

#[test]
fn replays_pages_and_sitemaps() {
    common::replay_on_all("seo.json", differences);
}

#[test]
fn classes_without_rust_code_are_named() {
    let fixture = common::fixture("seo.json");
    let environment = &fixture["environment"];
    for (name, message) in WITHOUT_RUST {
        let scenario = &fixture["scenarios"][name];
        let differences = run_scenario(environment, name, scenario, &|instance| {
            prepare(environment, scenario, instance)
        });
        assert!(
            differences.iter().any(|text| text.contains(message)),
            "{name}: {differences:?}"
        );
    }
    // The last request of the second scenario is to a sitemap without provider
    let mut scenario = fixture["scenarios"][WITHOUT_RUST[1].0].clone();
    let step = scenario["steps"].as_array_mut().unwrap().pop().unwrap();
    assert_eq!(step["response"]["exception"]["code"], 1535578522);
    scenario["steps"] = vec![step].into();
    let differences = run_scenario(environment, "without provider", &scenario, &|instance| {
        prepare(environment, &scenario, instance)
    });
    assert!(
        differences.iter().all(|text| !text.contains("instead of")),
        "{differences:?}"
    );
}
