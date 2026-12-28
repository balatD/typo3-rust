//! Compares site matching, page routing, cHash validation and URI generation with upstream
//! results recorded on a real instance by
//! `Build/Scripts/rustFunctionalOracle.sh crates/routing/oracle/RoutingOracleTest.php`.
//!
//! PHP values are compared in the oracle's encoding: arrays as `{"a": [[key, value], ...]}`
//! (key order and key types included), exceptions by code (and class for code 0, message
//! for `RouteNotFoundException`).

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde_json::{Value as Json, json};
use typo3_core::Tca;
use typo3_database::{Connection, Row, Value as DatabaseValue};
use typo3_expression_language::ExpressionLanguage;
use typo3_page::{
    Context, DateTimeAspect, Field, Globals, Record, UserAspect, VisibilityAspect, WorkspaceAspect,
};
use typo3_routing::{
    CacheHashValidation, Configuration, Environment, Error, LimitToPagesEvaluator,
    NormalizedParams, PageArguments, PageRouter, Request, RouteTarget, SiteMatcher, UNSUPPORTED,
    UriType, validate_cache_hash,
};
use typo3_site::site::{ConditionError, InvalidSite};
use typo3_site::value::{Array, Key, Value};
use typo3_site::{Site, SiteLanguage, Sites};

const TIME: i64 = 1700000000;

fn fixture() -> Json {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/routing-oracle.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn database(environment: &Json, scenario: &Json) -> Connection {
    let connection = Connection::open_in_memory().unwrap();
    for statement in environment["schema"].as_array().unwrap() {
        connection
            .execute_batch(statement.as_str().unwrap())
            .unwrap();
    }
    for (table, rows) in scenario["database"].as_object().unwrap() {
        for row in rows.as_array().unwrap() {
            let row: Row = row
                .as_object()
                .unwrap()
                .iter()
                .map(|(column, value)| {
                    let value = match value {
                        Json::Null => DatabaseValue::Null,
                        Json::Number(n) if n.is_i64() => DatabaseValue::Int(n.as_i64().unwrap()),
                        Json::Number(n) => DatabaseValue::Float(n.as_f64().unwrap()),
                        Json::String(s) => DatabaseValue::Text(s.clone()),
                        other => panic!("unexpected column value {other}"),
                    };
                    (column.clone(), value)
                })
                .collect();
            connection.insert(table, &row).unwrap();
        }
    }
    connection
}

/// The oracle's encoding of a PHP value, decoded.
fn decode(value: &Json) -> Value {
    match value {
        Json::Null => Value::Null,
        Json::Bool(b) => Value::Bool(*b),
        Json::Number(n) if n.is_i64() => Value::Int(n.as_i64().unwrap()),
        Json::Number(n) => Value::Float(n.as_f64().unwrap()),
        Json::String(s) => Value::String(s.clone()),
        Json::Object(object) if object.contains_key("a") => Value::Array(
            object["a"]
                .as_array()
                .unwrap()
                .iter()
                .map(|pair| {
                    let key = match &pair[0] {
                        Json::Number(n) => Key::Int(n.as_i64().unwrap()),
                        key => Key::String(key.as_str().unwrap().to_string()),
                    };
                    (key, decode(&pair[1]))
                })
                .collect(),
        ),
        Json::Object(object) if object.contains_key("float") => {
            Value::Float(object["float"].as_str().unwrap().parse().unwrap())
        }
        other => panic!("cannot decode {other}"),
    }
}

fn encode(value: &Value) -> Json {
    match value {
        Value::Null => Json::Null,
        Value::Bool(b) => json!(b),
        Value::Int(i) => json!(i),
        Value::Float(f) => json!({ "float": typo3_site::value::float_export(*f) }),
        Value::String(s) => json!(s),
        Value::Array(array) | Value::Object(array) => json!({
            "a": array
                .iter()
                .map(|(key, value)| {
                    let key = match key {
                        Key::Int(i) => json!(i),
                        Key::String(s) => json!(s),
                    };
                    json!([key, encode(value)])
                })
                .collect::<Vec<_>>()
        }),
    }
}

fn array(value: &Json) -> Array {
    match decode(value) {
        Value::Array(array) => array,
        other => panic!("not an array: {other:?}"),
    }
}

fn site(identifier: &str, root_page_id: i64, configuration: Array, conditions: &Json) -> Site {
    let mut evaluate = |condition: &str| -> Result<bool, ConditionError> {
        match &conditions[condition] {
            Json::Bool(verdict) => Ok(*verdict),
            _ => Err(ConditionError::Syntax),
        }
    };
    Site::new(
        identifier,
        root_page_id,
        configuration,
        None,
        None,
        None,
        &mut evaluate,
    )
    .unwrap()
}

fn sites(group: &Json) -> Sites {
    let mut sites = Sites::default();
    for recorded in group["sites"].as_array().unwrap() {
        let identifier = recorded["identifier"].as_str().unwrap();
        sites.sites.insert(
            identifier.to_string(),
            site(
                identifier,
                recorded["rootPageId"].as_i64().unwrap(),
                array(&recorded["configuration"]),
                &recorded["conditions"],
            ),
        );
    }
    for recorded in group["invalidSites"].as_array().unwrap() {
        let identifier = recorded["identifier"].as_str().unwrap().to_string();
        sites.invalid_sites.insert(
            identifier.clone(),
            InvalidSite {
                identifier,
                root_page_id: recorded["rootPageId"].as_i64(),
                r#type: String::new(),
                code: 0,
                message: String::new(),
                field: None,
            },
        );
    }
    sites
}

/// The site a case routes with: its route enhancers replaced by the case's.
fn site_for(site: &Site, overrides: &Array, group: &Json) -> Option<Site> {
    let enhancers = overrides.get(site.identifier.as_str())?;
    let mut configuration = site.raw_configuration.clone();
    configuration.insert("routeEnhancers", enhancers.clone());
    let conditions = group["sites"]
        .as_array()
        .unwrap()
        .iter()
        .find(|recorded| recorded["identifier"] == json!(site.identifier))
        .map(|recorded| recorded["conditions"].clone())
        .unwrap_or(Json::Null);
    Some(self::site(
        &site.identifier,
        site.root_page_id,
        configuration,
        &conditions,
    ))
}

fn context(spec: &Json) -> Context {
    Context {
        date: DateTimeAspect { timestamp: TIME },
        visibility: VisibilityAspect {
            include_hidden_pages: spec["hiddenPages"].as_bool().unwrap_or(false),
            ..VisibilityAspect::default()
        },
        workspace: WorkspaceAspect {
            id: spec["workspace"].as_i64().unwrap_or(0),
        },
        frontend_user: UserAspect {
            group_ids: vec![0, -1],
        },
        ..Context::default()
    }
}

fn configuration(group: &Json) -> Configuration {
    let recorded = &group["configuration"];
    Configuration {
        encryption_key: recorded["encryptionKey"].as_str().unwrap().to_string(),
        cache_hash: array(&recorded["cacheHash"]),
        page_not_found_on_cache_hash_error: recorded["pageNotFoundOnCHashError"].as_bool().unwrap(),
        allow_insecure_site_resolution_by_query_parameters:
            recorded["allowInsecureSiteResolutionByQueryParameters"]
                .as_bool()
                .unwrap(),
    }
}

fn php_value(field: &Field) -> typo3_php::Value {
    match field {
        Field::Null => typo3_php::Value::Null,
        Field::Bool(b) => typo3_php::Value::from(*b),
        Field::Int(i) => typo3_php::Value::from(*i),
        Field::Float(f) => typo3_php::Value::from(*f),
        Field::Text(s) => typo3_php::Value::from(s.as_str()),
        Field::Array(record) => {
            let mut array = typo3_php::Array::new();
            for (key, value) in record.iter() {
                array.insert(key.as_str(), php_value(value));
            }
            typo3_php::Value::from(array)
        }
        Field::Page(record) => php_value(&Field::Array((**record).clone())),
    }
}

/// `limitToPages` expressions with the `page` variable; others are unknown and fail.
fn evaluate_limitation(
    expression: &str,
    page: &Record,
    _site: &Site,
    _language: &SiteLanguage,
) -> Result<bool, Error> {
    let mut variables = typo3_php::Array::new();
    variables.insert("page", php_value(&Field::Array(page.clone())));
    ExpressionLanguage::new()
        .evaluate(expression, &variables)
        .map(|value| value.to_bool())
        .map_err(|_| Error::new("Exception", 0, "expression failed"))
}

fn remove(case: &mut Json, keys: &[&str]) {
    if let Some(case) = case.as_object_mut() {
        for key in keys {
            case.remove(*key);
        }
    }
}

fn exception(error: &Error) -> Json {
    json!({ "exception": { "class": error.class, "code": error.code, "message": error.message } })
}

/// Exceptions compare by code, by class for code 0 and with the message for routing errors.
fn comparable(value: &Json) -> Json {
    let Some(exception) = value.get("exception") else {
        return value.clone();
    };
    let code = exception["code"].as_i64().unwrap();
    let class = exception["class"].as_str().unwrap();
    let mut result = json!({ "code": code });
    if code == 0 {
        result["class"] = json!(class);
    }
    if class == "TYPO3\\CMS\\Core\\Routing\\RouteNotFoundException" {
        result["message"] = exception["message"].clone();
    }
    json!({ "exception": result })
}

fn arguments_json(arguments: &PageArguments, validation: Json) -> Json {
    json!({
        "pageId": arguments.page_id(),
        "pageType": arguments.page_type(),
        "dirty": arguments.are_dirty(),
        "arguments": encode(&Value::Array(arguments.arguments().clone())),
        "routeArguments": encode(&Value::Array(arguments.route_arguments().clone())),
        "staticArguments": encode(&Value::Array(arguments.static_arguments().clone())),
        "dynamicArguments": encode(&Value::Array(arguments.dynamic_arguments().clone())),
        "queryArguments": encode(&Value::Array(arguments.query_arguments().clone())),
        "cHash": validation,
    })
}

fn validation_json(validation: Result<CacheHashValidation, Error>) -> Json {
    match validation {
        Ok(CacheHashValidation::Valid) => json!("valid"),
        Ok(CacheHashValidation::CachingDisabled) => json!("cachingDisabled"),
        Ok(CacheHashValidation::Redirect { location }) => {
            json!({ "redirect": location.to_string() })
        }
        Ok(CacheHashValidation::ComparisonFailed) => json!({ "notFound": "cache_hash.comparison" }),
        Ok(CacheHashValidation::Empty) => json!({ "notFound": "cache_hash.empty" }),
        Err(error) => exception(&error),
    }
}

struct Run<'a> {
    group: &'a Json,
    sites: &'a Sites,
    connection: &'a Connection,
    tca: &'a Tca,
    configuration: &'a Configuration,
    globals: Globals,
    normalized_params: NormalizedParams,
    limit_to_pages: Option<&'a LimitToPagesEvaluator<'a>>,
}

impl Run<'_> {
    fn environment<'e>(&'e self, context: &'e Context) -> Environment<'e> {
        Environment {
            connection: self.connection,
            tca: self.tca,
            sites: self.sites,
            context,
            globals: self.globals,
            configuration: self.configuration,
            limit_to_pages: self.limit_to_pages,
        }
    }

    /// The recorded case with the Rust results in place of the upstream ones.
    fn run(&self, case: &Json) -> Json {
        let context = context(&case["context"]);
        let environment = self.environment(&context);
        let overrides = case
            .get("overrides")
            .and_then(Json::as_u64)
            .map(|index| array(&self.group["overrides"][index as usize]))
            .unwrap_or_default();
        let mut actual = case.clone();
        match case["kind"].as_str().unwrap() {
            "match" => {
                let mut request = match Request::get(case["url"].as_str().unwrap()) {
                    Ok(request) => request,
                    Err(error) => {
                        actual["site"] = exception(&error);
                        remove(&mut actual, &["queryParams", "router"]);
                        return actual;
                    }
                };
                actual["queryParams"] = encode(&Value::Array(request.query_params.clone()));
                request.normalized_params = Some(self.normalized_params.clone());
                let result = match SiteMatcher::new(environment).match_request(&request) {
                    Ok(result) => result,
                    Err(error) => {
                        actual["site"] = exception(&error);
                        remove(&mut actual, &["router"]);
                        return actual;
                    }
                };
                actual["site"] = json!({
                    "identifier": result.site.map(|site| site.identifier.clone()),
                    "language": result.language.as_ref().map(|language| language.language_id),
                    "tail": result.tail,
                    "uri": result.uri.to_string(),
                });
                let (Some(site), Some(_)) = (result.site, &result.language) else {
                    if let Some(map) = actual.as_object_mut() {
                        map.remove("router");
                    }
                    return actual;
                };
                let overridden = site_for(site, &overrides, self.group);
                let site = overridden.as_ref().unwrap_or(site);
                let router = PageRouter::new(environment, site, context.clone());
                actual["router"] =
                    match router.and_then(|router| router.match_request(&request, &result)) {
                        Ok(arguments) => {
                            let validation =
                                validate_cache_hash(&arguments, &request.uri, self.configuration);
                            arguments_json(&arguments, validation_json(validation))
                        }
                        Err(error) => exception(&error),
                    };
            }
            "generate" => {
                let page_id = case["pageId"].as_i64().unwrap();
                let site = if let Some(identifier) = case["siteBy"].as_str() {
                    self.sites.by_identifier(identifier).map_err(Error::from)
                } else {
                    environment
                        .find_site_by_page_id(page_id, "")
                        .and_then(|site| site)
                };
                let site = match site {
                    Ok(site) => site,
                    Err(error) => {
                        actual["site"] = Json::Null;
                        actual["result"] = exception(&error);
                        return actual;
                    }
                };
                actual["site"] = json!(site.identifier);
                let overridden = site_for(site, &overrides, self.group);
                let site = overridden.as_ref().unwrap_or(site);
                let uri_type = if case["type"] == json!("absolute") {
                    UriType::AbsolutePath
                } else {
                    UriType::AbsoluteUrl
                };
                let router = PageRouter::new(environment, site, context.clone());
                actual["result"] = match router.and_then(|router| {
                    router.generate_uri(
                        &RouteTarget::PageId(page_id),
                        &array(&case["parameters"]),
                        None,
                        case["fragment"].as_str().unwrap(),
                        uri_type,
                    )
                }) {
                    Ok(uri) => json!({ "uri": uri.to_string() }),
                    Err(error) => exception(&error),
                };
            }
            kind => panic!("unknown case kind {kind}"),
        }
        actual
    }
}

/// The first place where `actual` differs from `expected`.
fn difference(expected: &Json, actual: &Json, path: &str) -> Option<String> {
    match (expected, actual) {
        (Json::Object(e), Json::Object(a)) => e
            .iter()
            .find_map(|(key, value)| {
                difference(
                    value,
                    a.get(key).unwrap_or(&Json::Null),
                    &format!("{path}/{key}"),
                )
            })
            .or_else(|| {
                a.keys()
                    .find(|key| !e.contains_key(*key))
                    .map(|key| format!("{path}/{key}: unexpected {}", a[key]))
            }),
        (Json::Array(e), Json::Array(a)) => e
            .iter()
            .zip(a)
            .enumerate()
            .find_map(|(index, (e, a))| difference(e, a, &format!("{path}/{index}")))
            .or_else(|| {
                (e.len() != a.len())
                    .then(|| format!("{path}: expected {expected}, actual {actual}"))
            }),
        _ if expected != actual => Some(format!("{path}: expected {expected}, actual {actual}")),
        _ => None,
    }
}

fn normalize(case: &Json) -> Json {
    let mut case = case.clone();
    for key in ["site", "router", "result"] {
        if let Some(value) = case.get(key).cloned() {
            case[key] = comparable(&value);
        }
    }
    case
}

/// The enhancer and aspect types of the route enhancers a case routes with.
fn components(case: &Json, group: &Json) -> Vec<String> {
    let mut components = Vec::new();
    let Some(index) = case.get("overrides").and_then(Json::as_u64) else {
        return components;
    };
    let overrides = array(&group["overrides"][index as usize]);
    let Some(Value::Array(enhancers)) = overrides.values().next() else {
        return components;
    };
    for enhancer in enhancers.values() {
        let kind = |value: Option<&Value>| value.map(Value::to_php_string).unwrap_or_default();
        components.push(format!("enhancer {}", kind(enhancer.get("type"))));
        if let Some(Value::Array(aspects)) = enhancer.get("aspects") {
            for aspect in aspects.values() {
                components.push(format!("aspect {}", kind(aspect.get("type"))));
            }
        }
    }
    components.sort();
    components.dedup();
    components
}

/// Pass or fail of a case per area: site matching, page routing, cHash validation, URI
/// generation and the enhancers and aspects involved.
fn areas(case: &Json, actual: &Json, group: &Json) -> Vec<(String, bool)> {
    let (expected, actual) = (normalize(case), normalize(actual));
    let same = |key: &str| difference(&expected[key], &actual[key], "").is_none();
    let mut areas = Vec::new();
    let kind = case["kind"].as_str().unwrap();
    if kind == "match" {
        areas.push((
            "site matching".to_string(),
            same("site") && same("queryParams"),
        ));
        if let Some(router) = case.get("router") {
            let mut expected_router = expected["router"].clone();
            let mut actual_router = actual["router"].clone();
            if let Some(cache_hash) = router.get("cHash") {
                areas.push((
                    "cHash validation".to_string(),
                    difference(cache_hash, &actual_router["cHash"], "").is_none(),
                ));
                remove(&mut expected_router, &["cHash"]);
                remove(&mut actual_router, &["cHash"]);
            }
            areas.push((
                "page routing".to_string(),
                difference(&expected_router, &actual_router, "").is_none(),
            ));
        }
    } else {
        let generated = case["result"]
            .get("uri")
            .is_some_and(|uri| uri.as_str().is_some_and(|uri| uri.contains("cHash=")));
        let passed = same("site") && same("result");
        areas.push(("URI generation".to_string(), passed));
        if generated {
            areas.push(("cHash generation".to_string(), passed));
        }
    }
    let passed = difference(&expected, &actual, "").is_none();
    for component in components(case, group) {
        areas.push((format!("{component} ({kind})"), passed));
    }
    areas
}

/// Replays every recorded case and passes on where it was recorded, the case and the answer.
fn replay(
    limit_to_pages: Option<&LimitToPagesEvaluator<'_>>,
    mut compare: impl FnMut(&str, &Json, &Json, &Json),
) {
    let oracle = fixture();
    let environment = &oracle["environment"];
    let tca = Tca::new(environment["tca"].as_object().unwrap().clone());
    for (name, scenario) in oracle["scenarios"].as_object().unwrap() {
        let connection = database(environment, scenario);
        let normalized_params = NormalizedParams {
            script_name: scenario["normalizedParams"]["scriptName"]
                .as_str()
                .unwrap()
                .to_string(),
            site_path: scenario["normalizedParams"]["sitePath"]
                .as_str()
                .unwrap()
                .to_string(),
        };
        for group in scenario["groups"].as_array().unwrap() {
            let sites = sites(group);
            let configuration = configuration(group);
            let globals = Globals {
                sim_exec_time: scenario["globals"]["simExecTime"].as_i64().unwrap(),
                sim_access_time: scenario["globals"]["simAccessTime"].as_i64().unwrap(),
                enable_mount_pids: scenario["globals"]["enableMountPids"].as_bool().unwrap(),
                hide_pages_if_not_translated_by_default: group["hidePagesIfNotTranslatedByDefault"]
                    .as_bool()
                    .unwrap(),
            };
            let run = Run {
                group,
                sites: &sites,
                connection: &connection,
                tca: &tca,
                configuration: &configuration,
                globals,
                normalized_params: normalized_params.clone(),
                limit_to_pages,
            };
            let place = format!("{name} / {}", group["name"].as_str().unwrap());
            for case in group["cases"].as_array().unwrap() {
                compare(&place, group, case, &run.run(case));
            }
        }
    }
}

#[test]
fn routing_matches_upstream() {
    let mut totals: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut failures = Vec::new();
    replay(Some(&evaluate_limitation), |place, group, case, actual| {
        for (area, passed) in areas(case, actual, group) {
            let total = totals.entry(area).or_default();
            total.0 += 1;
            total.1 += usize::from(passed);
        }
        match difference(&normalize(case), &normalize(actual), "") {
            None => {}
            Some(difference) => failures.push(format!(
                "{place} / {}: {difference}{}",
                case.get("url").or(case.get("pageId")).unwrap(),
                if std::env::var_os("ORACLE_VERBOSE").is_some() {
                    format!(
                        "\n  actual: {}",
                        json!([
                            actual.get("site"),
                            actual.get("router"),
                            actual.get("result")
                        ])
                    )
                } else {
                    String::new()
                }
            )),
        }
    });
    let summary: Vec<String> = totals
        .iter()
        .map(|(area, (total, passed))| format!("{area}: {passed}/{total}"))
        .collect();
    println!("{}", summary.join("\n"));
    assert!(
        failures.is_empty(),
        "{} cases differ from upstream ({}):\n{}",
        failures.len(),
        summary.join(", "),
        failures
            .iter()
            .take(
                std::env::var("ORACLE_LIMIT")
                    .ok()
                    .and_then(|limit| limit.parse().ok())
                    .unwrap_or(60)
            )
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}

/// Without an evaluator an expression in `limitToPages` is refused, never skipped.
#[test]
fn expressions_without_an_evaluator_are_refused() {
    let (mut refused, mut failures) = (0, Vec::new());
    replay(None, |place, _, case, actual| {
        let answers = [&actual["router"], &actual["result"]];
        if answers
            .iter()
            .any(|answer| answer["exception"]["class"] == UNSUPPORTED)
        {
            refused += 1;
        } else if let Some(difference) = difference(&normalize(case), &normalize(actual), "") {
            failures.push(format!("{place}: {difference}"));
        }
    });
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert!(refused > 0);
}
