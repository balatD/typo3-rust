//! Replays `tests/fixtures/icons.json`, recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/fluid-typo3/oracle/FluidTypo3OracleTest.php`:
//! the registry with every icon of the instance (core icon set, aliases, flags, TCA record
//! icons, `Icons.php` registrations), the markup of every icon in all sizes and states, with
//! and without overlays and as inline alternative, the record icons of `getIconForRecord()`
//! and the file extension icons.

mod common;

use std::collections::BTreeSet;

use common::{Instance, decode, fixture, short_class, string};
use md5::{Digest, Md5};
use serde_json::Value as Json;
use typo3_fluid_typo3::icon::{IconFactory, IconSize, IconState};
use typo3_fluid_typo3::is_unsupported;
use typo3_php::Value;

fn factory(instance: &Instance, context: &Json) -> IconFactory {
    let factory = instance.icon_factory();
    factory.set_request(
        instance
            .request(context)
            .map(|request| request.resource_request()),
    );
    factory
}

fn render(
    factory: &IconFactory,
    identifier: &str,
    size: IconSize,
    overlay: Option<&str>,
    state: Option<IconState>,
    alternative: Option<&str>,
) -> String {
    factory.flush_cache();
    match factory
        .get_icon(identifier, size, overlay, state)
        .and_then(|icon| icon.render(alternative))
    {
        Ok(markup) => markup,
        Err(error) if is_unsupported(&error) => "UNSUPPORTED".to_string(),
        Err(error) => format!("EXCEPTION {} {}", error.class, error.code),
    }
}

#[test]
fn registry_has_the_recorded_icons() {
    let fixture = fixture("icons.json");
    let instance = Instance::new(&fixture["environment"]);
    let registry = &instance.registry;
    let recorded: BTreeSet<String> = fixture["icons"]
        .as_array()
        .unwrap()
        .iter()
        .map(|icon| string(&icon["identifier"]))
        .collect();
    let actual: BTreeSet<String> = registry
        .all_registered_icon_identifiers()
        .into_iter()
        .map(str::to_string)
        .collect();
    assert_eq!(
        recorded.symmetric_difference(&actual).collect::<Vec<_>>(),
        Vec::<&String>::new()
    );
    for icon in fixture["icons"].as_array().unwrap() {
        let identifier = string(&icon["identifier"]);
        let configuration = registry.icon_configuration(&identifier).unwrap();
        assert_eq!(
            configuration.provider.class_name(),
            string(&icon["provider"]),
            "{identifier}"
        );
        let options = &icon["options"];
        assert_eq!(
            configuration.options.source.as_deref(),
            options["source"].as_str(),
            "{identifier}"
        );
        assert_eq!(
            configuration.options.sprite.as_deref(),
            options["sprite"].as_str(),
            "{identifier}"
        );
        assert_eq!(
            configuration.options.spinning,
            options["spinning"] == true,
            "{identifier}"
        );
        assert_eq!(
            configuration.options.bidi,
            options["bidi"] == true,
            "{identifier}"
        );
    }
}

#[test]
fn every_icon_renders_like_upstream() {
    let fixture = fixture("icons.json");
    let instance = Instance::new(&fixture["environment"]);
    let factory = factory(&instance, &fixture["contexts"]["be-admin"]);
    let mut failures = Vec::new();
    let mut unsupported = 0;
    let icons = fixture["icons"].as_array().unwrap();
    for icon in icons {
        let identifier = string(&icon["identifier"]);
        let mut renders = Vec::new();
        let mut small = String::new();
        for size in IconSize::ALL {
            for state in [None, Some(IconState::Disabled)] {
                for overlay in [None, Some("overlay-hidden"), Some("rust-oracle-bitmap")] {
                    let html = render(&factory, &identifier, size, overlay, state, None);
                    let key = format!(
                        "{}|{}|{}",
                        size.value(),
                        state.map(IconState::value).unwrap_or_default(),
                        overlay.unwrap_or_default()
                    );
                    if key == "small||" {
                        small = html.clone();
                    }
                    renders.push(format!("{key}\n{html}"));
                }
            }
        }
        if small != string(&icon["markup"]["small"]) {
            failures.push(format!(
                "{identifier} small\n  expected: {}\n  actual:   {small}",
                icon["markup"]["small"]
            ));
            continue;
        }
        let hash = format!("{:x}", Md5::digest(renders.join("\n---\n").as_bytes()));
        if hash != string(&icon["hash"]) {
            failures.push(format!("{identifier}: sizes, states or overlays differ"));
        }
        let inline = render(
            &factory,
            &identifier,
            IconSize::Small,
            None,
            None,
            Some("inline"),
        );
        let svg_source = icon["provider"]
            .as_str()
            .unwrap()
            .ends_with("\\SvgIconProvider")
            || icon["options"]["source"]
                .as_str()
                .is_some_and(|s| s.ends_with(".svg"))
                && icon["provider"]
                    .as_str()
                    .unwrap()
                    .ends_with("SvgSpriteIconProvider");
        if inline == "UNSUPPORTED" && svg_source {
            unsupported += 1;
        } else if inline != string(&icon["markup"]["inline"]) {
            failures.push(format!(
                "{identifier} inline\n  expected: {}\n  actual:   {inline}",
                icon["markup"]["inline"]
            ));
        }
    }
    println!(
        "{} icons in {} sizes, 2 states and 3 overlay variants; inline markup of {unsupported} SVG files unsupported",
        icons.len(),
        IconSize::ALL.len()
    );
    for failure in failures.iter().take(20) {
        println!("{failure}");
    }
    assert!(
        failures.is_empty(),
        "{} of {} icons differ",
        failures.len(),
        icons.len()
    );
}

#[test]
fn record_icons_render_like_upstream() {
    let fixture = fixture("icons.json");
    let instance = Instance::new(&fixture["environment"]);
    let factory = factory(&instance, &fixture["contexts"]["be-admin"]);
    let mut failures = Vec::new();
    let records = fixture["records"].as_array().unwrap();
    for record in records {
        factory.flush_cache();
        let Value::Array(row) = decode(&record["row"]) else {
            panic!("row")
        };
        let size = IconSize::try_from(&string(&record["size"])).unwrap();
        let table = string(&record["table"]);
        let result = factory
            .get_icon_for_record(&table, &row, size)
            .and_then(|icon| icon.render(None));
        let matches = match (&record["error"], &result) {
            (Json::Null, Ok(markup)) => record["output"] == markup.as_str(),
            (expected, Err(error)) if !expected.is_null() => {
                short_class(&string(&expected["class"])) == short_class(&error.class)
                    && expected["code"] == error.code
            }
            _ => false,
        };
        if !matches {
            failures.push(format!(
                "{table} {} {}\n  expected: {} {}\n  actual:   {result:?}",
                record["row"], record["size"], record["output"], record["error"]
            ));
        }
    }
    for failure in failures.iter().take(20) {
        println!("{failure}");
    }
    assert!(
        failures.is_empty(),
        "{} of {} record icons differ",
        failures.len(),
        records.len()
    );
}

#[test]
fn file_extension_icons_render_like_upstream() {
    let fixture = fixture("icons.json");
    let instance = Instance::new(&fixture["environment"]);
    let factory = factory(&instance, &fixture["contexts"]["be-admin"]);
    for case in fixture["extensions"].as_array().unwrap() {
        factory.flush_cache();
        let markup = factory
            .get_icon_for_file_extension(&string(&case["extension"]), IconSize::Medium, None)
            .and_then(|icon| icon.render(None))
            .unwrap();
        assert_eq!(markup, string(&case["output"]), "{}", case["extension"]);
    }
}
