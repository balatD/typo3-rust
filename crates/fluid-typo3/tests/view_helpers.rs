//! Replays `tests/fixtures/view-helpers.json`, recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/fluid-typo3/oracle/FluidTypo3OracleTest.php`:
//! every template snippet renders in its request context with the recorded output or
//! exception (class and code), the recorded side effects (assets, header and footer data,
//! meta tags, page title) and the recorded backend route calls. Cases of unported features
//! must fail with `Unsupported`.

mod common;

use std::collections::BTreeMap;

use common::{Instance, decode, encode, fixture, short_class, string};
use serde_json::{Value as Json, json};
use typo3_fluid::{TemplateView, Value};
use typo3_fluid_typo3::messaging::{FlashMessage, Severity};
use typo3_fluid_typo3::{RenderingContextFactory, Services, TemplatePathsArray, is_unsupported};
use typo3_page_renderer::{Asset, DocType};
use typo3_php::Array;

fn assets(assets: Vec<(String, Asset)>) -> Json {
    let array: Array = assets
        .into_iter()
        .map(|(identifier, asset)| {
            let entry: Array = [
                ("source", Value::from(asset.source)),
                ("attributes", Value::Array(asset.attributes)),
                ("options", Value::Array(asset.options)),
            ]
            .into_iter()
            .collect();
            (identifier, Value::Array(entry))
        })
        .collect();
    encode(&Value::Array(array))
}

/// The side effects of a rendering in the shape the oracle records them.
fn effects(services: &Services) -> Json {
    let mut effects = serde_json::Map::new();
    let mut renderer = services.page_renderer.borrow_mut();
    let collector = &renderer.asset_collector;
    for (name, value) in [
        ("javaScripts", collector.java_scripts(None)),
        ("inlineJavaScripts", collector.inline_java_scripts(None)),
        ("styleSheets", collector.style_sheets(None)),
        ("inlineStyleSheets", collector.inline_style_sheets(None)),
    ] {
        if !value.is_empty() {
            effects.insert(name.into(), assets(value));
        }
    }
    let modules = collector.java_script_modules();
    if !modules.is_empty() {
        effects.insert("javaScriptModules".into(), json!(modules));
    }
    let state = format!("{:?}", renderer.state());
    for (name, field) in [("headerData", "header_data"), ("footerData", "footer_data")] {
        let start = state.find(&format!("{field}: [")).expect("state field") + field.len() + 2;
        let end = start + state[start..].find("], ").expect("end of field") + 1;
        let debug = &state[start..end];
        if debug != "[]" {
            effects.insert(name.into(), json!(debug));
        }
    }
    let meta_tags: Vec<String> = renderer
        .meta_tags
        .render(DocType::Html5)
        .expect("meta tags")
        .into_iter()
        .filter(|markup| !markup.is_empty())
        .collect();
    if !meta_tags.is_empty() {
        effects.insert("metaTags".into(), json!(meta_tags));
    }
    let title = services.page_titles.borrow().record_title.clone();
    if !title.is_empty() {
        effects.insert("title".into(), json!(title));
    }
    Json::Object(effects)
}

/// The recorded effects with header and footer data in the debug form of the Rust state.
fn expected_effects(case: &Json) -> Json {
    let mut effects = case["effects"].as_object().cloned().unwrap_or_default();
    for name in ["headerData", "footerData"] {
        if let Some(list) = effects.get(name) {
            let strings: Vec<String> = list.as_array().unwrap().iter().map(string).collect();
            effects.insert(name.into(), json!(format!("{strings:?}")));
        }
    }
    Json::Object(effects)
}

enum Outcome {
    Pass,
    Unsupported,
    Fail(String),
}

fn run(instance: &Instance, contexts: &Json, variables: &Json, case: &Json) -> Outcome {
    let context = &contexts[string(&case["context"])];
    let (services, routes) = instance.services(context, case.get("routeCalls"));
    for message in case["flashMessages"].as_array().into_iter().flatten() {
        services.flash_messages.enqueue(
            &string(&message[0]),
            FlashMessage {
                message: string(&message[1]),
                title: string(&message[2]),
                severity: Severity::try_from(message[3].as_i64().unwrap()).unwrap(),
                store_in_session: false,
            },
        );
    }
    let factory = RenderingContextFactory::new(services.clone());
    let paths = if case["paths"] == true {
        TemplatePathsArray {
            partial_root_paths: vec![(
                0,
                "EXT:rust_oracle_fluid/Resources/Private/Partials/".into(),
            )],
            ..TemplatePathsArray::default()
        }
    } else {
        TemplatePathsArray::default()
    };
    let zone = case["timezone"].as_str().unwrap_or("UTC");
    let zone = typo3_php::datetime::TimeZone::parse(zone).expect("zone");
    typo3_php::datetime::set_default_timezone(zone);
    let rendering_context = factory.create(&paths, instance.request(context));
    rendering_context
        .template_paths()
        .set_template_source(string(&case["template"]));
    let view = TemplateView::new(Some(rendering_context));
    let variables: Array = variables
        .as_object()
        .unwrap()
        .iter()
        .map(|(name, value)| (name.as_str(), decode(value)))
        .collect();
    view.assign_multiple(&variables).expect("variables");
    let result = view.render(None);
    // Unported features fail with Unsupported; where the port covers a case nevertheless, the
    // result has to match like any other.
    if case["unsupported"] == true
        && let Err(error) = &result
        && is_unsupported(error)
    {
        return Outcome::Unsupported;
    }
    match (&case["error"], &result) {
        (Json::Null, Ok(value)) => {
            if encode(value) != case["output"] {
                return Outcome::Fail(format!(
                    "output\n  expected: {}\n  actual:   {}",
                    case["output"],
                    encode(value)
                ));
            }
        }
        (Json::Null, Err(error)) => {
            return Outcome::Fail(format!("expected {}, got error {error}", case["output"]));
        }
        (expected, Ok(value)) => {
            return Outcome::Fail(format!("expected error {expected}, got {}", encode(value)));
        }
        (expected, Err(error)) => {
            let class = string(&expected["class"]);
            if short_class(&class) != short_class(&error.class) || expected["code"] != error.code {
                return Outcome::Fail(format!(
                    "error\n  expected: {class} ({}) {}\n  actual:   {error}",
                    expected["code"], expected["message"]
                ));
            }
        }
    }
    let unused = routes.unused();
    if !unused.is_empty() {
        return Outcome::Fail(format!("route calls not made: {}", json!(unused)));
    }
    let actual = effects(&services);
    let expected = expected_effects(case);
    if actual != expected {
        return Outcome::Fail(format!(
            "effects\n  expected: {expected}\n  actual:   {actual}"
        ));
    }
    Outcome::Pass
}

#[test]
fn view_helpers_render_like_upstream() {
    let fixture = fixture("view-helpers.json");
    let instance = Instance::new(&fixture["environment"]);
    let filter = std::env::var("ORACLE_FILTER").unwrap_or_default();
    let mut groups: BTreeMap<String, (usize, usize, usize)> = BTreeMap::new();
    let mut failures = Vec::new();
    for case in fixture["cases"].as_array().unwrap() {
        let group = string(&case["group"]);
        if !filter.is_empty() && !group.contains(&filter) {
            continue;
        }
        let entry = groups.entry(group.clone()).or_default();
        entry.0 += 1;
        match run(&instance, &fixture["contexts"], &fixture["variables"], case) {
            Outcome::Pass => entry.1 += 1,
            Outcome::Unsupported => entry.2 += 1,
            Outcome::Fail(message) => failures.push(format!(
                "[{group}] {} {}\n  {message}",
                case["context"], case["template"]
            )),
        }
    }
    println!(
        "{:<36} {:>6} {:>6} {:>11}",
        "group", "cases", "pass", "unsupported"
    );
    for (group, (total, passed, unsupported)) in &groups {
        println!("{group:<36} {total:>6} {passed:>6} {unsupported:>11}");
    }
    let total: usize = groups.values().map(|g| g.0).sum();
    for failure in failures.iter().take(60) {
        println!("{failure}");
    }
    assert!(
        failures.is_empty(),
        "{} of {total} cases differ from the oracle",
        failures.len()
    );
}
