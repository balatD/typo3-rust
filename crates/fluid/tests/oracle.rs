//! Compares the port with upstream PHP output recorded by `Build/Scripts/rustOracle.sh fluid`.
//! The environment mirrors `oracle/environment.php`; PHP 8.3 bundles PCRE2 10.42 like
//! `pcre2-sys` 0.2.8 built with `PCRE2_SYS_STATIC=1`.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use serde::Deserialize;
use serde_json::{Value as Json, json};
use typo3_fluid::component::{ComponentCollection, ComponentCollectionDelegate};
use typo3_fluid::view_helper::LenientArgumentProcessor;
use typo3_fluid::view_helper::{ArgumentDefinition, ArgumentDefinitions, Invocation, ViewHelper};
use typo3_fluid::{
    Array, Key, Object, RenderingContext, TagBased, TemplatePaths, TemplateView,
    TolerantErrorHandler, Value, ViewHelperRegistry, ViewHelperResolver, take_warnings,
};

/// A PHP object of the environment: properties in declaration order, public ones readable,
/// getters with fixed results.
#[derive(Default)]
struct PhpObject {
    class: &'static str,
    properties: Array,
    public: Vec<&'static str>,
    methods: Vec<(&'static str, Value)>,
    string: Option<&'static str>,
    interfaces: Vec<&'static str>,
    items: Option<Array>,
    array_access: bool,
    countable: bool,
}

impl Object for PhpObject {
    fn class_name(&self) -> &str {
        self.class
    }

    fn property(&self, name: &str) -> Option<Value> {
        if !self.public.contains(&name) {
            return None;
        }
        self.properties.get(&Key::from(name)).cloned()
    }

    fn properties(&self) -> Array {
        self.properties.clone()
    }

    fn public_properties(&self) -> Array {
        self.properties
            .iter()
            .filter(|(k, _)| matches!(k, Key::String(s) if self.public.contains(&String::from_utf8_lossy(s).as_ref())))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    }

    fn has_method(&self, name: &str) -> bool {
        self.methods
            .iter()
            .any(|(m, _)| m.eq_ignore_ascii_case(name))
    }

    fn call_method(&self, name: &str, _arguments: Vec<Value>) -> Result<Value, typo3_php::Error> {
        Ok(self
            .methods
            .iter()
            .find(|(m, _)| m.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.clone())
            .unwrap_or(Value::Null))
    }

    fn to_php_string(&self) -> Option<Vec<u8>> {
        self.string.map(|s| s.as_bytes().to_vec())
    }

    fn instance_of(&self, class: &str) -> bool {
        class.eq_ignore_ascii_case(self.class)
            || self
                .interfaces
                .iter()
                .any(|i| i.eq_ignore_ascii_case(class))
    }

    fn is_array_access(&self) -> bool {
        self.array_access
    }

    fn offset_exists(&self, offset: &Value) -> bool {
        let key = Key::from_bytes(offset.as_str().unwrap_or_default().as_bytes());
        self.items
            .as_ref()
            .and_then(|i| i.get(&key))
            .is_some_and(|v| !v.is_null())
    }

    fn offset_get(&self, offset: &Value) -> Result<Value, typo3_php::Error> {
        let key = Key::from_bytes(offset.as_str().unwrap_or_default().as_bytes());
        Ok(self
            .items
            .as_ref()
            .and_then(|i| i.get(&key).cloned())
            .unwrap_or(Value::Null))
    }

    fn iterate(&self) -> Option<Vec<(Value, Value)>> {
        self.items.as_ref().map(|items| {
            items
                .iter()
                .map(|(k, v)| (k.to_value(), v.clone()))
                .collect()
        })
    }

    fn count(&self) -> Option<i64> {
        if self.countable {
            self.items.as_ref().map(|i| i.len() as i64)
        } else {
            None
        }
    }
}

fn list(values: impl IntoIterator<Item = Value>) -> Value {
    Value::Array(values.into_iter().collect())
}

fn hash<const N: usize>(entries: [(&str, Value); N]) -> Value {
    Value::Array(entries.into_iter().collect())
}

fn user(name: &str, email: &str, level: i64, active: bool, children: Vec<Value>) -> Value {
    let tags = list(["php".into(), "rust".into()]);
    let children = list(children);
    Value::object(PhpObject {
        class: "OracleUser",
        properties: [
            ("name", Value::from(name)),
            ("email", email.into()),
            ("tags", tags),
            ("level", level.into()),
            ("active", active.into()),
            ("children", children.clone()),
        ]
        .into_iter()
        .collect(),
        public: vec!["name", "email", "tags"],
        methods: vec![
            ("getName", name.into()),
            ("getEmail", format!("mailto:{email}").into()),
            ("getLevel", level.into()),
            ("isActive", active.into()),
            (
                "hasChildren",
                Value::Bool(matches!(&children, Value::Array(a) if !a.is_empty())),
            ),
            ("getChildren", children),
        ],
        ..Default::default()
    })
}

struct UnsafeHtml(&'static str);

impl Object for UnsafeHtml {
    fn class_name(&self) -> &str {
        "TYPO3Fluid\\Fluid\\Core\\Parser\\UnsafeHTMLString"
    }

    fn properties(&self) -> Array {
        [("html", Value::from(self.0))].into_iter().collect()
    }

    fn public_properties(&self) -> Array {
        Array::new()
    }

    fn to_php_string(&self) -> Option<Vec<u8>> {
        Some(self.0.as_bytes().to_vec())
    }

    fn instance_of(&self, class: &str) -> bool {
        class.eq_ignore_ascii_case(self.class_name())
            || class.eq_ignore_ascii_case("TYPO3Fluid\\Fluid\\Core\\Parser\\UnsafeHTML")
            || class.eq_ignore_ascii_case("Stringable")
    }
}

fn variables() -> Array {
    let alice = user("Alice", "alice@example.com", 3, true, vec![]);
    let bob = user(
        "Bob <Builder>",
        "bob@example.com",
        1,
        false,
        vec![alice.clone()],
    );
    let bag_items: Array = [
        ("a", Value::from("A")),
        ("b", "B".into()),
        ("n", Value::Null),
    ]
    .into_iter()
    .collect();
    let iterator_items: Array = [
        ("alpha", Value::from(1)),
        ("beta", 2.into()),
        ("gamma", 3.into()),
    ]
    .into_iter()
    .collect();
    let record = |uid: i64, title: &str, category: &str, price: Value| {
        hash([
            ("uid", uid.into()),
            ("title", title.into()),
            ("category", category.into()),
            ("price", price),
        ])
    };
    let entries: Vec<(&str, Value)> = vec![
        ("text", "Hello World".into()),
        ("html", "<b>bold</b> & \"double\" 'single'".into()),
        ("empty", "".into()),
        ("space", "  padded  ".into()),
        ("zero", 0.into()),
        ("one", 1.into()),
        ("number", 42.into()),
        ("negative", (-7).into()),
        ("float", 4.56789.into()),
        ("floatWhole", 2.0.into()),
        ("half", 0.5.into()),
        ("yes", true.into()),
        ("no", false.into()),
        ("nothing", Value::Null),
        ("numericString", "42".into()),
        ("floatString", "1.5".into()),
        ("zeroString", "0".into()),
        ("falseString", "false".into()),
        ("quoted", "\"quoted\"".into()),
        ("multiline", "line1\nline2\r\nline3".into()),
        ("unicode", "Grüße ÄÖÜ straße ǆ".into()),
        (
            "tags",
            "<p>Para <a href=\"#\">link</a></p><script>alert(1)</script>".into(),
        ),
        ("url", "https://example.com/a b?c=d&e=f".into()),
        ("list", list(["a".into(), "b".into(), "c".into()])),
        ("numbers", list([3.into(), 1.into(), 2.into(), 10.into()])),
        ("floats", list([1.5.into(), 0.25.into(), 2.0.into()])),
        (
            "assoc",
            hash([
                ("first", "one".into()),
                ("second", "two".into()),
                ("third", "three".into()),
            ]),
        ),
        (
            "nested",
            hash([
                (
                    "level1",
                    hash([("level2", hash([("level3", "deep".into())]))]),
                ),
                (
                    "list",
                    list([list([1.into(), 2.into()]), list([3.into(), 4.into()])]),
                ),
            ]),
        ),
        (
            "mixed",
            list([
                1.into(),
                "1".into(),
                1.0.into(),
                true.into(),
                Value::Null,
                "a".into(),
                list([1.into()]),
            ]),
        ),
        (
            "sparse",
            Value::Array(
                [
                    (Key::Int(3), Value::from("c")),
                    (Key::Int(1), "a".into()),
                    (Key::from("x"), "ex".into()),
                ]
                .into_iter()
                .collect(),
            ),
        ),
        ("emptyList", list([])),
        (
            "records",
            list([
                record(1, "First", "news", 9.5.into()),
                record(2, "Second", "blog", 12.into()),
                record(3, "Third <3>", "news", 0.into()),
            ]),
        ),
        ("user", bob.clone()),
        ("users", list([alice, bob])),
        (
            "stringable",
            Value::object(PhpObject {
                class: "OracleStringable",
                properties: [("label", Value::from("stringable"))].into_iter().collect(),
                public: vec!["label"],
                string: Some("<em>Stringable</em> & \"text\""),
                interfaces: vec!["Stringable"],
                ..Default::default()
            }),
        ),
        (
            "plain",
            Value::object(PhpObject {
                class: "OraclePlain",
                properties: [("value", Value::from("plain value")), ("number", 7.into())]
                    .into_iter()
                    .collect(),
                public: vec!["value", "number"],
                ..Default::default()
            }),
        ),
        (
            "bag",
            Value::object(PhpObject {
                class: "OracleBag",
                properties: [("data", Value::Array(bag_items.clone()))]
                    .into_iter()
                    .collect(),
                public: vec!["data"],
                interfaces: vec![
                    "ArrayAccess",
                    "Countable",
                    "IteratorAggregate",
                    "Traversable",
                ],
                items: Some(bag_items),
                array_access: true,
                countable: true,
                ..Default::default()
            }),
        ),
        (
            "iterator",
            Value::object(PhpObject {
                class: "OracleIterator",
                properties: [
                    ("items", Value::Array(iterator_items.clone())),
                    ("position", 0.into()),
                ]
                .into_iter()
                .collect(),
                public: vec!["items"],
                methods: vec![("getPosition", 0.into())],
                interfaces: vec!["Iterator", "Traversable"],
                items: Some(iterator_items),
                ..Default::default()
            }),
        ),
        ("safe", Value::object(UnsafeHtml("<strong>safe</strong>"))),
        (
            "settings",
            hash([
                ("layout", "Default".into()),
                ("color", "red".into()),
                ("items", hash([("x", 1.into())])),
            ]),
        ),
        ("key", "first".into()),
        ("path", "level1.level2".into()),
        ("big", i64::MAX.into()),
        ("separator", ", ".into()),
        ("format", "%s has %d items".into()),
        ("json", "{\"a\":1}".into()),
        ("csv", "a, b ,c".into()),
        ("template", "Hello {text}".into()),
        ("partialName", "Card".into()),
        ("sectionName", "Main".into()),
    ];
    entries.into_iter().collect()
}

fn dump(value: &Value) -> String {
    match value {
        Value::Null => "null".into(),
        Value::Bool(b) => if *b { "true" } else { "false" }.into(),
        Value::Array(a) => format!(
            "[{}]",
            a.iter()
                .map(|(k, v)| format!(
                    "{}:{}",
                    match k {
                        Key::Int(i) => i.to_string(),
                        Key::String(s) => String::from_utf8_lossy(s).into_owned(),
                    },
                    dump(v)
                ))
                .collect::<Vec<_>>()
                .join(",")
        ),
        Value::Object(o) => o.class_name().to_owned(),
        Value::Int(i) => i.to_string(),
        Value::Float(f) => typo3_php::php::float_to_string(*f),
        Value::String(s) => String::from_utf8_lossy(s).into_owned(),
    }
}

/// `OracleStubViewHelper`.
#[derive(Default)]
struct Stub {
    additional: RefCell<Array>,
}

impl ViewHelper for Stub {
    fn class_name(&self) -> &str {
        "OracleStubViewHelper"
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn validate_additional_arguments(
        &self,
        _node: &typo3_fluid::node::ViewHelperNode,
        _arguments: &[Key],
    ) -> typo3_fluid::Result<()> {
        Ok(())
    }

    fn handle_additional_arguments(
        &self,
        _this: &Invocation,
        arguments: Array,
    ) -> typo3_fluid::Result<()> {
        *self.additional.borrow_mut() = arguments;
        Ok(())
    }

    fn render(&self, this: &Invocation) -> typo3_fluid::Result<Value> {
        let node = this.node().expect("stubs render as nodes");
        let name = format!(
            "{}:{}",
            String::from_utf8_lossy(node.namespace()),
            String::from_utf8_lossy(node.name())
        );
        let mut output = format!("[{name}");
        for (key, value) in self.additional.borrow().iter() {
            output.push_str(&format!(" {}={}", dump(&key.to_value()), dump(value)));
        }
        let children = this.render_children()?;
        output.push_str(&format!("]{}[/{name}]", dump(&children)));
        Ok(Value::from(output))
    }

    fn initialize_arguments(
        &self,
        _arguments: &mut ArgumentDefinitions,
    ) -> typo3_fluid::Result<()> {
        Ok(())
    }
}

/// `OracleTest\LinkViewHelper`, a tag-based ViewHelper.
struct Link {
    tag: TagBased,
}

impl Default for Link {
    fn default() -> Self {
        Self {
            tag: TagBased::new("a"),
        }
    }
}

impl ViewHelper for Link {
    fn class_name(&self) -> &str {
        "OracleTest\\LinkViewHelper"
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> typo3_fluid::Result<()> {
        TagBased::register_arguments(arguments)?;
        arguments.register(ArgumentDefinition::new("href", "string", "Target"))?;
        arguments.register(
            ArgumentDefinition::new("forceClosing", "bool", "Always render a closing tag")
                .default(false),
        )?;
        arguments.register(
            ArgumentDefinition::new("ignoreEmpty", "bool", "Skip empty attributes").default(false),
        )?;
        Ok(())
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn validate_additional_arguments(
        &self,
        _node: &typo3_fluid::node::ViewHelperNode,
        _arguments: &[Key],
    ) -> typo3_fluid::Result<()> {
        Ok(())
    }

    fn handle_additional_arguments(
        &self,
        _this: &Invocation,
        arguments: Array,
    ) -> typo3_fluid::Result<()> {
        self.tag.handle_additional_arguments(arguments);
        Ok(())
    }

    fn initialize(&self, this: &Invocation) -> typo3_fluid::Result<()> {
        self.tag.initialize(this)
    }

    fn render(&self, this: &Invocation) -> typo3_fluid::Result<Value> {
        self.tag
            .tag()
            .ignore_empty_attributes(this.argument("ignoreEmpty").to_bool());
        let href = this.argument("href");
        if !href.is_null() {
            self.tag.tag().add_attribute("href", &href, true)?;
        }
        self.tag
            .tag()
            .force_closing_tag(this.argument("forceClosing").to_bool());
        let content = this.render_children()?;
        if !content.is_null() {
            let text =
                typo3_php::php::to_string(&content, &mut typo3_php::Warnings(&mut Vec::new()))?;
            self.tag.tag().set_content(Some(text));
        }
        Ok(self.tag.render())
    }
}

/// `OracleTest\IsEvenViewHelper`, a condition ViewHelper.
#[derive(Default)]
struct IsEven;

impl ViewHelper for IsEven {
    fn class_name(&self) -> &str {
        "OracleTest\\IsEvenViewHelper"
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> typo3_fluid::Result<()> {
        typo3_fluid::view_helpers::register_condition_arguments(arguments)?;
        arguments.register(ArgumentDefinition::new("value", "int", "The number").required())?;
        Ok(())
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn render(&self, this: &Invocation) -> typo3_fluid::Result<Value> {
        let rest = typo3_php::operators::modulo(
            &this.argument("value"),
            &Value::Int(2),
            &mut typo3_php::Warnings(&mut Vec::new()),
        )?;
        typo3_fluid::view_helper::render_condition(this, matches!(rest, Value::Int(0)))
    }
}

/// The `OracleTest\Echo*ViewHelper` family with different escaping flags.
struct Echo {
    class: &'static str,
    escape_output: bool,
    escape_children: Option<bool>,
}

impl ViewHelper for Echo {
    fn class_name(&self) -> &str {
        self.class
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> typo3_fluid::Result<()> {
        arguments.register(ArgumentDefinition::new("value", "mixed", "Content"))?;
        arguments.register(
            ArgumentDefinition::new("escaped", "mixed", "An escaped argument").escape(true),
        )?;
        arguments.register(
            ArgumentDefinition::new("unescaped", "mixed", "An unescaped argument").escape(false),
        )?;
        Ok(())
    }

    fn escape_output(&self) -> bool {
        self.escape_output
    }

    fn escape_children(&self) -> Option<bool> {
        self.escape_children
    }

    fn content_argument_name(&self) -> Option<&str> {
        Some("value")
    }

    fn render(&self, this: &Invocation) -> typo3_fluid::Result<Value> {
        let mut warnings = Vec::new();
        let mut w = typo3_php::Warnings(&mut warnings);
        let mut output = b"[".to_vec();
        output.extend(typo3_php::php::to_string(
            &this.argument("escaped"),
            &mut w,
        )?);
        output.push(b'|');
        output.extend(typo3_php::php::to_string(
            &this.argument("unescaped"),
            &mut w,
        )?);
        output.push(b'|');
        output.extend(typo3_php::php::to_string(&this.render_children()?, &mut w)?);
        output.push(b']');
        Ok(Value::String(output))
    }
}

struct Components {
    class: &'static str,
    open: bool,
}

impl ComponentCollection for Components {
    fn class_name(&self) -> &str {
        self.class
    }

    fn template_paths(&self) -> Rc<TemplatePaths> {
        let paths = TemplatePaths::new();
        paths.set_template_root_paths(&[&format!("{}/Fixtures/Components/", oracle_dir())]);
        Rc::new(paths)
    }

    fn additional_variables(&self, name: &[u8]) -> Array {
        if !self.open {
            return Array::new();
        }
        [
            ("collection", Value::from("open")),
            ("component", Value::String(name.to_vec())),
        ]
        .into_iter()
        .collect()
    }

    fn additional_arguments_allowed(&self, _name: &[u8]) -> bool {
        self.open
    }
}

fn root() -> String {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

fn oracle_dir() -> String {
    format!("{}/crates/fluid/oracle", root())
}

fn registry(stubs: &[String]) -> Rc<ViewHelperRegistry> {
    let registry = ViewHelperRegistry::standalone();
    for class in stubs {
        registry.register(class, || Rc::new(Stub::default()) as Rc<dyn ViewHelper>);
    }
    registry.register("OracleTest\\LinkViewHelper", || {
        Rc::new(Link::default()) as Rc<dyn ViewHelper>
    });
    registry.register("OracleTest\\IsEvenViewHelper", || {
        Rc::new(IsEven) as Rc<dyn ViewHelper>
    });
    for (class, escape_output, escape_children) in [
        ("OracleTest\\EchoViewHelper", true, None),
        ("OracleTest\\EchoRawViewHelper", false, None),
        ("OracleTest\\EchoChildrenViewHelper", false, Some(true)),
        (
            "OracleTest\\EchoUnescapedChildrenViewHelper",
            true,
            Some(false),
        ),
    ] {
        registry.register(class, move || {
            Rc::new(Echo {
                class,
                escape_output,
                escape_children,
            }) as Rc<dyn ViewHelper>
        });
    }
    for (class, open) in [("OracleComponents", false), ("OracleOpenComponents", true)] {
        registry.register_delegate(class, move || {
            Rc::new(ComponentCollectionDelegate::new(Rc::new(Components {
                class,
                open,
            })))
        });
    }
    registry
}

fn render(case: &Json, registry: &Rc<ViewHelperRegistry>) -> typo3_fluid::Result<Value> {
    let root = root();
    let context = RenderingContext::new(registry.clone());
    let resolver = Rc::new(ViewHelperResolver::new(registry.clone()));
    resolver.add_namespace("my", Some("OracleComponents"));
    resolver.add_namespace("open", Some("OracleOpenComponents"));
    resolver.add_namespace("test", Some("OracleTest"));
    context.set_view_helper_resolver(resolver.clone());
    context.set_controller_name("Default");
    context.set_controller_action(Some("Default"));
    if case["errorHandler"] == "tolerant" {
        context.set_error_handler(Rc::new(TolerantErrorHandler));
    }
    if case["processor"] == "lenient" {
        context.set_argument_processor(Rc::new(LenientArgumentProcessor));
    }
    let paths = context.template_paths();
    let oracle = oracle_dir();
    let absolute = |list: &Json| -> Vec<String> {
        list.as_array()
            .unwrap()
            .iter()
            .map(|p| format!("{oracle}/{}", p.as_str().unwrap()))
            .collect()
    };
    let default_paths = json!([
        ["Fixtures/Templates/"],
        ["Fixtures/Partials/"],
        ["Fixtures/Layouts/"]
    ]);
    let path_lists = case.get("paths").unwrap_or(&default_paths);
    let refs = |v: &Vec<String>| v.iter().map(String::as_str).collect::<Vec<_>>().join("\0");
    let mut action = None;
    if let Some(repository) = case["repository"].as_str() {
        resolver.add_namespace("f", Some("TYPO3\\CMS\\Fluid\\ViewHelpers"));
        resolver.add_namespace("core", Some("TYPO3\\CMS\\Core\\ViewHelpers"));
        resolver.add_namespace("formvh", Some("TYPO3\\CMS\\Form\\ViewHelpers"));
        let cut = repository
            .rfind("/Resources/Private/")
            .or_else(|| repository.find("/Tests/"))
            .unwrap();
        let private = format!("{}/Resources/Private/", &repository[..cut]);
        let shared = [
            format!("{root}/typo3/sysext/core/Resources/Private/"),
            format!("{root}/typo3/sysext/backend/Resources/Private/"),
            format!("{root}/{private}"),
        ];
        let partials: Vec<String> = shared.iter().map(|p| format!("{p}Partials/")).collect();
        let layouts: Vec<String> = shared.iter().map(|p| format!("{p}Layouts/")).collect();
        paths.set_partial_root_paths(&partials.iter().map(String::as_str).collect::<Vec<_>>());
        paths.set_layout_root_paths(&layouts.iter().map(String::as_str).collect::<Vec<_>>());
        paths.set_template_path_and_filename(&format!("{root}/{repository}"));
    } else {
        let templates = absolute(&path_lists[0]);
        let partials = absolute(&path_lists[1]);
        let layouts = absolute(&path_lists[2]);
        let _ = refs;
        paths.set_template_root_paths(&templates.iter().map(String::as_str).collect::<Vec<_>>());
        paths.set_partial_root_paths(&partials.iter().map(String::as_str).collect::<Vec<_>>());
        paths.set_layout_root_paths(&layouts.iter().map(String::as_str).collect::<Vec<_>>());
        if let Some(format) = case["format"].as_str() {
            paths.set_format(format);
        }
        if let Some(source) = case.get("source") {
            paths.set_template_source(source_bytes(source));
        } else if let Some(file) = case["templateFile"].as_str() {
            paths.set_template_path_and_filename(&format!("{oracle}/{file}"));
        } else {
            let file = case["file"].as_array().unwrap();
            context.set_controller_name(file[0].as_str().unwrap());
            action = Some(file[1].as_str().unwrap().to_owned());
        }
    }
    let view = TemplateView::new(Some(context));
    view.assign_multiple(&variables())?;
    let renders = case["renders"].as_u64().unwrap_or(1);
    if renders == 1 {
        return view.render(action.as_deref());
    }
    let mut outputs = Array::new();
    for _ in 0..renders {
        outputs.push(view.render(action.as_deref())?);
    }
    Ok(Value::Array(outputs))
}

fn source_bytes(source: &Json) -> Vec<u8> {
    match source {
        Json::String(s) => s.as_bytes().to_vec(),
        Json::Array(parts) => hex_decode(parts[1].as_str().unwrap()),
        _ => Vec::new(),
    }
}

fn hex_decode(hex: &str) -> Vec<u8> {
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect()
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
        Value::Object(o) => json!(["object", o.class_name()]),
    }
}

/// Rewrites floats from `var_export()` into the `{:?}` format of [`encode()`].
fn normalize_floats(json: &mut Json) {
    if let Some(object) = json.as_object_mut() {
        object.values_mut().for_each(normalize_floats);
    } else if let Some(items) = json.as_array_mut() {
        if items.len() == 2 && items[0] == "float" && items[1].is_string() {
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

fn normalize(text: &str, root: &str) -> String {
    let text = text.replace(root, "{root}");
    let bytes = typo3_php::pcre::preg_replace(
        br"/template_([A-Za-z0-9_]*)_[0-9a-f]{16}/",
        b"template_$1_{hash}",
        text.as_bytes(),
        -1,
    )
    .unwrap();
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Applies [`normalize()`] to the strings of an encoded result, as the generator does.
fn normalize_strings(json: Json, root: &str) -> Json {
    match json {
        Json::Array(items) if items.len() == 2 && items[0] == "string" => {
            json!(["string", normalize(items[1].as_str().unwrap(), root)])
        }
        Json::Array(items) => Json::Array(
            items
                .into_iter()
                .map(|i| normalize_strings(i, root))
                .collect(),
        ),
        other => other,
    }
}

fn run(case: &Json, registry: &Rc<ViewHelperRegistry>, root: &str) -> Json {
    take_warnings();
    let result = render(case, registry);
    let mut actual = match result {
        Ok(value) => json!({ "result": normalize_strings(encode(&value), root) }),
        Err(error) => {
            json!({ "error": [error.class, error.code, normalize(&error.message, root)] })
        }
    };
    let warnings = take_warnings();
    if !warnings.is_empty() {
        actual["warnings"] = json!(
            warnings
                .iter()
                .map(|w| normalize(&w.to_string(), root))
                .collect::<Vec<_>>()
        );
    }
    actual
}

fn truncated(value: &Json) -> String {
    let text = value.to_string();
    match text.char_indices().nth(700) {
        Some((index, _)) => format!("{}…", &text[..index]),
        None => text,
    }
}

fn label(case: &Json) -> String {
    for field in ["source", "repository", "templateFile", "file"] {
        if let Some(value) = case.get(field) {
            return format!("{field} {}", truncated(value));
        }
    }
    String::new()
}

#[derive(Default)]
struct Tally {
    total: usize,
    passed: usize,
}

fn compare_all_cases() -> (BTreeMap<String, Tally>, Vec<String>) {
    let mut deserializer = serde_json::Deserializer::from_str(include_str!("fixtures/oracle.json"));
    deserializer.disable_recursion_limit();
    let fixture = Json::deserialize(&mut deserializer).unwrap();
    let stubs: Vec<String> = serde_json::from_value(fixture["stubs"].clone()).unwrap();
    for (name, value) in fixture["constants"].as_object().unwrap() {
        let value = match value {
            Json::Array(object) => Value::object(PhpObject {
                class: Box::leak(object[1].as_str().unwrap().to_owned().into_boxed_str()),
                ..Default::default()
            }),
            Json::String(s) => Value::from(s.as_str()),
            Json::Number(n) => n
                .as_i64()
                .map_or_else(|| Value::Float(n.as_f64().unwrap()), Value::Int),
            Json::Bool(b) => Value::Bool(*b),
            _ => Value::Null,
        };
        typo3_fluid::view_helpers::register_constant(name, value);
    }
    let registry = registry(&stubs);
    let root = root();
    let mut tallies: BTreeMap<String, Tally> = BTreeMap::new();
    let mut failures = Vec::new();
    for case in fixture["cases"].as_array().unwrap() {
        let mut expected = json!({});
        for field in ["result", "error", "warnings"] {
            if let Some(value) = case.get(field) {
                expected[field] = value.clone();
            }
        }
        normalize_floats(&mut expected);
        let actual = run(case, &registry, &root);
        let group = case["group"].as_str().unwrap().to_owned();
        let tally = tallies.entry(group.clone()).or_default();
        tally.total += 1;
        if actual == expected {
            tally.passed += 1;
        } else {
            failures.push(format!(
                "[{group}] {}\n  expected: {}\n  actual:   {}",
                label(case),
                truncated(&expected),
                truncated(&actual)
            ));
        }
    }
    (tallies, failures)
}

#[test]
fn matches_upstream_php() {
    let (tallies, failures) = std::thread::Builder::new()
        .stack_size(256 * 1024 * 1024)
        .spawn(compare_all_cases)
        .unwrap()
        .join()
        .unwrap();
    let total: usize = tallies.values().map(|t| t.total).sum();
    let passed: usize = tallies.values().map(|t| t.passed).sum();
    for (group, tally) in &tallies {
        println!("{group:<24} {:>5}/{:<5}", tally.passed, tally.total);
    }
    println!("{:<24} {passed:>5}/{total:<5}", "total");
    if let Ok(path) = std::env::var("FLUID_ORACLE_FAILURES") {
        std::fs::write(path, failures.join("\n\n")).unwrap();
    }
    assert!(
        failures.is_empty(),
        "{} of {total} cases differ from upstream:\n\n{}",
        failures.len(),
        failures
            .iter()
            .take(40)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n\n")
    );
}
