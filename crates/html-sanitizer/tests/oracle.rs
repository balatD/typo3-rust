//! Compares the port with upstream PHP output recorded by
//! `Build/Scripts/rustOracle.sh html-sanitizer`: behaviors are rebuilt from the specs of
//! `oracle/generate.php`.

use std::rc::Rc;

use serde_json::Value as Json;
use typo3_html_sanitizer::behavior::{
    AsTextHandler, AttrValue, ClosureHandler, DatasetAttrValue, EmptyAttrValue,
    MultiTokenAttrValue, RegExpAttrValue,
};
use typo3_html_sanitizer::{
    Attr, Behavior, CdataSection, Comment, CommonBuilder, CommonVisitor, Error, Handler,
    NodeBehavior, NodeHandler, Sanitizer, Tag, UriAttrValueBuilder, Visitor,
};

fn bytes(json: &Json) -> Vec<u8> {
    match json {
        Json::String(s) => s.as_bytes().to_vec(),
        Json::Object(map) => {
            let hex = map["hex"].as_str().unwrap();
            (0..hex.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
                .collect()
        }
        _ => Vec::new(),
    }
}

fn strings(json: &Json) -> Vec<String> {
    json.as_array()
        .into_iter()
        .flatten()
        .map(|s| s.as_str().unwrap().to_string())
        .collect()
}

fn int(json: &Json) -> i32 {
    json.as_i64().unwrap_or(0) as i32
}

fn values(specs: &Json) -> Result<Vec<Rc<dyn AttrValue>>, Error> {
    let mut values: Vec<Rc<dyn AttrValue>> = Vec::new();
    for spec in specs.as_array().into_iter().flatten() {
        if let Some(pattern) = spec.get("regexp") {
            values.push(Rc::new(RegExpAttrValue::new(pattern.as_str().unwrap())));
        } else if let Some(dataset) = spec.get("dataset") {
            values.push(Rc::new(DatasetAttrValue::new(strings(dataset))));
        } else if spec.get("empty").is_some() {
            values.push(Rc::new(EmptyAttrValue));
        } else if let Some(arguments) = spec.get("multiToken") {
            let arguments = strings(arguments);
            values.push(Rc::new(MultiTokenAttrValue::new(
                &arguments[0],
                arguments[1..].iter(),
            )?));
        } else if let Some(uri) = spec.get("uri") {
            let schemes = strings(&uri["schemes"]);
            let types = strings(&uri["dataMediaTypes"]);
            let builder = UriAttrValueBuilder::new()
                .allow_local(uri["local"].as_bool().unwrap_or(false))
                .allow_scheme_less(uri["schemeLess"].as_bool().unwrap_or(false))
                .allow_schemes(&schemes.iter().map(String::as_str).collect::<Vec<_>>())
                .allow_data_media_types(&types.iter().map(String::as_str).collect::<Vec<_>>());
            values.extend(builder.get_values());
        }
    }
    Ok(values)
}

fn tag(spec: &Json) -> Result<Tag, Error> {
    let tag = Tag::new(spec["name"].as_str().unwrap(), int(&spec["flags"]))?;
    let mut attrs = Vec::new();
    for attr_spec in spec["attrs"].as_array().into_iter().flatten() {
        let attr = Attr::with_flags_new(
            attr_spec["name"].as_str().unwrap(),
            int(&attr_spec["flags"]),
        );
        let values = values(&attr_spec["values"])?;
        attrs.push(if attr_spec["with"].as_bool().unwrap_or(false) {
            attr.with_values(values)
        } else {
            attr.add_values(values)
        });
    }
    if attrs.is_empty() {
        Ok(tag)
    } else {
        tag.add_attrs(attrs)
    }
}

fn handler(name: &str) -> Rc<dyn Handler> {
    match name {
        "asText" => Rc::new(AsTextHandler),
        "handled" => Rc::new(ClosureHandler::new(|_, dom_node, doc, _, _| {
            let Some(dom_node) = dom_node else {
                return Ok(None);
            };
            let mut text = b"Handled <".to_vec();
            text.extend_from_slice(&doc.node_name(dom_node));
            text.push(b'>');
            Ok(Some(doc.create_text(&text)))
        })),
        "delegate" => Rc::new(ClosureHandler::new(|_, dom_node, doc, _, _| {
            let Some(dom_node) = dom_node else {
                return Ok(None);
            };
            let content = doc.text_content(dom_node);
            let text = doc.create_text(&content);
            let div = doc.create_element(b"div").unwrap();
            doc.set_attribute(div, b"class", b"delegated").unwrap();
            doc.append_child(div, text);
            Ok(Some(div))
        })),
        "remove" => Rc::new(ClosureHandler::new(|_, _, _, _, _| Ok(None))),
        other => panic!("unknown handler {other}"),
    }
}

fn sanitizer(spec: &Json) -> Result<Sanitizer, Error> {
    if spec.get("builder").and_then(Json::as_str) == Some("common") {
        return CommonBuilder::new().build();
    }
    let mut behavior = Behavior::new()
        .with_flags(int(&spec["flags"]))
        .with_name(spec["name"].as_str().unwrap_or("oracle"));
    let tags: Vec<Tag> = spec["tags"]
        .as_array()
        .into_iter()
        .flatten()
        .map(tag)
        .collect::<Result<_, _>>()?;
    if !tags.is_empty() {
        behavior = behavior.with_tags(tags)?;
    }
    let mut nodes = Vec::new();
    for node in spec["nodes"].as_array().into_iter().flatten() {
        if let Some(secure) = node.get("comment") {
            nodes.push(NodeBehavior::Comment(Comment {
                secure: secure.as_bool().unwrap(),
            }));
        } else if let Some(secure) = node.get("cdata") {
            nodes.push(NodeBehavior::CdataSection(CdataSection {
                secure: secure.as_bool().unwrap(),
            }));
        } else if let Some(handler_spec) = node.get("handler") {
            nodes.push(NodeBehavior::from(NodeHandler::new(
                NodeBehavior::from(tag(&handler_spec["node"])?),
                handler(handler_spec["handler"].as_str().unwrap()),
                int(&handler_spec["flags"]),
            )));
        }
    }
    if !nodes.is_empty() {
        behavior = behavior.with_nodes(nodes)?;
    }
    for without in strings(&spec["without"]) {
        let node = if without == "comment" {
            NodeBehavior::Comment(Comment { secure: true })
        } else {
            NodeBehavior::CdataSection(CdataSection { secure: true })
        };
        behavior = behavior.without_nodes(&[node]);
    }
    let behavior = Rc::new(behavior);
    let visitors: Vec<Box<dyn Visitor>> = match spec.get("visitors") {
        Some(Json::Array(list)) if list.is_empty() => Vec::new(),
        _ => vec![Box::new(CommonVisitor::new(behavior.clone()))],
    };
    Ok(Sanitizer::new(behavior, visitors))
}

fn error_json(error: &Error) -> Json {
    match error {
        Error::Exception { class, code, .. } => serde_json::json!({"class": class, "code": code}),
        Error::Unsupported(what) => serde_json::json!({"unsupported": what}),
    }
}

fn show(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    if text.len() > 400 {
        format!(
            "{}…({} bytes)",
            &text[..text.floor_char_boundary(400)],
            bytes.len()
        )
    } else {
        text.into_owned()
    }
}

fn fixture() -> Json {
    serde_json::from_str(include_str!("fixtures/oracle.json")).unwrap()
}

#[test]
fn sanitized_output_matches_upstream() {
    let fixture = fixture();
    let cases = fixture["cases"].as_array().unwrap();
    let mut failures = Vec::new();
    for case in cases {
        let payload = bytes(&case["payload"]);
        let actual = sanitizer(&case["spec"]).and_then(|s| s.sanitize(&payload, None));
        let label = format!(
            "{} | {} | {}",
            case["group"].as_str().unwrap(),
            case["name"].as_str().unwrap(),
            show(&payload)
        );
        match (actual, case.get("result"), case.get("error")) {
            (Ok(actual), Some(expected), _) => {
                let expected = bytes(expected);
                if actual != expected {
                    failures.push(format!(
                        "{label}\n  expected: {}\n  actual:   {}",
                        show(&expected),
                        show(&actual)
                    ));
                }
            }
            (Err(error), _, Some(expected)) if error_json(&error) == *expected => {}
            (actual, expected, error) => failures.push(format!(
                "{label}\n  expected: {:?} {:?}\n  actual:   {:?}",
                expected.map(|e| show(&bytes(e))),
                error,
                actual.map(|a| show(&a))
            )),
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} cases differ from upstream:\n\n{}",
        failures.len(),
        cases.len(),
        failures
            .iter()
            .take(30)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n\n")
    );
}

fn tag_with_attrs(names: &[String]) -> Vec<Attr> {
    names
        .iter()
        .map(|name| {
            Attr::with_flags_new(
                name,
                if name.ends_with('-') {
                    Attr::NAME_PREFIX
                } else {
                    0
                },
            )
        })
        .collect()
}

fn outcome(result: Result<(), Error>) -> Json {
    match result {
        Ok(()) => serde_json::json!({"result": "ok"}),
        Err(Error::Exception {
            class,
            code,
            message,
        }) => serde_json::json!({"error": {"class": class, "code": code, "message": message}}),
        Err(Error::Unsupported(what)) => serde_json::json!({"unsupported": what}),
    }
}

#[test]
fn behavior_api_matches_upstream() {
    let fixture = fixture();
    let cases = fixture["api"].as_array().unwrap();
    let mut failures = Vec::new();
    for case in cases {
        let kind = case["kind"].as_str().unwrap();
        let mut expected = case.clone();
        let actual: Json = match kind {
            "behaviorTags" => {
                let original = strings(&case["original"]);
                let additional = strings(&case["additional"]);
                outcome((|| {
                    let mut behavior = Behavior::new();
                    if !original.is_empty() {
                        behavior = behavior
                            .with_tags(original.iter().map(|name| Tag::new(name, 0).unwrap()))?;
                    }
                    if !additional.is_empty() {
                        behavior
                            .with_tags(additional.iter().map(|name| Tag::new(name, 0).unwrap()))?;
                    }
                    Ok(())
                })())
            }
            "tagAttrs" => {
                let original = strings(&case["original"]);
                let additional = strings(&case["additional"]);
                outcome((|| {
                    let mut tag = Tag::new("tag", 0)?;
                    if !original.is_empty() {
                        tag = tag.add_attrs(tag_with_attrs(&original))?;
                    }
                    if !additional.is_empty() {
                        tag.add_attrs(tag_with_attrs(&additional))?;
                    }
                    Ok(())
                })())
            }
            "tagFlags" => outcome(Tag::new("tag", int(&case["flags"])).map(|_| ())),
            "matchesName" => {
                let attr =
                    Attr::with_flags_new(case["name"].as_str().unwrap(), int(&case["flags"]));
                serde_json::json!({"result": attr.matches_name(case["given"].as_str().unwrap().as_bytes())})
            }
            "matchesValue" => {
                let mut matches = Json::Null;
                let result = (|| {
                    let attr = Attr::with_flags_new("test", int(&case["flags"]))
                        .add_values(values(&case["values"])?);
                    matches =
                        Json::Bool(attr.matches_value(case["given"].as_str().unwrap().as_bytes())?);
                    Ok(())
                })();
                let mut json = outcome(result);
                json["matches"] = matches;
                json
            }
            "multiToken" => {
                let arguments = strings(&case["arguments"]);
                outcome(MultiTokenAttrValue::new(&arguments[0], arguments[1..].iter()).map(|_| ()))
            }
            "uri" => {
                let spec = serde_json::json!([{"uri": case["uri"]}]);
                let given = case["given"].as_str().unwrap().as_bytes();
                serde_json::json!({"matches": values(&spec).unwrap().iter().map(|v| v.matches(given).unwrap()).collect::<Vec<_>>()})
            }
            other => panic!("unknown kind {other}"),
        };
        let keep: Vec<&str> = match kind {
            "matchesName" => vec!["result"],
            "uri" => vec!["matches"],
            "matchesValue" => vec!["result", "error", "matches"],
            _ => vec!["result", "error"],
        };
        let expected = Json::Object(
            expected
                .as_object_mut()
                .unwrap()
                .iter()
                .filter(|(key, _)| keep.contains(&key.as_str()))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        );
        let actual = Json::Object(
            actual
                .as_object()
                .unwrap()
                .iter()
                .filter(|(key, _)| keep.contains(&key.as_str()))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        );
        if expected != actual {
            failures.push(format!("{case}\n  actual: {actual}"));
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} API cases differ:\n\n{}",
        failures.len(),
        cases.len(),
        failures
            .iter()
            .take(20)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n\n")
    );
}
