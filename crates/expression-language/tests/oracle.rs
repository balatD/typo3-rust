//! Compares the port with upstream PHP output recorded by
//! `Build/Scripts/rustOracle.sh expression-language`. The environment mirrors
//! `oracle/environment.php`. PHP 8.3 bundles PCRE2 10.42, like `pcre2-sys` 0.2.8: build with
//! `PCRE2_SYS_STATIC=1` where pkg-config would link a newer system PCRE2.

use serde::Deserialize;
use serde_json::{Value as Json, json};
use typo3_expression_language::{
    Array, Error, ExpressionFunction, ExpressionLanguage, IGNORE_UNKNOWN_FUNCTIONS,
    IGNORE_UNKNOWN_VARIABLES, Key, Object, Value,
};

type Method = Box<dyn Fn(Vec<Value>) -> Result<Value, Error>>;

/// A PHP object with public properties and methods; method names are case-insensitive.
struct TestObject {
    class: &'static str,
    properties: Array,
    methods: Vec<(&'static str, Method)>,
    string: Option<String>,
}

impl TestObject {
    fn new(class: &'static str, properties: Array) -> Self {
        Self {
            class,
            properties,
            methods: Vec::new(),
            string: None,
        }
    }

    fn method(
        mut self,
        name: &'static str,
        method: impl Fn(Vec<Value>) -> Result<Value, Error> + 'static,
    ) -> Self {
        self.methods.push((name, Box::new(method)));
        self
    }

    fn returning(self, name: &'static str, value: Value) -> Self {
        self.method(name, move |_| Ok(value.clone()))
    }
}

impl Object for TestObject {
    fn class_name(&self) -> &str {
        self.class
    }

    fn property(&self, name: &str) -> Option<Value> {
        self.properties.get(&Key::from(name)).cloned()
    }

    fn properties(&self) -> Array {
        self.properties.clone()
    }

    fn has_method(&self, name: &str) -> bool {
        self.methods
            .iter()
            .any(|(method, _)| method.eq_ignore_ascii_case(name))
    }

    fn call_method(&self, name: &str, arguments: Vec<Value>) -> Result<Value, Error> {
        let (_, method) = self
            .methods
            .iter()
            .find(|(method, _)| method.eq_ignore_ascii_case(name))
            .expect("has_method() is checked first");
        method(arguments)
    }

    fn to_php_string(&self) -> Option<Vec<u8>> {
        self.string.clone().map(String::into_bytes)
    }
}

fn std_class(properties: Array) -> Value {
    Value::object(TestObject::new("stdClass", properties))
}

fn list(values: impl IntoIterator<Item = Value>) -> Value {
    Value::Array(values.into_iter().collect())
}

fn hash<const N: usize>(entries: [(&str, Value); N]) -> Value {
    Value::Array(entries.into_iter().collect())
}

fn test_object(name: &str, child: Value) -> Value {
    let items = hash([("x", 1.into()), ("y", list([2.into(), 3.into()]))]);
    let properties = [
        ("name", name.into()),
        ("child", child.clone()),
        ("count", 3.into()),
        ("nothing", Value::Null),
        ("items", items.clone()),
        ("not", "property not".into()),
        ("matches", "property matches".into()),
    ];
    let mut test = TestObject::new("TestObject", properties.into_iter().collect())
        .returning("getName", name.into())
        .returning("getChild", child)
        .returning("getNothing", Value::Null)
        .returning("getItems", items)
        .method("identity", |args| {
            Ok(args.into_iter().next().unwrap_or("default".into()))
        })
        .method("countArgs", |args| Ok(Value::Int(args.len() as i64)))
        .returning("not", "method not".into())
        .returning("in", "method in".into());
    test.string = Some(format!("TestObject {name}"));
    Value::object(test)
}

fn request() -> Value {
    let query = hash([
        ("mode", "plugin".into()),
        ("id", "17".into()),
        ("override", "overrideAll".into()),
        ("useAbsoluteUrls", "1".into()),
        ("list", hash([("a", "1".into())])),
    ]);
    let body = hash([
        ("pluginConfig", "pluginName".into()),
        ("noPageTitle", 2.into()),
        ("showWebsiteTitle", "0".into()),
    ]);
    let normalized_params = || {
        Value::object(
            TestObject::new("FakeNormalizedParams", Array::new())
                .returning("isHttps", true.into())
                .returning("getHttpHost", "example.com".into()),
        )
    };
    Value::object(
        TestObject::new("FakeRequest", Array::new())
            .returning("getQueryParams", query)
            .returning("getParsedBody", body)
            .method("getNormalizedParams", move |_| Ok(normalized_params()))
            .method("getAttribute", |args| {
                let mut args = args.into_iter();
                let Some(name) = args.next() else {
                    return Err(Error::new(
                        Error::ARGUMENT_COUNT_ERROR,
                        "Too few arguments to function FakeRequest::getAttribute(), 0 passed and at least 1 expected",
                    ));
                };
                let default = args.next().unwrap_or(Value::Null);
                Ok(match name.as_str() {
                    Some("language") => "en".into(),
                    _ => default,
                })
            }),
    )
}

fn values() -> Array {
    let entries: Vec<(&str, Value)> = vec![
        ("nothing", Value::Null),
        ("yes", true.into()),
        ("no", false.into()),
        ("zero", 0.into()),
        ("one", 1.into()),
        ("two", 2.into()),
        ("ten", 10.into()),
        ("neg", (-7).into()),
        ("big", i64::MAX.into()),
        ("small", i64::MIN.into()),
        ("half", 0.5.into()),
        ("pi", 3.25.into()),
        ("fzero", 0.0.into()),
        ("nzero", (-0.0).into()),
        ("inf", f64::INFINITY.into()),
        ("nan", f64::NAN.into()),
        ("huge", 1e300.into()),
        ("empty", "".into()),
        ("szero", "0".into()),
        ("sone", "1".into()),
        ("sten", "10".into()),
        ("sfloat", "1.5".into()),
        ("sexp", "1e3".into()),
        ("spad", " 12 ".into()),
        ("slead", "12abc".into()),
        ("text", "Hello World".into()),
        ("abc", "abc".into()),
        ("umlaut", "Grüße".into()),
        ("sbig", "9223372036854775808".into()),
        ("snul", "a\0b".into()),
        ("list", list([1.into(), 2.into(), 3.into()])),
        ("strings", list(["a".into(), "b".into(), "c".into()])),
        (
            "mixed",
            list([
                1.into(),
                "1".into(),
                1.0.into(),
                true.into(),
                Value::Null,
                "a".into(),
            ]),
        ),
        ("emptyList", list([])),
        (
            "hash",
            Value::Array(Array::from_iter([
                (Key::from("foo"), Value::from("bar")),
                (
                    Key::from("baz"),
                    hash([("qux", 42.into()), ("list", list([10.into(), 20.into()]))]),
                ),
                (Key::Int(5), "five".into()),
                (Key::from(""), "emptykey".into()),
                (Key::from("null"), Value::Null),
            ])),
        ),
        (
            "sparse",
            Value::Array(Array::from_iter([
                (Key::Int(3), Value::from("c")),
                (Key::Int(1), "a".into()),
                (Key::Int(-5), "neg".into()),
            ])),
        ),
        (
            "nested",
            hash([("a", hash([("b", hash([("c", "deep".into())]))]))]),
        ),
        (
            "obj",
            test_object("first", test_object("second", Value::Null)),
        ),
        (
            "same",
            test_object("first", test_object("second", Value::Null)),
        ),
        ("other", test_object("other", Value::Null)),
        (
            "plain",
            Value::object(TestObject::new(
                "PlainObject",
                [("value", 1.into()), ("list", list([1.into()]))]
                    .into_iter()
                    .collect(),
            )),
        ),
        ("var1", "1".into()),
        ("var2", "2".into()),
        ("varTrue", true.into()),
        ("varFalse", false.into()),
        ("varArray", hash([("foo", "bar".into())])),
        ("contextVar", 42.into()),
        (
            "page",
            hash([
                ("uid", 17.into()),
                ("pid", 1.into()),
                ("title", "Home".into()),
                ("is_siteroot", 1.into()),
                ("doktype", 1.into()),
                ("backend_layout", "pagets__default".into()),
                ("nav_hide", "0".into()),
            ]),
        ),
        (
            "tree",
            std_class(
                [
                    ("level", 2.into()),
                    ("pagelayout", "pagets__default".into()),
                    ("rootLineIds", list([0.into(), 1.into(), 17.into()])),
                    ("rootLineParentIds", list([0.into(), 1.into()])),
                    (
                        "rootLine",
                        list([
                            hash([("uid", 1.into()), ("title", "Root".into())]),
                            hash([("uid", 17.into()), ("title", "Home".into())]),
                        ]),
                    ),
                ]
                .into_iter()
                .collect(),
            ),
        ),
        ("request", request()),
        (
            "frontend",
            std_class(
                [(
                    "user",
                    std_class(
                        [
                            ("isLoggedIn", true.into()),
                            ("userId", 5.into()),
                            ("userGroupList", "1,2".into()),
                            ("userGroupIds", list([1.into(), 2.into()])),
                        ]
                        .into_iter()
                        .collect(),
                    ),
                )]
                .into_iter()
                .collect(),
            ),
        ),
        (
            "backend",
            std_class(
                [(
                    "user",
                    std_class(
                        [
                            ("isAdmin", false.into()),
                            ("isLoggedIn", true.into()),
                            ("userId", 3.into()),
                            ("userGroupList", "".into()),
                            ("userGroupIds", list([])),
                        ]
                        .into_iter()
                        .collect(),
                    ),
                )]
                .into_iter()
                .collect(),
            ),
        ),
        ("applicationContext", "Testing".into()),
    ];
    entries.into_iter().collect()
}

fn language() -> ExpressionLanguage {
    let mut language = ExpressionLanguage::new();
    language.add_function(ExpressionFunction::new(
        "testMeLowercase",
        |_, args| match args.first() {
            Some(Value::String(s)) => Ok(Value::String(s.to_ascii_lowercase())),
            other => panic!("testMeLowercase({other:?}) is not mirrored"),
        },
    ));
    language.add_function(ExpressionFunction::new("traverse", |_, args| {
        let mut current = args.first().cloned().unwrap_or(Value::Null);
        let path = match args.get(1) {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Int(i)) => i.to_string().into_bytes(),
            other => panic!("traverse() path {other:?} is not mirrored"),
        };
        for segment in path.split(|&c| c == b'/') {
            let next = match &current {
                Value::Array(array) => array.get(&Key::from(segment)).cloned(),
                _ => None,
            };
            match next {
                Some(value) => current = value,
                None => return Ok(Value::Null),
            }
        }
        Ok(current)
    }));
    language.add_function(ExpressionFunction::new("identity", |_, args| {
        Ok(args.into_iter().next().unwrap_or(Value::Null))
    }));
    language.add_function(ExpressionFunction::new("args", |_, args| Ok(list(args))));
    language.add_function(ExpressionFunction::new("has", |values, args| {
        match args.first() {
            Some(Value::String(name)) => Ok(Value::Bool(
                values.get(&Key::from(name.as_slice())).is_some(),
            )),
            other => panic!("has({other:?}) is not mirrored"),
        }
    }));
    language.add_function(ExpressionFunction::new("fail", |_, args| {
        let message = args
            .first()
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        Err(Error::new(Error::RUNTIME_EXCEPTION, message))
    }));
    language
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn encode_bytes(bytes: &[u8]) -> Json {
    match std::str::from_utf8(bytes) {
        Ok(s) => json!(["string", s]),
        Err(_) => json!(["bytes", hex(bytes)]),
    }
}

fn encode(value: &Value) -> Json {
    match value {
        Value::Null => json!(["null"]),
        Value::Bool(b) => json!(["bool", b]),
        Value::Int(i) => json!(["int", i]),
        Value::Float(f) => json!(["float", format!("{f:?}")]),
        Value::String(s) => encode_bytes(s),
        Value::Array(array) => {
            let entries: Vec<Json> = array
                .iter()
                .map(|(key, value)| {
                    let key = match key {
                        Key::Int(i) => json!(i),
                        Key::String(s) => encode_bytes(s)[1].clone(),
                    };
                    json!([key, encode(value)])
                })
                .collect();
            json!(["array", entries])
        }
        Value::Object(o) => json!([
            "object",
            o.class_name(),
            o.property("name").as_ref().and_then(Value::as_str)
        ]),
    }
}

/// Rewrites floats from `var_export()` into the `{:?}` format of [`encode()`].
fn normalize_floats(json: &mut Json) {
    if let Some(object) = json.as_object_mut() {
        object.values_mut().for_each(normalize_floats);
    } else if let Some(items) = json.as_array_mut() {
        if items.len() == 2 && items[0] == "float" {
            let text = items[1].as_str().unwrap();
            let float: f64 = match text {
                "INF" => f64::INFINITY,
                "-INF" => f64::NEG_INFINITY,
                "NAN" => f64::NAN,
                _ => text.parse().unwrap(),
            };
            items[1] = json!(format!("{float:?}"));
        } else {
            items.iter_mut().for_each(normalize_floats);
        }
    }
}

fn truncated(value: &Json) -> String {
    let text = value.to_string();
    match text.char_indices().nth(600) {
        Some((index, _)) => format!("{}…", &text[..index]),
        None => text,
    }
}

fn run(case: &Json, language: &ExpressionLanguage, values: &Array) -> Json {
    let expression = case["expression"].as_str().unwrap();
    let mut warnings = Vec::new();
    let result = if case["mode"] == "evaluate" {
        language
            .evaluate_with_warnings(expression, values, &mut warnings)
            .map(|value| encode(&value))
    } else {
        language
            .parse(
                expression,
                &[],
                IGNORE_UNKNOWN_VARIABLES | IGNORE_UNKNOWN_FUNCTIONS,
            )
            .map(|parsed| encode_bytes(&parsed.dump_with_warnings(&mut warnings)))
    };
    let mut actual = match result {
        Ok(result) => json!({ "result": result }),
        Err(error) => json!({ "error": [error.class, error.message] }),
    };
    if !warnings.is_empty() {
        actual["warnings"] = json!(warnings.iter().map(ToString::to_string).collect::<Vec<_>>());
    }
    actual
}

fn compare_all_cases() -> Vec<String> {
    let mut deserializer = serde_json::Deserializer::from_str(include_str!("fixtures/oracle.json"));
    deserializer.disable_recursion_limit();
    let cases = Vec::<Json>::deserialize(&mut deserializer).unwrap();
    let language = language();
    let values = values();
    let mut failures = vec![format!("{} cases", cases.len())];
    for case in &cases {
        let mut expected = json!({});
        for field in ["result", "error", "warnings"] {
            if let Some(value) = case.get(field) {
                expected[field] = value.clone();
            }
        }
        normalize_floats(&mut expected);
        let actual = run(case, &language, &values);
        if actual != expected {
            failures.push(format!(
                "{} [{}]\n  expected: {}\n  actual:   {}",
                case["name"].as_str().unwrap(),
                case["mode"].as_str().unwrap(),
                truncated(&expected),
                truncated(&actual)
            ));
        }
    }
    failures
}

#[test]
fn matches_upstream_php() {
    // Unoptimized builds need about 2.5 MB of stack for the 256 nesting levels upstream allows.
    let mut failures = std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(compare_all_cases)
        .unwrap()
        .join()
        .unwrap();
    let total = failures.remove(0);
    assert!(
        failures.is_empty(),
        "{} of {total} differ from upstream:\n\n{}",
        failures.len(),
        failures
            .iter()
            .take(25)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n\n")
    );
}
