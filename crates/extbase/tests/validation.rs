//! Replays what `oracle/ValidationOracleTest.php` recorded of the validators and the
//! `ValidatorResolver`.
//!
//! Regenerate with
//! `Build/Scripts/rustFunctionalOracle.sh crates/extbase/oracle/ValidationOracleTest.php`.

mod host;

use std::collections::HashMap;
use std::rc::Rc;

use host::{Host, difference, dump, dump_errors, outcome, value, with_bool_names};
use serde_json::{Value as Json, json};
use typo3_extbase::domain_object::DomainObject;
use typo3_extbase::error::ErrorResult;
use typo3_extbase::persistence::{ObjectStorage, RelationLoader};
use typo3_extbase::property::file_upload::uploaded_file_value;
use typo3_extbase::reflection::{ClassSchema, Method, Parameter, Property, Type};
use typo3_extbase::validation::{
    AbstractValidator, ConfiguredValidator, ConjunctionValidator, Constraint, DisjunctionValidator,
    SupportedOption, Validation, Violation,
};
use typo3_extbase::{Extbase, Extension, Registry, Result};
use typo3_fluid_typo3::date::PhpDateTime;
use typo3_php::datetime::TimeZone;
use typo3_php::{Array, Object, Value, pcre};
use typo3_resource::UploadedFile;

macro_rules! own {
    ($name:literal) => {
        concat!("TYPO3Rust\\ExtbaseOracle\\", $name)
    };
}
macro_rules! model {
    ($name:literal) => {
        concat!("TYPO3Tests\\TestValidators\\Domain\\Model\\", $name)
    };
}
macro_rules! validator {
    ($name:literal) => {
        concat!("TYPO3Tests\\TestValidators\\Validation\\Validator\\", $name)
    };
}

const NODE: &str = own!("Node");
const LEAF: &str = own!("Leaf");
const CONSTRAINED: &str = own!("Constrained");

// The classes of oracle/ValidationFixtures.php and test_validators

fn assign(names: &'static [&'static str]) -> Method {
    Method::new("__construct", move |object, arguments| {
        for (name, value) in names.iter().zip(arguments) {
            object.write(name, value.clone())?;
        }
        if object.schema().has_property("children") {
            object.write("children", ObjectStorage::new().to_value())?;
        }
        Ok(Value::Null)
    })
}

fn own_models() -> Extension {
    let text = |name| Property::new(name, Type::string()).default("");
    let null = |name, class: &str| {
        Property::new(name, Type::object(class).nullable()).default(Value::Null)
    };
    let argument = |name| Parameter::new(name, Type::string()).default("");
    Extension::new("validation_oracle")
        .class(
            ClassSchema::entity(NODE)
                .property(text("title").validate("NotEmpty"))
                .property(Property::new("children", Type::object_storage(NODE)))
                .property(null("leaf", LEAF))
                .property(text("note").validate_with("StringLength", [("maximum", 5.into())]))
                .method(
                    assign(&["title", "note"])
                        .parameter(argument("title"))
                        .parameter(argument("note")),
                )
                .getter("title")
                .getter("children")
                .accessors("leaf")
                .getter("note"),
        )
        .class(
            ClassSchema::entity(LEAF)
                .property(text("name").validate("NotEmpty"))
                .property(null("node", NODE))
                .property(null("date", "DateTime"))
                .property(null("hidden", NODE).transient())
                .property(
                    Property::new("rank", Type::int())
                        .default(1)
                        .transient()
                        .validate_with(
                            "NumberRange",
                            [("minimum", 1.into()), ("maximum", 3.into())],
                        ),
                )
                .method(
                    assign(&["name", "rank"])
                        .parameter(argument("name"))
                        .parameter(Parameter::new("rank", Type::int()).default(1)),
                )
                .getter("name")
                .accessors("node")
                .getter("date")
                .getter("rank"),
        )
        .class(
            ClassSchema::entity(own!("WithoutGetter")).property(
                Property::new("name", Type::string())
                    .default("x")
                    .validate("NotEmpty"),
            ),
        )
        .class(ClassSchema::entity(own!("WithoutType")).property(Property::untyped("name")))
        .class(
            ClassSchema::entity(own!("WrongOption")).property(
                text("name")
                    .public()
                    .validate_with("NotEmpty", [("minimum", 1.into())]),
            ),
        )
        .class(
            ClassSchema::entity(own!("UnknownValidator"))
                .property(text("name").public().validate("Missing")),
        )
        .class(
            ClassSchema::entity(CONSTRAINED)
                .property(
                    text("name")
                        .public()
                        .validate("NotEmpty")
                        .constraint(Length {
                            min: Some(2),
                            max: Some(4),
                            min_message: Some(
                                "At least {{ limit }}, not {{ value_length }}: {{ value }}".into(),
                            ),
                            max_message: None,
                        })
                        .validate_with("StringLength", [("maximum", 3.into())]),
                )
                .method(assign(&["name"]).parameter(argument("name"))),
        )
}

fn test_validators() -> Extension {
    let with_text = |name, class| {
        ClassSchema::entity(class).property(
            Property::untyped(name)
                .documented(Type::string())
                .validate_with("StringLength", [("minimum", 1.into())])
                .validate_with("StringLength", [("maximum", 10.into())])
                .validate("NotEmpty"),
        )
    };
    Extension::new("test_validators")
        .class(with_text("foo", model!("AliasedModel")))
        .class(
            ClassSchema::entity(model!("AnotherModel")).property(
                Property::untyped("foo")
                    .documented(Type::string())
                    .validate("NotEmpty"),
            ),
        )
        .class(
            with_text("foo", model!("Model"))
                .property(
                    Property::untyped("bar")
                        .documented(Type::int())
                        .validate(validator!("CustomValidator")),
                )
                .property(
                    Property::untyped("baz").documented(Type::object_storage(model!("Model"))),
                )
                .property(
                    Property::untyped("qux").documented(Type::object(model!("AnotherModel"))),
                ),
        )
        .class(
            ClassSchema::entity(model!("ModelWithTransientProperty"))
                .property(Property::new("title", Type::string()).default(""))
                .property(
                    Property::new(
                        "transientRelation",
                        Type::object(model!("AnotherModel")).nullable(),
                    )
                    .default(Value::Null)
                    .transient(),
                )
                .accessors("title"),
        )
        .validator(validator!("CustomValidator"), Custom)
        .validator(
            validator!("TranslateErrorMessageWithExtensionNameValidator"),
            WithExtensionName,
        )
        .validator(
            validator!("TranslateErrorMessageWithoutExtensionNameValidator"),
            WithoutExtensionName,
        )
}

struct Custom;

impl AbstractValidator for Custom {
    fn supported_options(&self) -> Vec<SupportedOption> {
        vec![SupportedOption::new("foo", 0)]
    }

    fn is_valid(&self, _: &Value, _: &Validation) -> Result<()> {
        Ok(())
    }
}

struct WithExtensionName;

impl AbstractValidator for WithExtensionName {
    fn is_valid(&self, _: &Value, validation: &Validation) -> Result<()> {
        let key = "validator.translateerrormessagewithextensionname.message";
        let message = validation.translate(key, "TestValidators", &Array::new())?;
        validation.add_error(message, 1730722912);
        Ok(())
    }
}

struct WithoutExtensionName;

impl AbstractValidator for WithoutExtensionName {
    fn supported_options(&self) -> Vec<SupportedOption> {
        vec![SupportedOption::new("message", Value::Null)]
    }

    fn is_valid(&self, _: &Value, validation: &Validation) -> Result<()> {
        let key = validation.option("message").as_str().unwrap_or("LLL:EXT:test_validators/Resources/Private/Language/locallang.xlf:validator.translateerrormessagewithoutextensionname.message");
        let message = validation.translate(key, "", &Array::new())?;
        validation.add_error(message, 1730722912);
        Ok(())
    }
}

/// `Symfony\Component\Validator\Constraints\Length`.
#[derive(Default)]
struct Length {
    min: Option<i64>,
    max: Option<i64>,
    min_message: Option<String>,
    max_message: Option<String>,
}

impl Constraint for Length {
    fn validate(&self, value: &Value) -> Result<Vec<Violation>> {
        if value.is_null() {
            return Ok(Vec::new());
        }
        let text = typo3_extbase::domain_object::string(value)?;
        let text = String::from_utf8(text).unwrap();
        let length = text.chars().count() as i64;
        let violation =
            |message: &str, code: &str, own, limit: i64, other, other_limit: Option<i64>| {
                let mut parameters: Vec<(String, Value)> = Vec::new();
                if let Some(limit) = other_limit {
                    parameters.push((other, limit.to_string().into()));
                }
                parameters.push(("{{ value }}".into(), format!("\"{text}\"").into()));
                parameters.push(("{{ limit }}".into(), limit.to_string().into()));
                parameters.push((own, limit.to_string().into()));
                parameters.push(("{{ value_length }}".into(), length.to_string().into()));
                vec![Violation {
                    message_template: message.into(),
                    parameters,
                    code: Some(code.into()),
                }]
            };
        let (min, max) = ("{{ min }}".to_string(), "{{ max }}".to_string());
        if let Some(limit) = self.max.filter(|max| length > *max) {
            let message = self.max_message.as_deref().unwrap_or("This value is too long. It should have {{ limit }} character or less.|This value is too long. It should have {{ limit }} characters or less.");
            let code = "d94b19cc-114f-4f44-9cc4-4138e80a87b9";
            return Ok(violation(message, code, max, limit, min, self.min));
        }
        if let Some(limit) = self.min.filter(|min| length < *min) {
            let message = self.min_message.as_deref().unwrap_or("This value is too short. It should have {{ limit }} character or more.|This value is too short. It should have {{ limit }} characters or more.");
            let code = "9ff3fdc4-b214-49db-8718-39c315e33d45";
            return Ok(violation(message, code, min, limit, max, self.max));
        }
        Ok(Vec::new())
    }
}

/// `Symfony\Component\Validator\Constraints\Regex`.
struct Regex {
    pattern: String,
    message: String,
}

impl Constraint for Regex {
    fn validate(&self, value: &Value) -> Result<Vec<Violation>> {
        let text = typo3_extbase::domain_object::string(value)?;
        if pcre::preg_match(self.pattern.as_bytes(), &text)
            .unwrap()
            .is_some()
        {
            return Ok(Vec::new());
        }
        let shown = format!("\"{}\"", String::from_utf8_lossy(&text));
        Ok(vec![Violation {
            message_template: self.message.clone(),
            parameters: vec![
                ("{{ value }}".into(), shown.into()),
                ("{{ pattern }}".into(), self.pattern.as_str().into()),
            ],
            code: Some("de1e3db3-5ed4-4941-aae4-59f3667cc3a3".into()),
        }])
    }
}

fn extbase(fixture: &Json) -> (Rc<Extbase>, Rc<Host>) {
    let host = Host::new(&fixture["environment"]);
    let registry = Registry::new([test_validators(), own_models()]);
    (Extbase::new(registry, host.clone()), host)
}

/// An object without properties and methods.
struct StdClass;

impl Object for StdClass {
    fn class_name(&self) -> &str {
        "stdClass"
    }
}

/// A recorded value; objects are recorded as their class name.
fn input(json: &Json, extbase: &Extbase) -> Value {
    let date = |immutable| Value::object(PhpDateTime::new(0, TimeZone::Offset(0), immutable));
    match json.as_str() {
        Some("DateTime") => date(false),
        Some("DateTimeImmutable") => date(true),
        Some("stdClass") => Value::object(StdClass),
        Some("TYPO3\\CMS\\Extbase\\Persistence\\ObjectStorage") => ObjectStorage::new().to_value(),
        Some(LEAF) => extbase.create(LEAF, Vec::new()).unwrap().to_value(),
        _ => value(json),
    }
}

fn options(json: &Json) -> Array {
    match value(json) {
        Value::Array(options) => options,
        _ => panic!("no options: {json}"),
    }
}

/// The recorded outcome is "errors" or "exception".
fn compare(
    what: &str,
    expected: &Json,
    result: Result<Rc<ErrorResult>>,
    failures: &mut Vec<String>,
    unsupported: &mut Vec<String>,
) {
    compare_errors(
        what,
        expected,
        result.map(|r| dump_errors(&r)),
        failures,
        unsupported,
    );
}

fn compare_errors(
    what: &str,
    expected: &Json,
    result: Result<Json>,
    failures: &mut Vec<String>,
    unsupported: &mut Vec<String>,
) {
    let (kind, actual) = outcome(result);
    let kind = match kind {
        "unsupported" => return unsupported.push(what.to_string()),
        "result" => "errors",
        kind => kind,
    };
    if with_bool_names(&actual) != expected[kind] {
        let expected = json!([expected["errors"], expected["exception"]]);
        failures.push(difference(what, &expected, &actual));
    }
}

#[test]
fn simple_validators_report_the_same_errors() {
    let fixture = host::fixture("validation");
    let (extbase, _host) = extbase(&fixture);
    let (mut failures, mut unsupported, mut count) = (Vec::new(), Vec::new(), 0);
    for case in fixture["simple"].as_array().unwrap() {
        let name = case["validator"].as_str().unwrap();
        for result in case["results"].as_array().unwrap() {
            count += 1;
            let value = input(&result["value"], &extbase);
            let actual = extbase
                .validator_resolver()
                .create_validator(name, &options(&case["options"]))
                .and_then(|validator| validator.validate(&value, &extbase));
            let what = format!("{name} {} {}", case["options"], result["value"]);
            compare(&what, result, actual, &mut failures, &mut unsupported);
        }
    }
    host::assert_no_failures(count, &failures);
    host::assert_unsupported(
        unsupported,
        &[r#"EmailAddress {"array":[]} "a\\@example.com""#],
    );
}

const UPLOADS: &str = "typo3/sysext/extbase/Tests/Functional/Mvc/Controller/Fixture/Uploads";

fn uploads(files: &Json, host: &Host) -> Value {
    let directory = host.directory.join("uploads");
    std::fs::create_dir_all(&directory).unwrap();
    let files: Vec<Value> = files
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .map(|(index, file)| {
            if file[0] == "object" {
                return Value::object(StdClass);
            }
            let data = match file[0].as_str().unwrap() {
                "logo" => {
                    br#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"></svg>"#
                        .to_vec()
                }
                name => std::fs::read(host::repository().join(UPLOADS).join(name)).unwrap(),
            };
            std::fs::write(directory.join(index.to_string()), data).unwrap();
            uploaded_file_value(UploadedFile {
                temporary_path: format!("/instance/uploads/{index}"),
                size: 100,
                error: 0,
                client_filename: file[1].as_str().unwrap().into(),
                client_media_type: String::new(),
                is_array: false,
            })
        })
        .collect();
    if let [file] = files.as_slice() {
        return file.clone();
    }
    let storage = ObjectStorage::new();
    for file in &files {
        storage.attach(file, Value::Null).unwrap();
    }
    storage.to_value()
}

#[test]
fn upload_validators_report_the_same_errors() {
    let fixture = host::fixture("validation");
    let (extbase, host) = extbase(&fixture);
    let (mut failures, mut unsupported) = (Vec::new(), Vec::new());
    let cases = fixture["uploads"].as_array().unwrap();
    for case in cases {
        let name = case["validator"].as_str().unwrap();
        let value = uploads(&case["files"], &host);
        let actual = extbase
            .validator_resolver()
            .create_validator(name, &options(&case["options"]))
            .and_then(|validator| validator.validate(&value, &extbase));
        let what = format!("{name} {} {}", case["options"], case["files"]);
        compare(&what, case, actual, &mut failures, &mut unsupported);
    }
    host::assert_no_failures(cases.len(), &failures);
    host::assert_unsupported(unsupported, &[]);
}

#[test]
fn composites_merge_the_same_errors() {
    let fixture = host::fixture("validation");
    let (extbase, _host) = extbase(&fixture);
    let (mut failures, mut unsupported) = (Vec::new(), Vec::new());
    let cases = fixture["composites"].as_array().unwrap();
    for case in cases {
        let mut conjunction = ConjunctionValidator::default();
        let mut disjunction = DisjunctionValidator::default();
        for child in case["children"].as_array().unwrap() {
            let child = extbase
                .validator_resolver()
                .create_validator(child[0].as_str().unwrap(), &options(&child[1]))
                .unwrap();
            conjunction.add_validator(child.clone());
            disjunction.add_validator(child);
        }
        let value = value(&case["value"]);
        let actual = if case["validator"] == "Conjunction" {
            conjunction.validate(&value, &extbase)
        } else {
            disjunction.validate(&value, &extbase)
        };
        let what = format!(
            "{} {} {}",
            case["validator"], case["children"], case["value"]
        );
        compare(&what, case, actual, &mut failures, &mut unsupported);
    }
    host::assert_no_failures(cases.len(), &failures);
    host::assert_unsupported(unsupported, &[]);
}

/// The validators of the recording without those the port does not show: which classes and
/// options are found for which property.
fn describe(validator: &ConfiguredValidator) -> Json {
    json!([
        validator.class_name,
        dump(&validator.options.clone().into()),
    ])
}

#[test]
fn the_resolver_finds_the_same_validators() {
    let fixture = host::fixture("validation");
    let (extbase, _host) = extbase(&fixture);
    let mut failures = Vec::new();
    let cases = fixture["resolver"].as_object().unwrap();
    for (class, case) in cases {
        let resolver = extbase.validator_resolver();
        let (kind, actual) = outcome(resolver.get_base_validator_conjunction(class).map(|found| {
            let found: Vec<Json> = found.validators.iter().map(describe).collect();
            json!(found)
        }));
        let expected = match case.get("validators") {
            Some(validators) => validators[2]
                .as_array()
                .unwrap()
                .iter()
                .map(|validator| json!([validator[0], validator[1]]))
                .collect(),
            None => case["exception"].clone(),
        };
        if actual != expected || (kind == "exception") != case.get("exception").is_some() {
            failures.push(difference(class, &expected, &actual));
        }
    }
    host::assert_no_failures(cases.len(), &failures);
}

/// The graphs of `ValidationOracleTest::graphs()`.
struct Graphs<'a> {
    extbase: &'a Extbase,
    positions: HashMap<String, usize>,
}

impl Graphs<'_> {
    fn node(
        &mut self,
        title: &str,
        note: &str,
        children: &[&Rc<DomainObject>],
    ) -> Rc<DomainObject> {
        let node = self
            .extbase
            .create(NODE, vec![title.into(), note.into()])
            .unwrap();
        for (position, child) in children.iter().enumerate() {
            self.attach(&node, child, position);
        }
        node
    }

    fn attach(&mut self, node: &Rc<DomainObject>, child: &Rc<DomainObject>, position: usize) {
        let storage = ObjectStorage::expect(&node.read("children").unwrap()).unwrap();
        storage.attach(&child.to_value(), Value::Null).unwrap();
        let id = Rc::as_ptr(child).cast::<()>() as usize;
        self.positions.insert(id.to_string(), position);
    }

    fn leaf(&self, name: &str, rank: i64) -> Rc<DomainObject> {
        self.extbase
            .create(LEAF, vec![name.into(), rank.into()])
            .unwrap()
    }

    fn with_leaf(&self, node: Rc<DomainObject>, leaf: &Rc<DomainObject>) -> Rc<DomainObject> {
        node.write("leaf", leaf.to_value()).unwrap();
        node
    }

    fn objects(&mut self, name: &str) -> Vec<Rc<DomainObject>> {
        const LONG: &str = "too long";
        match name {
            "valid" => vec![self.node("a", "b", &[])],
            "invalid" => vec![self.node("", LONG, &[])],
            "the same object twice" => {
                let empty = self.node("", "", &[]);
                vec![empty.clone(), empty]
            }
            "the same object after another one" => {
                let empty = self.node("", "", &[]);
                vec![empty.clone(), self.node("a", LONG, &[]), empty]
            }
            "valid child" => {
                let child = self.node("a", "", &[]);
                vec![self.node("", LONG, &[&child])]
            }
            "invalid child" => {
                let child = self.node("", LONG, &[]);
                vec![self.node("a", "", &[&child])]
            }
            "invalid parent and child" => {
                let child = self.node("", LONG, &[]);
                vec![self.node("", LONG, &[&child])]
            }
            "two children" => {
                let (first, second) = (self.node("", "", &[]), self.node("b", LONG, &[]));
                vec![self.node("a", "", &[&first, &second])]
            }
            "two children, the last valid" => {
                let (first, second) = (self.node("", "", &[]), self.node("b", "", &[]));
                vec![self.node("", "", &[&first, &second])]
            }
            "grandchild" => {
                let grandchild = self.node("", "", &[]);
                let child = self.node("b", "", &[&grandchild]);
                vec![self.node("a", "", &[&child])]
            }
            "shared child" => {
                let shared = self.node("", LONG, &[]);
                let other = self.node("b", "", &[&shared]);
                vec![self.node("a", "", &[&shared, &other])]
            }
            "shared storage" => {
                let child = self.node("", LONG, &[]);
                let first = self.node("a", "", &[&child]);
                let second = self.node("", "", &[]);
                let children = first.read("children").unwrap();
                second.write("children", children).unwrap();
                vec![child, first, second]
            }
            "circle" => {
                let circle = self.node("", LONG, &[]);
                self.attach(&circle.clone(), &circle, 0);
                vec![circle]
            }
            "leaf" => {
                let node = self.node("a", "", &[]);
                vec![self.with_leaf(node, &self.leaf("", 1))]
            }
            "leaf and note" => {
                let node = self.node("", LONG, &[]);
                vec![self.with_leaf(node, &self.leaf("", 7))]
            }
            "leaf alone" => vec![self.leaf("", 7), self.leaf("x", 0)],
            "leaf with a way back" => {
                let node = self.node("", LONG, &[]);
                let leaf = self.leaf("", 1);
                leaf.write("node", node.to_value()).unwrap();
                vec![self.with_leaf(node, &leaf)]
            }
            "leaf of a leaf first" => {
                let node = self.node("", "", &[]);
                let node = self.with_leaf(node, &self.leaf("", 1));
                let leaf = self.leaf("", 1);
                leaf.write("node", node.to_value()).unwrap();
                vec![leaf]
            }
            "without getter" => vec![
                self.extbase
                    .create(own!("WithoutGetter"), Vec::new())
                    .unwrap(),
            ],
            "constrained" => ["", "a", "abc", "abcde"]
                .iter()
                .map(|name| {
                    self.extbase
                        .create(CONSTRAINED, vec![(*name).into()])
                        .unwrap()
                })
                .collect(),
            other => panic!("{other}"),
        }
    }

    /// The errors with positions in the place of object ids.
    fn errors(&self, result: &ErrorResult) -> Json {
        let mut errors = dump_errors(result);
        for error in errors.as_array_mut().unwrap() {
            let path = error[0].as_str().unwrap();
            let path: Vec<String> = path
                .split('.')
                .map(|part| match self.positions.get(part) {
                    Some(position) => position.to_string(),
                    None => part.to_string(),
                })
                .collect();
            error[0] = json!(path.join("."));
        }
        errors
    }
}

#[test]
fn models_are_validated_with_the_objects_they_refer_to() {
    let fixture = host::fixture("validation");
    let (mut failures, mut unsupported) = (Vec::new(), Vec::new());
    let cases = fixture["objects"].as_object().unwrap();
    for (name, case) in cases {
        let (extbase, _host) = extbase(&fixture);
        let mut graphs = Graphs {
            extbase: &extbase,
            positions: HashMap::new(),
        };
        let objects = graphs.objects(name);
        let results = case.as_array().unwrap();
        assert_eq!(objects.len(), results.len(), "{name}");
        for (index, (object, expected)) in objects.iter().zip(results).enumerate() {
            let class = object.schema().class_name().to_string();
            let result = extbase
                .validator_resolver()
                .get_base_validator_conjunction(&class)
                .and_then(|validator| validator.validate(&object.to_value(), &extbase))
                .map(|result| graphs.errors(&result));
            let what = format!("{name} {index}");
            compare_errors(&what, expected, result, &mut failures, &mut unsupported);
        }
    }
    host::assert_no_failures(cases.len(), &failures);
    host::assert_unsupported(unsupported, &[]);
}

/// A relation that must not be loaded.
struct NoLoader;

impl RelationLoader for NoLoader {
    fn fetch_related(&self, _: &Rc<DomainObject>, _: &str, _: &Value) -> Result<Vec<Value>> {
        panic!("loaded")
    }

    fn load_property_value(&self, _: &Rc<DomainObject>, _: &str, _: &Value) -> Result<Value> {
        panic!("loaded")
    }

    fn count_related(&self, _: &Rc<DomainObject>, _: &str, _: &Value) -> Result<Option<usize>> {
        panic!("loaded")
    }
}

#[test]
fn lazy_storages_are_not_loaded_to_be_validated() {
    let (extbase, _host) = extbase(&host::fixture("validation"));
    let node = extbase.create(NODE, vec!["a".into()]).unwrap();
    let children = ObjectStorage::lazy(node.clone(), "children", 1.into(), Rc::new(NoLoader));
    node.write("children", children.to_value()).unwrap();
    let validator = extbase
        .validator_resolver()
        .get_base_validator_conjunction(NODE)
        .unwrap();
    let result = validator.validate(&node.to_value(), &extbase).unwrap();
    assert!(!result.has_errors());
    assert!(!children.is_initialized());
}

#[test]
fn constraints_become_errors_like_upstream() {
    let fixture = host::fixture("validation");
    let (extbase, _host) = extbase(&fixture);
    let (mut failures, mut unsupported) = (Vec::new(), Vec::new());
    let cases = fixture["constraints"].as_array().unwrap();
    for case in cases {
        let arguments = &case["arguments"];
        let text = |json: &Json| json.as_str().map(str::to_string);
        let property = Property::new("value", Type::string().nullable()).public();
        let property = match case["constraint"].as_str().unwrap() {
            "Regex" => property.constraint(Regex {
                pattern: text(&arguments[0]).unwrap(),
                message: text(&arguments[1]).unwrap(),
            }),
            _ => property.constraint(Length {
                min: arguments["min"].as_i64(),
                max: arguments["max"].as_i64(),
                min_message: text(&arguments["minMessage"]),
                max_message: text(&arguments["maxMessage"]),
            }),
        };
        // A constraint validates as attribute of a property.
        let holder = Extension::new("holder")
            .class(ClassSchema::entity("Holder").property(property.default(Value::Null)));
        let registry = Registry::new([test_validators(), holder]);
        let extbase = Extbase::new(registry, extbase.services().clone());
        let object = extbase.create("Holder", Vec::new()).unwrap();
        object.write("value", value(&case["value"])).unwrap();
        let result = extbase
            .validator_resolver()
            .get_base_validator_conjunction("Holder")
            .and_then(|validator| validator.validate(&object.to_value(), &extbase))
            .map(|result| {
                let mut errors = dump_errors(&result);
                for error in errors.as_array_mut().unwrap() {
                    error[0] = json!("");
                }
                errors
            });
        let what = case.to_string();
        compare_errors(&what, case, result, &mut failures, &mut unsupported);
    }
    host::assert_no_failures(cases.len(), &failures);
    host::assert_unsupported(unsupported, &[]);
}
