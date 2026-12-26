//! Replays `tests/fixtures/oracle.json` (written by `oracle/generate.php`): the XLIFF loader and
//! the deprecated parser on every repository XLIFF file plus `oracle/Xliff/`, the translation
//! domain resolver, `Locale`, `Locales` and the ICU plural parsing of `LocalizationFactory`.

mod common;

use std::path::PathBuf;

use common::{fixture, repository_root, string, strings};
use serde_json::{Value as Json, json};
use typo3_core::Environment;
use typo3_localization::{Configuration, Error, Locale, Locales, domain, factory, xliff};

fn environment() -> Environment {
    Environment {
        mounts: vec![(String::new(), PathBuf::from(repository_root()))],
        mtimes: Default::default(),
        ..Default::default()
    }
}

fn error_json(error: &Error) -> Json {
    match error {
        Error::Exception { class, code, .. } => json!({"class": class, "code": code}),
        Error::Php(error) => json!({"class": error.class, "code": 0}),
        Error::Unsupported(what) => json!({"class": "Unsupported", "code": 0, "what": what}),
    }
}

fn warnings_json(warnings: &[typo3_php::Warning]) -> Json {
    warnings
        .iter()
        .map(|w| Json::String(w.message.clone()))
        .collect()
}

fn report(failures: &[String], total: usize, what: &str) {
    for failure in failures.iter().take(15) {
        eprintln!("{failure}\n");
    }
    assert!(
        failures.is_empty(),
        "{} of {total} {what} differ",
        failures.len()
    );
    eprintln!("{total} {what} match");
}

#[test]
fn xliff_loader() {
    let oracle = fixture("oracle.json");
    let environment = environment();
    let mut failures = Vec::new();
    let mut total = 0;
    for case in oracle["loader"].as_array().unwrap() {
        let resource = string(&case["resource"]);
        for (key, require_approved) in [("approved", true), ("unapproved", false)] {
            let expected = if case[key].is_null() {
                &case["approved"]
            } else {
                &case[key]
            };
            let mut warnings = Vec::new();
            let mut actual = match xliff::load(
                &environment,
                &resource,
                require_approved,
                &mut warnings,
            ) {
                Ok(messages) => {
                    json!({"messages": messages.iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>()})
                }
                Err(error) => json!({"error": error_json(&error)}),
            };
            actual["warnings"] = warnings_json(&warnings);
            total += 1;
            if &actual != expected {
                failures.push(format!(
                    "{resource} ({key})\n  expected {expected}\n  actual   {actual}"
                ));
            }
        }
    }
    report(&failures, total, "XliffLoader cases");
}

#[test]
fn deprecated_xliff_parser() {
    let oracle = fixture("oracle.json");
    let root = repository_root();
    let mut failures = Vec::new();
    let cases = oracle["legacy"].as_array().unwrap();
    for case in cases {
        let file = string(&case["file"]);
        let content = std::fs::read(format!("{root}/{file}")).unwrap();
        let mut warnings = Vec::new();
        let mut actual = match xliff::parse_legacy(
            &content,
            &string(&case["languageKey"]),
            case["requireApproved"].as_bool().unwrap(),
            &mut warnings,
        ) {
            Ok(parsed) => {
                json!({"parsed": parsed.iter().map(|(id, forms)| json!([id, forms.iter().map(|(index, (source, target))| json!([index.to_string(), [["source", source], ["target", target]]])).collect::<Vec<_>>()])).collect::<Vec<_>>()})
            }
            Err(error) => json!({"error": {"class": "RuntimeException", "code": error.code()}}),
        };
        actual["warnings"] = warnings_json(&warnings);
        let mut expected = case.clone();
        for key in ["file", "languageKey", "requireApproved"] {
            expected.as_object_mut().unwrap().remove(key);
        }
        if actual != expected {
            failures.push(format!(
                "{file} {} {}\n  expected {expected}\n  actual   {actual}",
                case["languageKey"], case["requireApproved"]
            ));
        }
    }
    report(&failures, cases.len(), "XliffParser cases");
}

#[test]
fn translation_domain_resolver() {
    let oracle = fixture("oracle.json");
    let mut failures = Vec::new();
    let cases = oracle["domains"].as_array().unwrap();
    for case in cases {
        let input = string(&case["input"]);
        let actual = json!({
            "input": input,
            "domain": domain::map_file_name_to_domain(&input),
            "withoutExtension": domain::file_reference_without_extension(&input),
            "locale": domain::locale_from_language_file(&input),
            "valid": domain::is_valid_domain_name(&input),
        });
        if &actual != case {
            failures.push(format!("expected {case}\n  actual   {actual}"));
        }
    }
    report(&failures, cases.len(), "domain cases");
}

#[test]
fn locale() {
    let oracle = fixture("oracle.json");
    let mut failures = Vec::new();
    let cases = oracle["locales"].as_array().unwrap();
    for case in cases {
        let dependencies = case["dependencies"]
            .as_array()
            .map(|_| strings(&case["dependencies"]));
        let locale = Locale::new(&string(&case["input"]), dependencies);
        let actual = json!({
            "input": case["input"],
            "dependencies": case["dependencies"],
            "name": locale.name(),
            "languageCode": locale.language_code(),
            "script": locale.language_script_code(),
            "country": locale.country_code(),
            "codeSet": locale.posix_code_set(),
            "posix": locale.posix_formatted(),
            "rtl": locale.is_right_to_left(),
            "resolvedDependencies": locale.dependencies(),
            "hasResolvedDependencies": locale.has_resolved_dependencies(),
        });
        if &actual != case {
            failures.push(format!("expected {case}\n  actual   {actual}"));
        }
    }
    report(&failures, cases.len(), "Locale cases");
}

#[test]
fn locales() {
    let oracle = fixture("oracle.json");
    let mut failures = Vec::new();
    let mut total = 0;
    for case in oracle["localesConfigurations"].as_array().unwrap() {
        let configuration = &case["configuration"];
        let user_locales = configuration["user"]
            .as_array()
            .unwrap()
            .iter()
            .map(|pair| (string(&pair[0]), string(&pair[1])))
            .collect();
        let config = Configuration {
            user_locales,
            locale_dependencies: common::php_array(
                configuration["dependencies"].as_array().unwrap(),
            ),
            available_locales: strings(&configuration["available"]),
            ..Configuration::default()
        };
        let locales = Locales::new(&config);
        let name = string(&case["name"]);
        let mut compare = |what: String, expected: &Json, actual: Json| {
            total += 1;
            if expected != &actual {
                failures.push(format!(
                    "{name}: {what}\n  expected {expected}\n  actual   {actual}"
                ));
            }
        };
        compare("locales".into(), &case["locales"], json!(locales.locales()));
        compare(
            "languages".into(),
            &case["languages"],
            locales
                .languages()
                .iter()
                .map(|(k, v)| json!([k, v]))
                .collect(),
        );
        compare(
            "activeLanguages".into(),
            &case["activeLanguages"],
            json!(locales.active_languages()),
        );
        for key_case in case["keys"].as_array().unwrap() {
            let key = string(&key_case["key"]);
            let locale = locales.create_locale(&key, None);
            let actual = json!({
                "key": key,
                "valid": locales.is_valid_language_key(&key),
                "dependencies": locales.locale_dependencies(&key),
                "locale": locale.name(),
                "localeDependencies": locale.dependencies(),
                "resolved": locale.has_resolved_dependencies(),
            });
            compare(format!("key {key}"), key_case, actual);
        }
        for accept in case["accept"].as_array().unwrap() {
            let header = string(&accept[0]);
            compare(
                format!("accept {header}"),
                &accept[1],
                json!(locales.preferred_client_language(&header)),
            );
        }
    }
    report(&failures, total, "Locales cases");
}

#[test]
fn icu_plurals() {
    let oracle = fixture("oracle.json");
    let mut failures = Vec::new();
    let cases = oracle["icuPlurals"].as_array().unwrap();
    for case in cases {
        let input = string(&case[0]);
        let actual: Json = factory::parse_icu_plural(&input)
            .iter()
            .map(|(index, text)| json!([index.to_string(), text]))
            .collect();
        if actual != case[1] {
            failures.push(format!(
                "{input:?}\n  expected {}\n  actual   {actual}",
                case[1]
            ));
        }
    }
    report(&failures, cases.len(), "ICU plural cases");
}
