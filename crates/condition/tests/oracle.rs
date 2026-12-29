//! Compares the resolver and the condition matcher with upstream results recorded on real
//! instances by `Build/Scripts/rustFunctionalOracle.sh crates/condition/oracle/ConditionOracleTest.php`.

use std::rc::Rc;

use serde_json::{Value as Json, json};
use typo3_condition::objects::{
    Aspects, Context, DateTimeAspect, FrontendUser, LanguageAspect, NormalizedParams, PlainObject,
    Request, RequestWrapper, SiteObject, UserAspect, VisibilityAspect, WorkspaceAspect,
    page_arguments, to_site_array,
};
use typo3_condition::typo3_php::datetime::{DateTime, TimeZone};
use typo3_condition::typo3_php::{Array, Key, Value};
use typo3_condition::typo3_site::site::compose_settings;
use typo3_condition::typo3_site::{SetRegistry, Site};
use typo3_condition::{ConditionMatcher, Environment, Exception, Resolver, site_evaluator};

fn bytes(json: &Json) -> Vec<u8> {
    match json[0].as_str().unwrap() {
        "string" => json[1].as_str().unwrap().as_bytes().to_vec(),
        "bytes" => {
            let hex = json[1].as_str().unwrap();
            (0..hex.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
                .collect()
        }
        other => panic!("not a string: {other}"),
    }
}

fn decode(json: &Json) -> Value {
    match json[0].as_str().unwrap() {
        "null" => Value::Null,
        "bool" => Value::Bool(json[1].as_bool().unwrap()),
        "int" => Value::Int(json[1].as_i64().unwrap()),
        "float" => Value::Float(parse_float(json[1].as_str().unwrap())),
        "string" | "bytes" => Value::String(bytes(json)),
        "array" => Value::Array(decode_array(json)),
        "object" if json[1] == "stdClass" => {
            Value::object(PlainObject::std_class(decode_array(&json[3])))
        }
        other => panic!("cannot decode {other}"),
    }
}

fn decode_array(json: &Json) -> Array {
    if json[0] != "array" {
        panic!("not an array: {json}");
    }
    json[1]
        .as_array()
        .unwrap()
        .iter()
        .map(|pair| {
            let key = match &pair[0] {
                Json::Number(n) => Key::Int(n.as_i64().unwrap()),
                Json::String(s) => Key::String(s.as_bytes().to_vec()),
                other => panic!("bad key {other}"),
            };
            (key, decode(&pair[1]))
        })
        .collect()
}

fn parse_float(text: &str) -> f64 {
    match text {
        "INF" => f64::INFINITY,
        "-INF" => f64::NEG_INFINITY,
        "NAN" => f64::NAN,
        _ => text.parse().unwrap(),
    }
}

fn encode_bytes(bytes: &[u8]) -> Json {
    match std::str::from_utf8(bytes) {
        Ok(s) => json!(["string", s]),
        Err(_) => json!([
            "bytes",
            bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()
        ]),
    }
}

fn encode(value: &Value) -> Json {
    match value {
        Value::Null => json!(["null"]),
        Value::Bool(b) => json!(["bool", b]),
        Value::Int(i) => json!(["int", i]),
        Value::Float(f) => json!(["float", format!("{f:?}")]),
        Value::String(s) => encode_bytes(s),
        Value::Array(array) => json!([
            "array",
            array
                .iter()
                .map(|(key, value)| {
                    let key = match key {
                        Key::Int(i) => json!(i),
                        Key::String(s) => encode_bytes(s)[1].clone(),
                    };
                    json!([key, encode(value)])
                })
                .collect::<Vec<_>>()
        ]),
        Value::Object(object) if object.class_name() == "stdClass" => json!([
            "object",
            "stdClass",
            null,
            encode(&Value::Array(object.properties()))
        ]),
        Value::Object(object) => json!([
            "object",
            object.class_name(),
            object
                .to_php_string()
                .map(|s| String::from_utf8_lossy(&s).into_owned())
        ]),
    }
}

/// Rewrites floats from `var_export()` into the `{:?}` format of [`encode()`].
fn normalize_floats(json: &mut Json) {
    if let Some(items) = json.as_array_mut() {
        if items.len() == 2 && items[0] == "float" {
            let float = parse_float(items[1].as_str().unwrap());
            items[1] = json!(format!("{float:?}"));
        } else {
            items.iter_mut().for_each(normalize_floats);
        }
    }
}

fn outcome(result: Result<Value, Exception>) -> Json {
    match result {
        Ok(value) => json!(["result", encode(&value)]),
        Err(error) => json!(["error", error.class, error.code, error.message]),
    }
}

fn user_aspect(json: &Json) -> UserAspect {
    UserAspect {
        id: json["id"].as_i64().unwrap(),
        username: json["username"].as_str().unwrap().to_string(),
        is_logged_in: json["isLoggedIn"].as_bool().unwrap(),
        is_admin: json["isAdmin"].as_bool().unwrap(),
        group_ids: decode_array(&json["groupIds"]),
        group_names: decode_array(&json["groupNames"])
            .values()
            .map(|name| String::from_utf8(bytes(&encode(name))).unwrap())
            .collect(),
        is_user_or_group_set: json["isUserOrGroupSet"].as_bool().unwrap(),
    }
}

fn environment(oracle: &Json, json: &Json) -> Environment {
    let context = &json["context"];
    let visibility: Vec<bool> = context["visibility"]
        .as_array()
        .unwrap()
        .iter()
        .map(|flag| flag.as_bool().unwrap())
        .collect();
    let date = DateTime::new(
        context["date"]["timestamp"].as_i64().unwrap(),
        TimeZone::parse(context["date"]["timezone"].as_str().unwrap()).unwrap(),
    );
    let language = &context["language"];
    let aspects = Aspects {
        date: DateTimeAspect::new(date),
        visibility: VisibilityAspect {
            include_hidden_pages: visibility[0],
            include_hidden_content: visibility[1],
            include_deleted_records: visibility[2],
            include_scheduled_records: visibility[3],
        },
        frontend_user: user_aspect(&context["frontendUser"]),
        backend_user: user_aspect(&context["backendUser"]),
        workspace: WorkspaceAspect {
            id: context["workspace"].as_i64().unwrap(),
        },
        language: LanguageAspect {
            id: language["id"].as_i64().unwrap(),
            content_id: language["contentId"].as_i64().unwrap(),
            overlay_type: language["overlayType"].as_str().unwrap().to_string(),
            fallback_chain: decode_array(&language["fallbackChain"]),
        },
    };
    Environment {
        application_context: json["applicationContext"].as_str().unwrap().to_string(),
        version: json["version"].as_str().unwrap_or("14.3.13").to_string(),
        branch: json["branch"].as_str().unwrap_or("14.3").to_string(),
        dev_ip_mask: json["devIPmask"].as_str().unwrap().to_string(),
        features: decode_array(&json["features"]),
        env: decode_array(&json["env"]),
        packages: oracle["packages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|package| package.as_str().unwrap().to_string())
            .collect(),
        context: Rc::new(Context::new(aspects)),
        extensions: Vec::new(),
    }
}

fn site(oracle: &Json, identifier: &str, environment: &Environment) -> SiteObject {
    if identifier == "#NULL" {
        return SiteObject::null();
    }
    let recorded = &oracle["sites"][identifier];
    let configuration = to_site_array(&decode_array(&recorded["configuration"]));
    let inline = configuration
        .get("settings")
        .and_then(typo3_site::Value::as_array)
        .cloned()
        .unwrap_or_default();
    let settings = compose_settings(&SetRegistry::default(), &inline, &[]).unwrap();
    let site = Site::new(
        identifier,
        recorded["rootPageId"].as_i64().unwrap(),
        configuration,
        Some(settings),
        None,
        None,
        &mut site_evaluator(environment),
    )
    .unwrap();
    SiteObject::new(site)
}

fn request(json: &Json, site: &Value, language: &Value) -> Request {
    let normalized_params = json["normalizedParams"].as_object().map(|getters| {
        let mut params = NormalizedParams::default();
        for (getter, value) in getters {
            let value = match value {
                Json::Bool(b) => Value::Bool(*b),
                Json::Number(n) => Value::Int(n.as_i64().unwrap()),
                Json::String(s) => Value::from(s.as_str()),
                other => panic!("unexpected normalized param {other}"),
            };
            params.set(getter, &value);
        }
        params
    });
    let routing = json["routing"].as_array().map(|arguments| {
        page_arguments(
            arguments[0].as_i64().unwrap(),
            arguments[1].as_str().unwrap(),
            &decode_array(&arguments[2]),
            &decode_array(&arguments[3]),
            &decode_array(&arguments[4]),
        )
    });
    let frontend_user = json["frontendUser"].as_object().map(|user| FrontendUser {
        user: decode(&user["user"]),
        session: user["session"]
            .as_array()
            .map(|_| decode_array(&user["session"])),
    });
    Request {
        query_params: decode_array(&json["query"]),
        parsed_body: decode(&json["body"]),
        headers: decode_array(&json["headers"]),
        cookie_params: decode_array(&json["cookies"]),
        site: site.clone(),
        language: language.clone(),
        normalized_params,
        routing,
        frontend_user,
    }
}

struct Failures {
    failures: Vec<String>,
    cases: usize,
}

impl Failures {
    fn compare(
        &mut self,
        scenario: &str,
        context: &str,
        what: &str,
        expression: &str,
        expected: &Json,
        actual: &Json,
    ) {
        self.cases += 1;
        let mut expected = expected.clone();
        normalize_floats(&mut expected);
        if expected != *actual {
            self.failures.push(format!(
                "{scenario} [{context}] {what} of `{expression}`:\n  expected {expected}\n  actual   {actual}"
            ));
        }
    }
}

#[test]
fn matches_upstream_php() {
    let oracle: Json =
        serde_json::from_str(include_str!("fixtures/condition-oracle.json")).unwrap();
    let mut failures = Failures {
        failures: Vec::new(),
        cases: 0,
    };
    for (name, scenario) in oracle["scenarios"].as_object().unwrap() {
        let environment = environment(&oracle, &scenario["environment"]);
        let recorded = &scenario["variables"];
        let pages = &scenario["pages"];
        let page_row = |uid: &Json| -> Value { decode(&pages[uid.as_i64().unwrap().to_string()]) };
        let site_object = recorded["site"]
            .as_str()
            .map(|identifier| Rc::new(site(&oracle, identifier, &environment)));
        let site_value = site_object
            .clone()
            .map_or(Value::Null, |site| Value::Object(site));
        let language_value = match (&site_object, recorded["siteLanguage"].as_i64()) {
            (Some(site), Some(id)) => Value::Object(site.language(id).unwrap()),
            _ => Value::Null,
        };
        let page = if recorded["page"].is_null() {
            Value::Null
        } else {
            page_row(&recorded["page"])
        };
        let root_line = |json: &Json| -> Option<Value> {
            json.as_array()
                .map(|uids| Value::Array(uids.iter().map(&page_row).collect()))
        };

        let mut variables = Array::new();
        if scenario["request"].is_object() {
            let request = request(&scenario["request"], &site_value, &language_value);
            variables.insert("request", Value::object(RequestWrapper::new(Some(request))));
        }
        let page_id = recorded["pageId"].as_i64().unwrap();
        if page_id > 0 {
            variables.insert("pageId", Value::Int(page_id));
            variables.insert("page", page.clone());
            variables.insert(
                "fullRootLine",
                root_line(&recorded["fullRootLine"]).unwrap(),
            );
            if let Some(local) = root_line(&recorded["localRootLine"]) {
                variables.insert("localRootLine", local);
            }
        }
        if !recorded["siteLanguage"].is_null() {
            variables.insert("site", site_value.clone());
            variables.insert("siteLanguage", language_value.clone());
        }
        for (key, value) in decode_array(&recorded["extra"]).iter() {
            variables.insert(key.clone(), value.clone());
        }
        for resolver in scenario["resolvers"].as_array().unwrap() {
            let context = resolver["context"].as_str().unwrap();
            let cases = resolver["cases"].as_array().unwrap();
            if resolver["matcher"] == true {
                let matcher = match ConditionMatcher::new(variables.clone(), &environment) {
                    Ok(matcher) => matcher,
                    Err(error) => {
                        failures
                            .failures
                            .push(format!("{name}: matcher failed: {error}"));
                        continue;
                    }
                };
                for case in cases {
                    let expression = case[0].as_str().unwrap();
                    let result = outcome(matcher.resolver().evaluate(expression));
                    failures.compare(name, context, "result", expression, &case[1], &result);
                    let verdict = outcome(matcher.match_condition(expression).map(Value::Bool));
                    failures.compare(name, context, "verdict", expression, &case[2], &verdict);
                }
                continue;
            }
            let mut resolver_variables = decode_array(&resolver["variables"]);
            match context {
                "routing" => {
                    resolver_variables.insert("page", page.clone());
                    resolver_variables.insert("site", site_value.clone());
                    resolver_variables.insert("siteLanguage", language_value.clone());
                }
                "form" => {
                    let request = variables.get(&Key::from("request")).cloned();
                    let wrapper = match request {
                        Some(request @ Value::Object(_)) => request,
                        _ => Value::object(RequestWrapper::new(None)),
                    };
                    resolver_variables.insert("request", wrapper);
                    resolver_variables.insert("site", site_value.clone());
                    resolver_variables.insert("siteLanguage", language_value.clone());
                }
                _ => {}
            }
            let context_variables = decode_array(&resolver["contextVariables"]);
            let instance = Resolver::new(context, resolver_variables, &environment);
            for case in cases {
                let expression = case[0].as_str().unwrap();
                let result = outcome(instance.evaluate_with(expression, &context_variables));
                failures.compare(name, context, "result", expression, &case[1], &result);
            }
        }
    }
    let total = failures.cases;
    let failed = failures.failures.len();
    let shown: Vec<_> = failures.failures.iter().take(400).cloned().collect();
    assert!(
        failures.failures.is_empty(),
        "{failed} of {total} recorded results differ from upstream:\n{}",
        shown.join("\n")
    );
    eprintln!("{total} recorded results reproduced");
}
