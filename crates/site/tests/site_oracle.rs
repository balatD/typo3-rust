//! Compares sets, settings and site configuration with upstream results recorded on real
//! instances by `Build/Scripts/rustFunctionalOracle.sh crates/site/oracle/SiteOracleTest.php`.

mod common;

use std::collections::HashMap;

use common::{
    assert_no_failures, context, decode, encode, error_json, expected_error, first_difference,
    fixture, key_json, string,
};
use serde_json::{Value as Json, json};
use typo3_site::set::{InvalidSet, SetDefinition, SetRegistry};
use typo3_site::settings::{Category, SettingDefinition, SettingsType};
use typo3_site::site::{ConditionError, InvalidSite, Site, SiteConfiguration, compose_settings};
use typo3_site::uri::Uri;
use typo3_site::{SiteSettings, Sites, Value};

fn registry(oracle: &Json) -> SetRegistry {
    SetRegistry::new(&context(&oracle["environment"], &Json::Null, None)).unwrap()
}

fn definition(definition: &SettingDefinition) -> Json {
    json!({
        "key": definition.key,
        "type": definition.r#type,
        "default": encode(&definition.default),
        "label": definition.label,
        "description": definition.description,
        "readonly": definition.readonly,
        "enum": encode(&Value::Array(definition.r#enum.clone())),
        "category": definition.category,
        "tags": encode(&Value::Array(definition.tags.clone())),
        "options": encode(&Value::Array(definition.options.clone())),
    })
}

fn list(items: &[String]) -> Json {
    Json::Array(
        items
            .iter()
            .enumerate()
            .map(|(index, item)| json!([index, item]))
            .collect(),
    )
}

fn set(key: &str, set: &SetDefinition) -> Json {
    json!({
        "key": key,
        "name": set.name,
        "label": set.label,
        "dependencies": list(&set.dependencies),
        "optionalDependencies": list(&set.optional_dependencies),
        "settingsDefinitions": set.settings_definitions.iter().map(definition).collect::<Vec<_>>(),
        "categoryDefinitions": set.category_definitions.iter().map(|category| json!({
            "key": category.key,
            "label": category.label,
            "description": category.description,
            "icon": category.icon,
            "parent": category.parent,
        })).collect::<Vec<_>>(),
        "typoscript": set.typoscript,
        "pagets": set.pagets,
        "settings": encode(&Value::Array(set.settings.clone())),
        "hidden": set.hidden,
        "routeEnhancers": encode(&Value::Array(set.route_enhancers.clone())),
    })
}

fn invalid_set(key: &str, set: &InvalidSet) -> Json {
    json!({ "key": key, "name": set.name, "error": set.error.value(), "context": set.context })
}

fn expected_invalid_set(set: &Json) -> Json {
    let mut set = set.clone();
    let context = string(&set["context"]);
    if let Some((prefix, _)) = context
        .split_once("\": ")
        .filter(|_| context.starts_with("Failed to parse set definition"))
    {
        set["context"] = json!(prefix);
    }
    set
}

fn category_json(category: &Category<'_>) -> Json {
    json!({
        "key": category.key,
        "label": category.label,
        "description": category.description,
        "icon": category.icon,
        "settings": category.settings.iter().map(|definition| definition.key.clone()).collect::<Vec<_>>(),
        "categories": category.categories.iter().map(category_json).collect::<Vec<_>>(),
    })
}

fn settings(settings: &SiteSettings) -> Json {
    json!({
        "identifiers": settings.identifiers().iter().map(key_json).collect::<Vec<_>>(),
        "map": encode(&Value::Array(settings.map().clone())),
        "tree": encode(&Value::Array(settings.all().clone())),
        "flat": encode(&Value::Array(settings.all_flat())),
        "isEmpty": settings.is_empty(),
    })
}

#[test]
fn sets_match_upstream() {
    let oracle = fixture("site-oracle.json");
    let registry = registry(&oracle);
    let sets = &oracle["sets"];
    let mut failures = Vec::new();

    let all: Vec<Json> = registry
        .all_sets()
        .iter()
        .map(|(key, definition)| set(key, definition))
        .collect();
    if let Some(difference) = first_difference(&sets["all"], &Json::Array(all), "") {
        failures.push(format!("getAllSets(): {difference}"));
    }
    let invalid: Vec<Json> = registry
        .invalid_sets()
        .iter()
        .map(|(key, set)| invalid_set(key, set))
        .collect();
    let expected: Vec<Json> = sets["invalid"]
        .as_array()
        .unwrap()
        .iter()
        .map(expected_invalid_set)
        .collect();
    if let Some(difference) = first_difference(&Json::Array(expected), &Json::Array(invalid), "") {
        failures.push(format!("getInvalidSets(): {difference}"));
    }

    let names = |query: &Json| -> Vec<String> {
        query["names"]
            .as_array()
            .unwrap()
            .iter()
            .map(string)
            .collect()
    };
    for query in sets["queries"].as_array().unwrap() {
        let names = names(query);
        let actual = json!({
            "names": names,
            "result": registry.get_sets(&names).iter().map(|set| set.name.clone()).collect::<Vec<_>>(),
            "hasSet": names.iter().map(|name| registry.has_set(name)).collect::<Vec<_>>(),
        });
        if let Some(difference) = first_difference(query, &actual, "") {
            failures.push(format!("getSets({names:?}): {difference}"));
        }
    }
    for query in sets["categories"].as_array().unwrap() {
        let names = names(query);
        let actual = match registry.categories(&names) {
            Ok(categories) => {
                json!({ "names": names, "result": categories.iter().map(category_json).collect::<Vec<_>>() })
            }
            Err(error) => json!({ "names": names, "error": error_json(&error) }),
        };
        let mut expected = query.clone();
        if let Some(error) = query.get("error") {
            expected["error"] = expected_error(error);
        }
        if let Some(difference) = first_difference(&expected, &actual, "") {
            failures.push(format!("getCategories({names:?}): {difference}"));
        }
    }
    let total = 2
        + sets["queries"].as_array().unwrap().len()
        + sets["categories"].as_array().unwrap().len();
    assert_no_failures(&failures, total, "set registry results");
}

#[test]
fn settings_compositions_match_upstream() {
    let oracle = fixture("site-oracle.json");
    let registry = registry(&oracle);
    let cases = oracle["sets"]["settings"].as_array().unwrap();
    let mut failures = Vec::new();
    for case in cases {
        let name = string(&case["name"]);
        let Value::Array(raw) = decode(&case["raw"]) else {
            panic!("{name}: raw settings are no array");
        };
        let sets: Vec<String> = case["sets"]
            .as_array()
            .unwrap()
            .iter()
            .map(string)
            .collect();
        let mut actual = json!({ "name": name, "raw": case["raw"], "sets": case["sets"] });
        let mut expected = case.clone();
        match compose_settings(&registry, &raw, &sets) {
            Ok(composed) => {
                for (key, value) in settings(&composed).as_object().unwrap() {
                    actual[key] = value.clone();
                }
            }
            Err(error) => actual["error"] = error_json(&error),
        }
        if let Some(error) = case.get("error") {
            expected["error"] = expected_error(error);
        }
        if let Some(difference) = first_difference(&expected, &actual, "") {
            failures.push(format!("{name}: {difference}"));
        }
    }
    assert_no_failures(&failures, cases.len(), "settings compositions");
}

fn uri(uri: &Uri) -> Json {
    json!({
        "string": uri.to_string(),
        "scheme": uri.scheme,
        "userInfo": uri.user_info,
        "host": uri.host,
        "port": uri.port(),
        "path": uri.path,
        "query": uri.query,
        "fragment": uri.fragment,
    })
}

fn site_json(site: &Site, registry: &SetRegistry) -> Json {
    let typoscript = site.typoscript_site(registry);
    json!({
        "identifier": site.identifier,
        "rootPageId": site.root_page_id,
        "base": uri(&site.base),
        "configuration": encode(&Value::Array(site.configuration.clone())),
        "rawConfiguration": encode(&Value::Array(site.raw_configuration.clone())),
        "sets": site.sets,
        "invalidSets": site.invalid_sets.iter().map(|(key, set)| invalid_set(key, set)).collect::<Vec<_>>(),
        "settings": settings(&site.settings),
        "typoscript": site.typoscript.as_ref().map(|files| json!({ "setup": files.setup, "constants": files.constants })),
        "tsconfig": site.page_tsconfig,
        "isTypoScriptRoot": site.is_typoscript_root(),
        "defaultLanguage": site.default_language().map(|language| language.language_id),
        "enabledLanguages": site.enabled_languages().map(|language| language.language_id).collect::<Vec<_>>(),
        "languages": site.languages.values().map(|language| json!({
            "id": language.language_id,
            "array": encode(&Value::Array(language.to_array())),
            "base": uri(&language.base),
            "localeName": language.locale.name(),
            "script": language.locale.language_script_code(),
            "country": language.locale.country_code(),
        })).collect::<Vec<_>>(),
        "typoscriptSite": {
            "identifier": typoscript.identifier,
            "websiteTitle": typoscript.website_title,
            "isTypoScriptRoot": typoscript.is_typoscript_root,
            "sets": typoscript.sets.iter().map(|set| json!({ "name": set.name, "typoscript": set.typoscript })).collect::<Vec<_>>(),
            "settings": typoscript.settings.iter().map(|(name, value)| json!([name, value])).collect::<Vec<_>>(),
            "constants": typoscript.constants,
            "setup": typoscript.setup,
        },
    })
}

fn invalid_site(site: &InvalidSite) -> Json {
    json!({
        "identifier": site.identifier,
        "rootPageId": site.root_page_id,
        "type": site.r#type,
        "code": site.code,
        "message": common::comparable_message(&site.r#type, site.code, &site.message),
        "field": site.field,
    })
}

fn expected_invalid_site(site: &Json) -> Json {
    let mut site = site.clone();
    let message = common::comparable_message(
        &string(&site["type"]),
        site["code"].as_i64().unwrap(),
        &string(&site["message"]),
    );
    site["message"] = json!(message);
    site
}

/// `SiteFinder` lookups for the queries upstream answered.
fn lookups(sites: &Sites, queries: &[Json]) -> Json {
    let answer = |query: &Json, result: Result<&Site, typo3_site::Error>| {
        let mut answer = query.as_object().unwrap().clone();
        answer.remove("site");
        answer.remove("error");
        match result {
            Ok(site) => answer.insert("site".into(), json!(site.identifier)),
            Err(error) => answer.insert(
                "error".into(),
                json!({ "class": error.class, "code": error.code, "message": error.message }),
            ),
        };
        Json::Object(answer)
    };
    queries
        .iter()
        .map(|query| {
            if let Some(identifier) = query.get("identifier") {
                answer(query, sites.by_identifier(identifier.as_str().unwrap()))
            } else if let Some(root_page_id) = query.get("rootPageId") {
                answer(query, sites.by_root_page_id(root_page_id.as_i64().unwrap()))
            } else {
                let root_line: Vec<i64> = query["rootLine"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|uid| uid.as_i64().unwrap())
                    .collect();
                answer(
                    query,
                    sites.by_page_id(query["pageId"].as_i64().unwrap(), &root_line),
                )
            }
        })
        .collect()
}

#[test]
fn site_configurations_match_upstream() {
    let oracle = fixture("site-oracle.json");
    let registry = registry(&oracle);
    let scenarios = oracle["sites"].as_object().unwrap();
    let mut failures = Vec::new();
    for (name, scenario) in scenarios {
        let directory = tempfile::tempdir().unwrap();
        for (file, content) in scenario["files"].as_object().unwrap() {
            let path = directory.path().join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, content.as_str().unwrap()).unwrap();
        }
        let context = context(
            &oracle["environment"],
            &scenario["env"],
            Some(directory.path().to_path_buf()),
        );
        let verdicts: HashMap<String, Json> = scenario["conditions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|pair| (string(&pair[0]), pair[1].clone()))
            .collect();
        let mut unknown = Vec::new();
        let mut evaluate = |condition: &str| -> Result<bool, ConditionError> {
            match verdicts.get(condition) {
                Some(Json::Bool(verdict)) => Ok(*verdict),
                Some(Json::String(verdict)) if verdict == "syntax-error" => {
                    Err(ConditionError::Syntax)
                }
                Some(error) => Err(ConditionError::Other(typo3_site::Error::new(
                    "RuntimeException",
                    error["code"].as_i64().unwrap_or(0),
                    string(&error["message"]),
                ))),
                None => {
                    unknown.push(condition.to_string());
                    Ok(false)
                }
            }
        };
        let configuration = SiteConfiguration {
            context: &context,
            registry: &registry,
        };
        let actual = match configuration.resolve(&mut evaluate) {
            Ok(sites) => json!({
                "sites": sites.sites.values().map(|site| site_json(site, &registry)).collect::<Vec<_>>(),
                "invalidSites": sites.invalid_sites.values().map(invalid_site).collect::<Vec<_>>(),
                "lookups": lookups(&sites, scenario["lookups"].as_array().unwrap()),
            }),
            Err(error) => json!({ "error": error_json(&error) }),
        };
        let expected = match scenario.get("error") {
            Some(error) => json!({ "error": expected_error(error) }),
            None => json!({
                "sites": scenario["sites"],
                "invalidSites": scenario["invalidSites"].as_array().unwrap().iter().map(expected_invalid_site).collect::<Vec<_>>(),
                "lookups": scenario["lookups"],
            }),
        };
        if !unknown.is_empty() {
            failures.push(format!(
                "{name}: conditions upstream never evaluated: {unknown:?}"
            ));
        }
        if let Some(difference) = first_difference(&expected, &actual, "") {
            failures.push(format!("{name}: {difference}"));
        }
    }
    assert_no_failures(&failures, scenarios.len(), "site scenarios");
}

#[test]
fn settings_types_match_upstream() {
    let oracle = fixture("site-oracle.json");
    let cases = oracle["sets"]["types"].as_array().unwrap();
    let mut failures = Vec::new();
    for case in cases {
        let type_name = string(&case["type"]);
        let Value::Array(options) = decode(&case["options"]) else {
            panic!("options are no array");
        };
        let definition = SettingDefinition {
            key: "oracle.type".to_string(),
            r#type: type_name.clone(),
            default: decode(&case["default"]),
            label: "Type".to_string(),
            description: None,
            readonly: false,
            r#enum: Default::default(),
            category: None,
            tags: Default::default(),
            options,
        };
        let settings_type = SettingsType::get(&type_name).unwrap();
        let value = decode(&case["value"]);
        let valid = settings_type.validate(&value, &definition);
        let actual = json!({
            "type": type_name,
            "default": case["default"],
            "options": case["options"],
            "value": case["value"],
            "valid": valid,
            "transformed": if valid { encode(&settings_type.transform_value(&value, &definition)) } else { Json::Null },
        });
        if let Some(difference) = first_difference(case, &actual, "") {
            failures.push(format!(
                "{type_name} {} {}: {difference}",
                case["options"], case["value"]
            ));
        }
    }
    assert_no_failures(&failures, cases.len(), "setting type checks");
}
