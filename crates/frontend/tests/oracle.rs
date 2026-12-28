//! Replays `ContentObjectRenderer` results recorded on a real instance by
//! `Build/Scripts/rustFunctionalOracle.sh crates/frontend/oracle/ContentObjectRendererOracleTest.php`.

mod common;

use std::collections::BTreeMap;
use std::rc::Rc;

use indexmap::IndexMap;
use serde_json::Value as Json;
use typo3_frontend::{
    Array, ArrayValue, ContentObjectRenderer, Context, Error, Locale, NormalizedParams,
    PageInformation, ProxyConfiguration, Request, Site, SiteLanguage, TypoScriptArray,
    UserFunctions, Value,
};

const USER: &str = "TYPO3\\CMS\\RustOracle\\Frontend\\OracleUserFunctions->";

fn fixture() -> Json {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/content-object-renderer.json"
    );
    serde_json::from_str(&std::fs::read_to_string(path).expect("fixture exists"))
        .expect("valid JSON")
}

/// Decodes the typed values of the fixture (`encode()` in the PHP test).
fn value(json: &Json) -> Value {
    match json {
        Json::Null => Value::Null,
        Json::Bool(b) => Value::Bool(*b),
        Json::Number(n) => Value::Int(n.as_i64().expect("integers are i64")),
        Json::String(s) => Value::String(s.clone()),
        Json::Object(object) => {
            if let Some(float) = object.get("float") {
                return Value::Float(match float {
                    Json::String(s) if s == "INF" => f64::INFINITY,
                    Json::String(s) if s == "-INF" => f64::NEG_INFINITY,
                    Json::String(_) => f64::NAN,
                    number => number.as_f64().expect("float"),
                });
            }
            if let Some(pairs) = object.get("array") {
                return Value::Array(array(pairs));
            }
            if object.contains_key("object") {
                // The port returns the string form of objects such as the site base URI.
                return object
                    .get("string")
                    .map_or(Value::Null, |s| Value::String(string(s)));
            }
            if let Some(bytes) = object.get("bytes") {
                // Not valid UTF-8 in PHP; never equal to a Rust string.
                return Value::String(format!("\u{FFFD}bytes:{bytes}"));
            }
            panic!("unexpected encoded value {json}")
        }
        Json::Array(_) => panic!("unexpected encoded value {json}"),
    }
}

fn array(pairs: &Json) -> Array {
    pairs
        .as_array()
        .expect("pairs")
        .iter()
        .map(|pair| (pair[0].as_str().expect("key").to_string(), value(&pair[1])))
        .collect()
}

fn typed_array(json: &Json) -> Array {
    match value(json) {
        Value::Array(array) => array,
        other => panic!("expected an array, got {other:?}"),
    }
}

fn typoscript(pairs: &Json) -> TypoScriptArray {
    pairs
        .as_array()
        .expect("pairs")
        .iter()
        .map(|pair| {
            let key = pair[0].as_str().expect("key").to_string();
            let value = match &pair[1] {
                Json::String(s) => ArrayValue::Value(s.clone()),
                Json::Array(_) => ArrayValue::Array(typoscript(&pair[1])),
                other => panic!("unexpected TypoScript value {other}"),
            };
            (key, value)
        })
        .collect()
}

fn string(json: &Json) -> String {
    json.as_str().unwrap_or_default().to_string()
}

fn site_language(json: &Json) -> SiteLanguage {
    SiteLanguage {
        typo3_language: string(&json["typo3Language"]),
        locale: Locale {
            name: string(&json["locale"]["name"]),
            language_code: string(&json["locale"]["languageCode"]),
            country_code: json["locale"]["countryCode"].as_str().map(str::to_string),
            posix: string(&json["locale"]["posix"]),
        },
        configuration: typed_array(&json["configuration"]),
    }
}

fn user_functions() -> UserFunctions {
    let mut functions = UserFunctions::default();
    functions.register(
        &format!("{USER}upper"),
        Rc::new(|_, content, conf| {
            let suffix = match conf.get("suffix") {
                Some(ArrayValue::Value(suffix)) => suffix.clone(),
                _ => String::new(),
            };
            Ok(Value::String(format!(
                "{}{suffix}",
                content.to_php_string().to_ascii_uppercase()
            )))
        }),
    );
    functions.register(
        &format!("{USER}describe"),
        Rc::new(|cobj: &mut ContentObjectRenderer<'_>, content, conf| {
            let keys: Vec<&str> = conf.keys().map(String::as_str).collect();
            Ok(Value::String(format!(
                "[{}|{}|{}]",
                content.to_php_string(),
                keys.join(","),
                cobj.current_val().to_php_string()
            )))
        }),
    );
    functions.register(
        &format!("{USER}toUserInt"),
        Rc::new(|cobj: &mut ContentObjectRenderer<'_>, _, _| {
            cobj.convert_to_user_int_object();
            Ok(Value::from("converted"))
        }),
    );
    functions.register(
        &format!("{USER}fail"),
        Rc::new(|_, _, _| {
            Err(Error::Exception {
                code: 1733500001,
                message: "user function failed".to_string(),
            })
        }),
    );
    functions.register(
        &format!("{USER}integer"),
        Rc::new(|_, _, _| Ok(Value::Int(42))),
    );
    functions.register(
        &format!("{USER}nothing"),
        Rc::new(|_, _, _| Ok(Value::Null)),
    );
    functions
}

/// `NormalizedParams` computed by the port from the server parameters of the spec.
fn normalized_params(environment: &Json, spec: &Json) -> NormalizedParams {
    let server: IndexMap<String, String> = spec["spec"]["server"]
        .as_object()
        .expect("server")
        .iter()
        .map(|(k, v)| (k.clone(), string(v)))
        .collect();
    let proxy = &spec["spec"]["proxy"];
    let configuration = ProxyConfiguration {
        reverse_proxy_ip: string(&proxy["reverseProxyIP"]),
        reverse_proxy_header_multi_value: string(&proxy["reverseProxyHeaderMultiValue"]),
        reverse_proxy_ssl: string(&proxy["reverseProxySSL"]),
        reverse_proxy_prefix: string(&proxy["reverseProxyPrefix"]),
        reverse_proxy_prefix_ssl: string(&proxy["reverseProxyPrefixSSL"]),
    };
    NormalizedParams::from_server_params(
        &server,
        &configuration,
        &string(&environment["currentScript"]),
        &string(&environment["publicPath"]),
    )
}

/// `NormalizedParams` as recorded from upstream's getters.
fn recorded_normalized_params(spec: &Json) -> NormalizedParams {
    let p = &spec["normalizedParams"];
    NormalizedParams {
        http_host: string(&p["httpHost"]),
        request_host_only: string(&p["requestHostOnly"]),
        request_port: p["requestPort"].as_i64().unwrap_or_default(),
        path_info: string(&p["pathInfo"]),
        query_string: string(&p["queryString"]),
        request_uri: string(&p["requestUri"]),
        http_referer: string(&p["httpReferer"]),
        request_host: string(&p["requestHost"]),
        request_url: string(&p["requestUrl"]),
        request_script: string(&p["requestScript"]),
        request_dir: string(&p["requestDir"]),
        site_url: string(&p["siteUrl"]),
        site_script: string(&p["siteScript"]),
        is_https: p["isHttps"].as_bool().unwrap_or_default(),
        is_behind_reverse_proxy: p["isBehindReverseProxy"].as_bool().unwrap_or_default(),
        script_name: string(&p["scriptName"]),
        document_root: string(&p["documentRoot"]),
        script_filename: string(&p["scriptFilename"]),
        remote_address: string(&p["remoteAddress"]),
        remote_host: string(&p["remoteHost"]),
        http_user_agent: string(&p["httpUserAgent"]),
        http_accept_language: string(&p["httpAcceptLanguage"]),
        site_path: string(&p["sitePath"]),
    }
}

fn request(environment: &Json, spec: &Json) -> Request {
    let mut context = Context::default();
    for entry in environment["context"].as_array().expect("context") {
        context
            .aspects
            .entry(string(&entry[0]))
            .or_insert_with(IndexMap::new)
            .insert(string(&entry[1]), value(&entry[2]));
    }
    let mut request = Request {
        exec_time: environment["execTime"].as_i64().expect("exec time"),
        setup: Some(typoscript(&spec["setup"])),
        config: typoscript(&spec["config"]),
        normalized_params: normalized_params(environment, spec),
        query_params: typed_array(&spec["query"]),
        parsed_body: typed_array(&spec["body"]),
        context,
        globals: typed_array(&environment["globals"]),
        env: environment["env"]
            .as_object()
            .expect("env")
            .iter()
            .map(|(k, v)| (k.clone(), string(v)))
            .collect(),
        application_context: string(&environment["applicationContext"]),
        system_locale: string(&environment["systemLocale"]),
        request_id: string(&environment["requestId"]),
        nonce: string(&environment["nonce"]),
        user_functions: user_functions(),
        ..Request::default()
    };
    *request.register_stack.current_mut() = typed_array(&spec["registers"]);
    request.page_parts.last_changed = spec["lastChanged"].as_i64().expect("lastChanged");
    if !spec["page"].is_null() {
        let page = &spec["page"];
        request.page = PageInformation {
            id: page["id"].as_i64().expect("id"),
            content_from_pid: page["contentFromPid"].as_i64().expect("contentFromPid"),
            page_record: typed_array(&page["pageRecord"]),
            root_line: typed_array(&page["rootLine"]),
            local_root_line: typed_array(&page["localRootLine"]),
        };
    }
    if !spec["site"].is_null() {
        let site = &spec["site"];
        request.site = Some(Site {
            identifier: string(&site["identifier"]),
            base: string(&site["base"]),
            configuration: typed_array(&site["configuration"]),
            settings: site["settings"]
                .as_object()
                .expect("settings")
                .iter()
                .map(|(k, v)| (k.clone(), value(v)))
                .collect(),
            default_language: site_language(&site["defaultLanguage"]),
        });
    }
    if !spec["language"].is_null() {
        request.language = Some(site_language(&spec["language"]));
    }
    request
}

/// The instance the oracle recorded: packages, schema, the tables of FAL, `fileadmin/`, TCA
/// and configuration.
fn instance(
    fixture: &Json,
    environment: &Json,
    directory: &std::path::Path,
) -> typo3_frontend::Instance {
    let mut recorded = fixture["instance"].clone();
    recorded["context"] = environment["applicationContext"].clone();
    let database = match &fixture["database"] {
        Json::Object(tables) => Json::Object(tables.clone()),
        _ => serde_json::json!({}),
    };
    let scenario = serde_json::json!({
        "database": database,
        "sites": {},
        "execTime": environment["execTime"],
        "files": fixture["files"],
        "executions": [],
    });
    common::instance(&recorded, &scenario, directory)
}

/// The `Context` aspects of the oracle as the database layer sees them.
fn page_context(environment: &Json) -> typo3_page::Context {
    let mut context = typo3_page::Context::default();
    for entry in environment["context"].as_array().expect("context") {
        let (aspect, property, value) = (string(&entry[0]), string(&entry[1]), &entry[2]);
        let flag = value.as_bool().unwrap_or(false);
        match (aspect.as_str(), property.as_str()) {
            ("date", "timestamp") => context.date.timestamp = value.as_i64().unwrap_or(0),
            ("visibility", "includeHiddenPages") => context.visibility.include_hidden_pages = flag,
            ("visibility", "includeHiddenContent") => {
                context.visibility.include_hidden_content = flag;
            }
            ("visibility", "includeDeletedRecords") => {
                context.visibility.include_deleted_records = flag;
            }
            ("visibility", "includeScheduledRecords") => {
                context.visibility.include_scheduled_records = flag;
            }
            ("workspace", "id") => context.workspace.id = value.as_i64().unwrap_or(0),
            ("language", "id") => context.language.id = value.as_i64().unwrap_or(0),
            ("language", "contentId") => context.language.content_id = value.as_i64(),
            ("language", "overlayType") => {
                context.language.overlay_type = value
                    .as_str()
                    .and_then(typo3_page::OverlayType::from_name)
                    .unwrap_or_default();
            }
            ("language", "fallbackChain") => {
                if let Value::Array(chain) = self::value(value) {
                    context.language.fallback_chain = chain
                        .values()
                        .map(|entry| match entry {
                            Value::Int(id) => typo3_page::FallbackEntry::Language(*id),
                            other => typo3_page::FallbackEntry::Other(other.to_php_string()),
                        })
                        .collect();
                }
            }
            ("frontend.user", "groupIds") => {
                if let Value::Array(ids) = self::value(value) {
                    context.frontend_user.group_ids = ids.values().map(Value::to_int).collect();
                }
            }
            _ => {}
        }
    }
    context
}

fn normalize(value: Value) -> Value {
    match value {
        Value::String(s) => {
            let mut out = String::with_capacity(s.len());
            let mut rest = s.as_str();
            while let Some(index) = rest.find("INT_SCRIPT.") {
                out.push_str(&rest[..index + 11]);
                let after = &rest[index + 11..];
                let hash_length = after.bytes().take_while(u8::is_ascii_hexdigit).count();
                if hash_length == 32 {
                    out.push_str("<hash>");
                    rest = &after[32..];
                } else {
                    rest = after;
                }
            }
            out.push_str(rest);
            Value::String(out)
        }
        other => other,
    }
}

fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Float(x), Value::Float(y)) => {
            x.to_bits() == y.to_bits() || (x.is_nan() && y.is_nan())
        }
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len()
                && x.iter()
                    .zip(y)
                    .all(|((ka, va), (kb, vb))| ka == kb && same(va, vb))
        }
        _ => a == b,
    }
}

/// What a call produced: a value, or an error.
type Outcome = Result<Value, Error>;

fn run(
    case: &Json,
    fixture: &Json,
    request: &mut Request,
) -> (Outcome, Option<(String, TypoScriptArray)>, Snapshot) {
    let rows = fixture["rows"].as_array().expect("rows");
    let confs = fixture["confs"].as_array().expect("confs");
    let zone = typo3_php::datetime::TimeZone::parse(case["timezone"].as_str().unwrap_or("UTC"));
    typo3_php::datetime::set_default_timezone(zone.expect("zone"));
    if let Some(exec_time) = case["execTime"].as_i64() {
        request.exec_time = exec_time;
    }
    let mut cobj = ContentObjectRenderer::new(request);
    cobj.start(
        typed_array(&rows[case["row"].as_u64().expect("row") as usize]),
        "tt_content",
    );
    let tags_before = cobj.request().cache_collector.borrow().tag_names();
    cobj.set_current_val(Value::from("current value"));
    let conf = case["conf"]
        .as_u64()
        .map(|index| typoscript(&confs[index as usize]))
        .unwrap_or_default();
    let text = |field: &str| value(&case[field]).to_php_string();
    let mut merged = None;
    let outcome: Outcome = match case["call"].as_str().expect("call") {
        "stdWrap" => cobj.std_wrap(&text("content"), &conf).map(Value::from),
        "cObjGetSingle" => cobj
            .cobj_get_single(&text("object"), &conf)
            .map(Value::String),
        "getData" => {
            let data = cobj.data.clone();
            let fields = if case["pageRecord"].as_bool() == Some(true) {
                None
            } else {
                Some(&data)
            };
            cobj.get_data(&text("key"), fields)
        }
        "checkIf" => cobj.check_if(&conf).map(Value::Bool),
        "stdWrapValue" => cobj.std_wrap_value(&text("key"), &conf, value(&case["default"])),
        "listNum" => cobj
            .list_num(&text("content"), &text("listNum"), &text("delimiter"))
            .map(Value::String),
        "calcAge" => Ok(Value::String(
            cobj.calc_age(value(&case["seconds"]).to_int(), &value(&case["labels"])),
        )),
        "getGlobal" => Ok(cobj.get_global(&text("key"), Some(&typed_array(&case["source"])))),
        "mergeTSRef" => {
            merged = Some(cobj.merge_ts_ref(&text("object"), &conf));
            Ok(Value::Null)
        }
        other => panic!("unknown call {other}"),
    };
    let snapshot = Snapshot {
        current: normalize(cobj.current_val()),
        register: cobj.request().register_stack.current().clone(),
        depth: cobj.request().register_stack.depth(),
        not_cached: cobj
            .request()
            .page_parts
            .not_cached
            .iter()
            .map(|e| e.kind.clone())
            .collect(),
        cache_tags: {
            let mut tags = cobj.request().cache_collector.borrow().tag_names();
            // the oracle runs without the middleware that collects the tags of files
            tags.retain(|tag| !tags_before.contains(tag) && !tag.starts_with("sys_file_"));
            tags.sort();
            tags
        },
    };
    (outcome.map(normalize), merged, snapshot)
}

struct Snapshot {
    current: Value,
    register: Array,
    depth: usize,
    not_cached: Vec<String>,
    cache_tags: Vec<String>,
}

/// Compares one case; `Err` describes the difference.
fn check(
    case: &Json,
    outcome: &Outcome,
    merged: &Option<(String, TypoScriptArray)>,
    snapshot: &Snapshot,
) -> Result<(), String> {
    if case["unsupported"].as_bool() == Some(true) {
        return match outcome {
            Err(Error::Unsupported(_)) => Ok(()),
            other => Err(format!("expected Unsupported, got {other:?}")),
        };
    }
    match (&case["error"], outcome) {
        (Json::Null, Ok(actual)) => {
            if case["call"] == "mergeTSRef" {
                let (name, conf) = merged.as_ref().expect("merged");
                let expected_conf = typoscript(&case["result"]["conf"]);
                if *name != string(&case["result"]["tempKey"]) || *conf != expected_conf {
                    return Err(format!(
                        "expected {}, got {name:?} {conf:?}",
                        case["result"]
                    ));
                }
            } else if let Some(bytes) = case["result"].get("bytes") {
                return Err(format!("PHP produced non-UTF-8 {bytes}, Rust {actual:?}"));
            } else {
                let expected = value(&case["result"]);
                if !same(&expected, actual) {
                    return Err(format!("expected {expected:?}, got {actual:?}"));
                }
            }
        }
        (Json::Null, Err(Error::NotUtf8)) if case["result"].get("bytes").is_some() => return Ok(()),
        (Json::Null, Err(error)) => {
            return Err(format!("expected {}, got error {error:?}", case["result"]));
        }
        (expected, Ok(actual)) => return Err(format!("expected error {expected}, got {actual:?}")),
        (expected, Err(error)) => {
            let matches = match error {
                Error::Engine(_) => expected["engine"].as_bool() == Some(true),
                Error::Exception { code, .. } => {
                    expected["engine"].as_bool() == Some(false)
                        && expected["code"].as_u64() == Some(*code)
                }
                _ => false,
            };
            if !matches {
                return Err(format!("expected error {expected}, got {error:?}"));
            }
        }
    }
    let after = &case["after"];
    let current = value(&after["current"]);
    if !same(&current, &snapshot.current) {
        return Err(format!(
            "current: expected {current:?}, got {:?}",
            snapshot.current
        ));
    }
    let register = typed_array(&after["register"]);
    if !same(
        &Value::Array(register.clone()),
        &Value::Array(snapshot.register.clone()),
    ) {
        return Err(format!(
            "register: expected {register:?}, got {:?}",
            snapshot.register
        ));
    }
    if after["registerDepth"].as_u64() != Some(snapshot.depth as u64) {
        return Err(format!(
            "register depth: expected {}, got {}",
            after["registerDepth"], snapshot.depth
        ));
    }
    let not_cached: Vec<String> = after["notCached"]
        .as_array()
        .expect("notCached")
        .iter()
        .map(string)
        .collect();
    if not_cached != snapshot.not_cached {
        return Err(format!(
            "not cached: expected {not_cached:?}, got {:?}",
            snapshot.not_cached
        ));
    }
    let cache_tags: Vec<String> = after["cacheTags"]
        .as_array()
        .expect("cacheTags")
        .iter()
        .map(string)
        .collect();
    if cache_tags != snapshot.cache_tags {
        return Err(format!(
            "cache tags: expected {cache_tags:?}, got {:?}",
            snapshot.cache_tags
        ));
    }
    Ok(())
}

/// The function or data type a case exercises, for the coverage table.
fn group(case: &Json) -> String {
    let name = case["name"].as_str().expect("name");
    let call = case["call"].as_str().expect("call");
    if let Some(rest) = name.strip_prefix("grid ") {
        let function = rest.split([' ', '.', '\n']).next().unwrap_or(rest);
        return format!("stdWrap.{function}");
    }
    if let Some(rest) = name.strip_prefix("upstream ") {
        let provider = rest.split(':').next().unwrap_or(rest);
        return format!(
            "upstream {}",
            provider
                .trim_start_matches("stdWrap_")
                .trim_end_matches("DataProvider")
        );
    }
    if let Some(rest) = name.strip_prefix("getData ") {
        let kind = rest
            .trim_start_matches("unsupported ")
            .split([':', ' '])
            .next()
            .unwrap_or(rest)
            .to_lowercase();
        return format!("getData {kind}");
    }
    if let Some(rest) = name.strip_prefix("cObject ") {
        return format!("cObject {}", rest.split(' ').next().unwrap_or(rest));
    }
    if name.starts_with("unsupported ") {
        return "stdWrap unsupported".to_string();
    }
    if name.starts_with("ts ") {
        return "stdWrap combinations".to_string();
    }
    call.to_string()
}

#[test]
fn content_object_renderer_matches_upstream() {
    let fixture = fixture();
    let environment = &fixture["environment"];
    assert_eq!(environment["timezone"], "UTC");
    let mut failures = Vec::new();
    let mut coverage: BTreeMap<String, (usize, usize, usize)> = BTreeMap::new();
    for (key, spec) in fixture["requests"].as_object().expect("requests") {
        let computed = normalized_params(environment, spec);
        let recorded = recorded_normalized_params(spec);
        if format!("{computed:?}") != format!("{recorded:?}") {
            failures.push(format!(
                "normalizedParams of request {key}: expected {recorded:?}, got {computed:?}"
            ));
        }
    }
    let directory = tempfile::TempDir::new().unwrap();
    let instance = instance(&fixture, environment, directory.path());
    let context = page_context(environment);
    let cases = fixture["cases"].as_array().expect("cases");
    for case in cases {
        let spec = &fixture["requests"][case["request"].as_str().expect("request key")];
        let mut request = request(environment, spec);
        request.global_request = case["globalRequest"].as_bool() == Some(true);
        common::replay_executions(
            case["executions"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default(),
            directory.path(),
        );
        request.services = Some(Rc::new(
            typo3_frontend::Services::standalone(&instance, context.clone())
                .expect("services of the instance"),
        ));
        let (outcome, merged, snapshot) = run(case, &fixture, &mut request);
        let result = check(case, &outcome, &merged, &snapshot);
        let entry = coverage.entry(group(case)).or_default();
        entry.0 += 1;
        if result.is_ok() {
            entry.1 += 1;
        }
        if case["unsupported"].as_bool() == Some(true) {
            entry.2 += 1;
        }
        if let Err(difference) = result {
            failures.push(format!(
                "{}: {difference}",
                case["name"].as_str().unwrap_or_default()
            ));
        }
    }
    println!(
        "{:<44} {:>6} {:>6} {:>11}",
        "group", "cases", "pass", "unsupported"
    );
    for (group, (total, passed, unsupported)) in &coverage {
        println!("{group:<44} {total:>6} {passed:>6} {unsupported:>11}");
    }
    let passed: usize = coverage.values().map(|c| c.1).sum();
    println!("total: {passed}/{} cases", cases.len());
    assert!(
        failures.is_empty(),
        "{} of {} cases differ:\n{}",
        failures.len(),
        cases.len(),
        failures.join("\n")
    );
}
