//! Compares the port with upstream PHP output recorded by `Build/Scripts/rustOracle.sh html`.
//!
//! The unit oracle runs without a TYPO3 installation: links to files or folders (FAL) and
//! legacy links that look up files fail there with a `TypeError` or `ArgumentCountError`, which
//! counts as matching the `Unsupported` of the port.

use std::rc::Rc;

use serde_json::{Value as Json, json};
use typo3_html::html_parser::UserFunctions;
use typo3_html::link_service::{LinkService, NoResources};
use typo3_html::richtext::{self, PresetLoader};
use typo3_html::rte_html_parser::{RteEnvironment, RteHtmlParser};
use typo3_html::utility::{LocalUrlContext, sanitize_local_url};
use typo3_html::{
    Error, HtmlCropper, HtmlParser, RequestContext, SanitizerBuilderFactory, SimpleParser,
};
use typo3_php::{Array, Key, Value};

fn bytes(json: &Json) -> Vec<u8> {
    match json {
        Json::String(s) => s.as_bytes().to_vec(),
        Json::Object(map) if map.contains_key("hex") => {
            let hex = map["hex"].as_str().unwrap();
            (0..hex.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
                .collect()
        }
        _ => panic!("not a string: {json}"),
    }
}

fn decode(json: &Json) -> Value {
    match json {
        Json::Null => Value::Null,
        Json::Bool(b) => Value::Bool(*b),
        Json::Number(n) => Value::Int(n.as_i64().unwrap()),
        Json::String(_) => Value::String(bytes(json)),
        Json::Object(map) if map.contains_key("hex") => Value::String(bytes(json)),
        Json::Object(map) if map.contains_key("float") => {
            Value::Float(map["float"].as_str().unwrap().parse().unwrap())
        }
        Json::Object(map) if map.contains_key("a") => {
            let mut array = Array::new();
            for pair in map["a"].as_array().unwrap() {
                let key = match &pair[0] {
                    Json::Number(n) => Key::Int(n.as_i64().unwrap()),
                    other => Key::from_bytes(&bytes(other)),
                };
                array.insert(key, decode(&pair[1]));
            }
            Value::Array(array)
        }
        other => panic!("cannot decode {other}"),
    }
}

fn decode_array(json: &Json) -> Array {
    match decode(json) {
        Value::Array(array) => array,
        _ => Array::new(),
    }
}

fn encode_bytes(bytes: &[u8]) -> Json {
    match std::str::from_utf8(bytes) {
        Ok(s) => Json::String(s.to_string()),
        Err(_) => json!({"hex": bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()}),
    }
}

fn encode(value: &Value) -> Json {
    match value {
        Value::Null | Value::Object(_) => Json::Null,
        Value::Bool(b) => Json::Bool(*b),
        Value::Int(i) => json!(i),
        Value::Float(f) => json!({"float": typo3_php::php::float_to_string(*f)}),
        Value::String(s) => encode_bytes(s),
        Value::Array(array) => {
            let pairs: Vec<Json> = array
                .iter()
                .map(|(key, value)| {
                    let key = match key {
                        Key::Int(i) => json!(i),
                        Key::String(s) => encode_bytes(s),
                    };
                    json!([key, encode(value)])
                })
                .collect();
            json!({"a": pairs})
        }
    }
}

fn list(items: Vec<Json>) -> Json {
    json!({"a": items.into_iter().enumerate().map(|(i, item)| json!([i, item])).collect::<Vec<_>>()})
}

fn byte_list(items: Vec<Vec<u8>>) -> Json {
    list(items.iter().map(|item| encode_bytes(item)).collect())
}

/// `HtmlParserUserFuncFixture` of the upstream unit tests.
struct Fixture;

impl UserFunctions for Fixture {
    fn call(&self, function: &[u8], parameter: &Value) -> Result<Value, Error> {
        let mut warnings = Vec::new();
        let mut string = |value: &Value| {
            typo3_php::php::to_string(value, &mut typo3_php::Warnings(&mut warnings))
                .unwrap_or_default()
        };
        if function.ends_with(b"->userfuncFixAttrib") {
            let mut out = b"Called|".to_vec();
            out.extend_from_slice(&string(parameter));
            return Ok(Value::String(out));
        }
        if function.ends_with(b"->userfuncFixAttribWithParam") {
            let mut out = b"ParamCalled|".to_vec();
            out.extend_from_slice(
                &typo3_php::format::json_encode(parameter, 0).unwrap_or_default(),
            );
            return Ok(Value::String(out));
        }
        Err(Error::unsupported("unknown user function"))
    }
}

fn parser() -> HtmlParser {
    HtmlParser {
        user_functions: Some(Rc::new(Fixture)),
    }
}

fn context(host: &Json) -> RequestContext {
    RequestContext {
        request_host: host.as_str().map(|host| host.as_bytes().to_vec()),
        project_path: b"/instance".to_vec(),
        lock_root_paths: Vec::new(),
    }
}

fn link_service() -> LinkService {
    let mut service = LinkService::new(Rc::new(NoResources));
    service.default_scheme = "https".into();
    service
}

struct Presets(Array);

impl PresetLoader for Presets {
    fn load(&self, name: &[u8]) -> Result<Option<Array>, Error> {
        Ok(match self.0.get(&Key::from_bytes(name)) {
            Some(Value::Array(preset)) => Some(preset.clone()),
            _ => None,
        })
    }
}

fn run(kind: &str, args: &[Json]) -> Result<Json, Error> {
    let parser = parser();
    let s = |i: usize| bytes(&args[i]);
    let b = |i: usize| args[i].as_bool().unwrap_or(false);
    Ok(match kind {
        "htmlCleaner" => encode_bytes(&parser.html_cleaner(
            &s(0),
            &decode_array(&args[1]),
            &decode(&args[2]),
            args[3].as_i64().unwrap(),
            &decode_array(&args[4]),
        )?),
        "configAndClean" => {
            let (tags, keep, hsc, add) =
                parser.html_parser_config(&decode_array(&args[0]), &Array::new())?;
            encode_bytes(&parser.html_cleaner(&s(1), &tags, &Value::String(keep), hsc, &add)?)
        }
        "htmlParserConfig" => {
            let (tags, keep, hsc, add) =
                parser.html_parser_config(&decode_array(&args[0]), &decode_array(&args[1]))?;
            list(vec![
                encode(&Value::Array(tags)),
                encode_bytes(&keep),
                json!(hsc),
                encode(&Value::Array(add)),
            ])
        }
        "splitIntoBlock" => byte_list(parser.split_into_block(&s(0), &s(1), b(2))),
        "splitTags" => byte_list(parser.split_tags(&s(0), &s(1))),
        "getFirstTag" => encode_bytes(&parser.get_first_tag(&s(0))),
        "getFirstTagName" => encode_bytes(&parser.get_first_tag_name(&s(0), b(1))),
        "removeFirstAndLastTag" => encode_bytes(&parser.remove_first_and_last_tag(&s(0))),
        "getTagAttributes" => {
            let (attributes, meta) = parser.get_tag_attributes(&s(0), b(1));
            list(vec![
                encode(&Value::Array(attributes)),
                encode(&Value::Array(meta)),
            ])
        }
        "compileTagAttribs" => encode_bytes(
            &parser.compile_tag_attribs(&decode_array(&args[0]), &decode_array(&args[1])),
        ),
        "localUrl" => {
            let text = |i: usize| args[i].as_str().unwrap();
            let lock_root_path = Some(s(3)).filter(|path| !path.is_empty());
            let context = LocalUrlContext {
                site_url: text(0),
                site_path: text(1),
                script_name: text(2),
                project_path: "/instance",
                lock_root_paths: lock_root_path.into_iter().collect(),
            };
            sanitize_local_url(text(4), &context)?.into()
        }
        "stripEmptyTags" => encode_bytes(&parser.strip_empty_tags(&s(0), &s(1), b(2), b(3))),
        "prefixResourcePath" => {
            encode_bytes(&parser.prefix_resource_path(&s(0), &s(1), &decode_array(&args[2]), &s(3)))
        }
        "bidir" => encode_bytes(&parser.bidir_htmlspecialchars(&s(0), args[1].as_i64().unwrap())),
        "simpleParser" => list(
            SimpleParser::from_string(&s(0))
                .all_nodes()
                .iter()
                .map(|node| {
                    list(vec![
                        json!(node.node_type),
                        json!(node.index),
                        encode_bytes(&node.string),
                        node.element_name()
                            .map_or(Json::Null, |name| encode_bytes(&name)),
                    ])
                })
                .collect(),
        ),
        "rte" => {
            let calls = decode_array(&args[0]);
            let context = context(&args[2]);
            let mut subject = RteHtmlParser::new(RteEnvironment {
                html_sanitize_rte: b(1),
                sanitizers: SanitizerBuilderFactory::with_default_presets(context),
                link_service: link_service(),
                broken_link_analysis: None,
            });
            subject.parser.user_functions = Some(Rc::new(Fixture));
            let mut results: Vec<Vec<u8>> = Vec::new();
            for call in calls.values() {
                let Value::Array(call) = call else {
                    unreachable!()
                };
                let direction = call.get(&Key::Int(0)).cloned().unwrap();
                let value = match call.get(&Key::Int(1)) {
                    Some(Value::String(value)) => value.clone(),
                    _ => results.last().cloned().unwrap_or_default(),
                };
                let options = match call.get(&Key::Int(2)) {
                    Some(Value::Array(options)) => options.clone(),
                    _ => Array::new(),
                };
                results.push(if matches!(&direction, Value::String(d) if d == b"db") {
                    subject.transform_text_for_persistence(&value, &options)?
                } else {
                    subject.transform_text_for_rich_text_editor(&value, &options)?
                });
            }
            byte_list(results)
        }
        "linkService" => {
            let service = link_service();
            let resolved = service.resolve(&s(0))?;
            let string = service.as_string(&resolved)?;
            list(vec![encode(&Value::Array(resolved)), encode_bytes(&string)])
        }
        "sanitize" => {
            let factory = SanitizerBuilderFactory::with_default_presets(context(&args[2]));
            let builder = factory.build(std::str::from_utf8(&s(0)).unwrap())?;
            encode_bytes(&builder.build()?.sanitize(&s(1), None)?)
        }
        "crop" => encode_bytes(&HtmlCropper.crop(&s(0), args[1].as_i64().unwrap(), &s(2), b(3))?),
        "richtext" => {
            let presets = Presets(decode_array(&args[5]));
            let configuration = richtext::get_configuration(
                std::str::from_utf8(&s(0)).unwrap(),
                std::str::from_utf8(&s(1)).unwrap(),
                std::str::from_utf8(&s(2)).unwrap(),
                &decode_array(&args[3]),
                &decode_array(&args[4]),
                &presets,
            )?;
            encode(&Value::Array(configuration))
        }
        other => panic!("unknown kind {other}"),
    })
}

/// Errors of the unit environment standing for FAL and file system lookups.
fn environment_error(error: &Json) -> bool {
    let message = error["message"].as_str().unwrap_or_default();
    message.contains("Environment::getPublicPath()")
        || message.contains("ResourceFactory::__construct()")
}

fn show(json: &Json) -> String {
    let text = json.to_string();
    if text.len() > 600 {
        format!("{}…", &text[..text.floor_char_boundary(600)])
    } else {
        text
    }
}

#[test]
fn html_processing_matches_upstream() {
    let fixture: Json = serde_json::from_str(include_str!("fixtures/oracle.json")).unwrap();
    let cases = fixture["cases"].as_array().unwrap();
    let mut failures = Vec::new();
    let mut unsupported = 0;
    for case in cases {
        let kind = case["kind"].as_str().unwrap();
        let args = case["args"].as_array().unwrap();
        let actual = run(kind, args);
        let ok = match (&actual, case.get("result"), case.get("error")) {
            (Ok(actual), Some(expected), _) => actual == expected,
            (Err(Error::Exception { class, code, .. }), _, Some(expected)) => {
                expected["class"].as_str() == Some(class.as_str())
                    && expected["code"].as_i64() == Some(*code)
            }
            (Err(Error::Unsupported(_)), _, Some(expected)) if environment_error(expected) => {
                unsupported += 1;
                true
            }
            _ => false,
        };
        if !ok {
            let expected = case
                .get("result")
                .or(case.get("error"))
                .cloned()
                .unwrap_or(Json::Null);
            failures.push(format!(
                "{kind} {}\n  expected: {}\n  actual:   {}",
                show(&Json::Array(args.clone())),
                show(&expected),
                match &actual {
                    Ok(json) => show(json),
                    Err(error) => error.to_string(),
                }
            ));
        }
    }
    eprintln!(
        "{} cases, {unsupported} unsupported in both",
        cases.len()
    );
    assert!(
        failures.is_empty(),
        "{} of {} cases differ from upstream ({unsupported} unsupported in both):\n\n{}",
        failures.len(),
        cases.len(),
        failures
            .iter()
            .take(25)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n\n")
    );
}

/// Recorded by `oracle/SvgInHtmlOracleTest.php`.
#[test]
fn sanitizes_svg_in_html() {
    let recorded: Vec<(String, String)> =
        serde_json::from_str(include_str!("fixtures/svg.json")).unwrap();
    let factory =
        SanitizerBuilderFactory::with_default_presets(context(&"http://localhost".into()));
    let sanitizer = factory.build("default").unwrap().build().unwrap();
    let mut failures = Vec::new();
    for (html, expected) in &recorded {
        match sanitizer.sanitize(html.as_bytes(), None) {
            Ok(actual) if actual == expected.as_bytes() => {}
            Ok(actual) => failures.push(format!(
                "{html}\n  expected {expected}\n  actual   {}",
                String::from_utf8_lossy(&actual)
            )),
            Err(error) => failures.push(format!("{html}\n  expected {expected}\n  {error:?}")),
        }
    }
    let count = failures.len();
    failures.sort_by_key(String::len);
    failures.truncate(12);
    assert_eq!(count, 0, "{}", failures.join("\n"));
}
