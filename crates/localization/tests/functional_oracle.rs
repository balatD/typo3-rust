//! Replays `tests/fixtures/functional-oracle.json`, written by
//! `oracle/LocalizationOracleTest.php` on a TYPO3 instance: every scenario runs its steps in
//! order on a fresh `Localization`, and each step must produce the recorded result or exception
//! and the recorded PHP warnings and deprecations.

mod common;

use std::collections::HashMap;
use std::path::PathBuf;

use common::{fixture, php_array, php_value, repository_root, string, strings};
use serde_json::{Value as Json, json};
use typo3_core::{Environment, Package, PackageManager};
use typo3_localization::extbase::{self, TypoScriptRequest};
use typo3_localization::{
    Configuration, Error, Label, LanguageService, Locale, LocaleArgument, Localization,
};
use typo3_php::{Array, Key, Level, Value};

fn localization(environment: &Json, configuration: &Json) -> Localization {
    let root = repository_root();
    let packages = environment["packages"].as_array().unwrap();
    let mut mounts: Vec<(String, PathBuf)> = packages
        .iter()
        .map(|package| {
            (
                string(&package["path"]),
                PathBuf::from(string(&package["realPath"]).replacen("/repository", &root, 1)),
            )
        })
        .collect();
    let labels_path = string(&environment["labelsPath"]);
    mounts.push((
        format!("{labels_path}/"),
        PathBuf::from(format!("{root}/crates/localization/oracle/L10n")),
    ));
    mounts.push(("/repository/".into(), PathBuf::from(format!("{root}/"))));
    let environment_paths = Environment {
        project_path: string(&environment["projectPath"]),
        public_path: string(&environment["publicPath"]),
        mounts,
        mtimes: Default::default(),
    };
    let packages = PackageManager {
        active: packages
            .iter()
            .map(|package| Package {
                key: string(&package["key"]),
                composer_name: package["composerName"].as_str().map(str::to_string),
                path: string(&package["path"]),
            })
            .collect(),
    };
    let configuration = Configuration {
        format_priority: configuration["formatPriority"].as_str().map(str::to_string),
        require_approved_localizations: configuration["requireApprovedLocalizations"]
            .as_bool()
            .unwrap(),
        resource_overrides: php_array(configuration["resourceOverrides"].as_array().unwrap()),
        available_locales: strings(&configuration["availableLocales"]),
        user_locales: configuration["userLocales"]
            .as_array()
            .unwrap()
            .iter()
            .map(|pair| (key_text(&pair[0]), string(&pair[1])))
            .collect(),
        locale_dependencies: php_array(configuration["localeDependencies"].as_array().unwrap()),
    };
    let mut localization =
        Localization::new(environment_paths, packages, labels_path, configuration);
    // The listener of the test_label_alias fixture extension.
    localization.add_listener(|event| {
        if event.package_key != "test_label_alias" {
            return;
        }
        if let Some(file) = event.domains.get("test_label_alias.wizards").cloned() {
            event
                .domains
                .insert("test_label_alias.wizard".into(), file.clone());
            event
                .domains
                .insert(format!("{}.wizard", event.package_key), file);
        }
    });
    localization
}

fn key_text(key: &Json) -> String {
    match key {
        Json::Number(n) => n.to_string(),
        other => string(other),
    }
}

/// A PHP array key as `json_encode()` writes it in the recorded pairs.
fn key_json(key: &str) -> Json {
    match Key::from(key) {
        Key::Int(i) => json!(i),
        Key::String(_) => json!(key),
    }
}

fn error_json(error: &Error) -> Json {
    match error {
        Error::Exception { class, code, .. } => json!({"class": class, "code": code}),
        Error::Php(error) => json!({"class": error.class, "code": 0}),
        Error::Unsupported(what) => json!({"class": "Unsupported", "code": 0, "what": what}),
    }
}

/// The locale argument a step gives as string, `{"name", "dependencies"}` or null.
fn locale_spec(spec: &Json) -> Option<Locale> {
    spec.as_object().map(|spec| {
        let dependencies = spec
            .get("dependencies")
            .filter(|d| !d.is_null())
            .map(strings);
        Locale::new(&string(&spec["name"]), dependencies)
    })
}

fn locale_argument<'a>(spec: &'a Json, locale: &'a Option<Locale>) -> LocaleArgument<'a> {
    match (spec, locale) {
        (_, Some(locale)) => LocaleArgument::Locale(locale),
        (Json::String(key), None) => LocaleArgument::Key(key),
        _ => LocaleArgument::None,
    }
}

fn create_service<'a>(localization: &'a Localization, spec: &Json) -> LanguageService<'a> {
    if let Some(user) = spec.get("user") {
        return localization.create_language_service_from_user_preferences(user.as_str());
    }
    let locale = locale_spec(spec);
    localization.create_language_service(locale_argument(spec, &locale))
}

fn arguments(step: &Json) -> Array {
    step["arguments"]
        .as_array()
        .map(|values| values.iter().map(php_value).collect())
        .unwrap_or_default()
}

fn optional(step: &Json, key: &str) -> Option<String> {
    step.get(key).and_then(Json::as_str).map(str::to_string)
}

fn labels_json(labels: &typo3_localization::Labels) -> Json {
    labels
        .iter()
        .map(|(key, label)| {
            let value = match label {
                Label::Text(text) => json!(text),
                Label::Plural(forms) => forms
                    .iter()
                    .map(|(index, text)| json!([index, text]))
                    .collect(),
            };
            json!([key_json(key), value])
        })
        .collect()
}

fn execute<'a>(
    localization: &'a Localization,
    step: &Json,
    services: &mut HashMap<String, LanguageService<'a>>,
) -> Result<Json, Error> {
    let op = step["op"].as_str().unwrap();
    let service_spec = step.get("service").cloned().unwrap_or(json!("default"));
    let mut fresh;
    let service: &mut LanguageService = match step.get("use").and_then(Json::as_str) {
        Some(name) => services
            .entry(name.to_string())
            .or_insert_with(|| create_service(localization, &service_spec)),
        None => {
            fresh = create_service(localization, &service_spec);
            &mut fresh
        }
    };
    let default = optional(step, "default");
    Ok(match op {
        "parsedData" => {
            let locale = locale_spec(&step["locale"]);
            let labels = localization.get_parsed_data(
                &string(&step["file"]),
                locale_argument(&step["locale"], &locale),
                step["renew"].as_bool().unwrap_or(false),
            )?;
            labels_json(&labels)
        }
        "sL" => json!(service.sl(&string(&step["input"]))?),
        "translate" => json!(service.translate(
            &string(&step["id"]),
            &string(&step["domain"]),
            &arguments(step),
            default.as_deref()
        )?),
        "label" => json!(service.label(
            &string(&step["reference"]),
            &arguments(step),
            default.as_deref()
        )?),
        "translateLabel" => {
            json!(service.translate_label(&php_value(&step["input"]), &string(&step["fallback"]))?)
        }
        "labelsFromResource" => service
            .labels_from_resource(&string(&step["file"]))?
            .into_iter()
            .map(|(key, label)| json!([key_json(&key), label]))
            .collect(),
        "overrideLabels" => {
            let Value::Array(labels) = php_value(&step["labels"]) else {
                panic!("labels")
            };
            service.override_labels(&string(&step["file"]), &labels);
            Json::Null
        }
        "createService" => {
            json!({"lang": service.lang, "name": service.locale().name(), "dependencies": service.locale().dependencies()})
        }
        "utility" => {
            let locale = locale_spec(&step["languageKey"]);
            let setup = match step.get("typoscript") {
                Some(Json::Array(pairs)) => Some(php_array(pairs)),
                _ => None,
            };
            let plugin_name = optional(step, "pluginName").unwrap_or_default();
            let request = step.get("typoscript").map(|_| TypoScriptRequest {
                setup: setup.as_ref(),
                plugin_name: &plugin_name,
            });
            let arguments = step["arguments"].as_array().map(|_| arguments(step));
            json!(extbase::translate(
                localization,
                &string(&step["key"]),
                step["extensionName"].as_str(),
                arguments.as_ref(),
                locale_argument(&step["languageKey"], &locale),
                request,
            )?)
        }
        "mapDomain" => json!(localization.map_domain_to_file_name(&string(&step["domain"]))),
        "isLabelReference" => json!(localization.is_label_reference(&string(&step["value"]))),
        "findDomains" => localization
            .find_label_resources_in_package(&string(&step["package"]))?
            .into_iter()
            .map(|(domain, file)| json!([key_json(&domain), file]))
            .collect(),
        "findDomainsByLocale" => localization
            .find_label_resources_in_package_grouped_by_locale(&string(&step["package"]))?
            .into_iter()
            .map(|(locale, domains)| {
                let domains: Json = domains
                    .into_iter()
                    .map(|(domain, file)| json!([key_json(&domain), file]))
                    .collect();
                json!([key_json(&locale), domains])
            })
            .collect(),
        "allLabelFiles" => localization
            .all_label_files_of_package(&string(&step["package"]), false)?
            .into_iter()
            .map(|(locale, files)| {
                let files: Json = files
                    .into_iter()
                    .enumerate()
                    .map(|(i, file)| json!([i, file]))
                    .collect();
                json!([key_json(&locale), files])
            })
            .collect(),
        "resolveFile" => json!(
            localization
                .resolve_file_reference(&string(&step["file"]), &string(&step["locale"]))?
        ),
        "overrides" => json!(
            localization.override_file_paths(&string(&step["file"]), &string(&step["locale"]))
        ),
        other => panic!("unknown op {other}"),
    })
}

#[test]
fn functional_oracle() {
    let oracle = fixture("functional-oracle.json");
    let mut failures = Vec::new();
    let mut total = 0;
    let mut per_op: HashMap<String, usize> = HashMap::new();
    for scenario in oracle["scenarios"].as_array().unwrap() {
        let name = string(&scenario["name"]);
        let localization = localization(&oracle["environment"], &scenario["configuration"]);
        let mut services = HashMap::new();
        for (index, step) in scenario["steps"].as_array().unwrap().iter().enumerate() {
            let mut actual = json!({});
            match execute(&localization, step, &mut services) {
                Ok(result) => actual["result"] = result,
                Err(error) => actual["error"] = error_json(&error),
            }
            actual["diagnostics"] = localization
                .take_diagnostics()
                .into_iter()
                .map(|w| {
                    json!([
                        if w.level == Level::Deprecated {
                            "Deprecated"
                        } else {
                            "Warning"
                        },
                        w.message
                    ])
                })
                .collect();
            let mut expected = json!({"diagnostics": step["diagnostics"]});
            for key in ["result", "error"] {
                if let Some(value) = step.get(key) {
                    expected[key] = value.clone();
                }
            }
            total += 1;
            *per_op
                .entry(step["op"].as_str().unwrap().to_string())
                .or_default() += 1;
            if actual != expected {
                let mut shown = step.clone();
                shown
                    .as_object_mut()
                    .unwrap()
                    .retain(|key, _| !["result", "error", "diagnostics"].contains(&key.as_str()));
                failures.push(format!(
                    "{name} #{index}: {shown}\n  expected {expected}\n  actual   {actual}"
                ));
            }
        }
    }
    for failure in failures.iter().take(25) {
        eprintln!("{failure}\n");
    }
    let mut ops: Vec<_> = per_op.into_iter().collect();
    ops.sort();
    eprintln!("{ops:?}");
    assert!(
        failures.is_empty(),
        "{} of {total} steps differ",
        failures.len()
    );
    eprintln!("{total} steps match");
}
