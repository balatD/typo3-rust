//! Compares the declared classes with what upstream's `ReflectionService` reports about their PHP
//! counterparts and replays the scenarios of `oracle/scenarios.php` on their objects.
//!
//! Regenerate the fixture with `Build/Scripts/rustOracle.sh extbase`.

mod blog_example;
mod showcase;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use indexmap::IndexMap;
use serde_json::{Value as Json, json};
use typo3_core::Tca;
use typo3_database::Connection;
use typo3_extbase::domain_object::DomainObject;
use typo3_extbase::error::{ErrorResult, Message, MessageKind};
use typo3_extbase::persistence::{LazyLoadingProxy, ObjectStorage, RelationLoader, SortDirection};
use typo3_extbase::reflection::{
    AuthorizeCallback, ClassSchema, Method, Parameter, Property, Type, ValidatorDefinition,
};
use typo3_extbase::event::EntityPersistedEvent;
use typo3_extbase::{Error, Extbase, Extension, HostServices, Registry, Result};
use typo3_fluid::{
    RenderingContext, StandardVariableProvider, TemplateView, VariableProvider, ViewHelperRegistry,
};
use typo3_fluid_typo3::RenderingContextFactory;
use typo3_fluid_typo3::date::PhpDateTime;
use typo3_fluid_typo3::resource::FalProvider;
use typo3_page::{Context, Globals};
use typo3_php::datetime::TimeZone;
use typo3_php::format::json_encode;
use typo3_php::{Array, Key, Value, Warnings, compare};

fn fixture() -> Json {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/oracle.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// A host without anything but a clock.
struct Clock;

impl HostServices for Clock {
    fn connection(&self) -> Rc<Connection> {
        unimplemented!()
    }
    fn tca(&self) -> Rc<Tca> {
        unimplemented!()
    }
    fn context(&self) -> Context {
        unimplemented!()
    }
    fn globals(&self) -> Globals {
        unimplemented!()
    }
    fn configuration_variables(&self) -> Array {
        unimplemented!()
    }
    fn persistence_classes(&self) -> Array {
        unimplemented!()
    }
    fn typoscript_setup(&self) -> Result<Rc<Array>> {
        unimplemented!()
    }
    fn request(&self) -> typo3_fluid_typo3::context::Request {
        unimplemented!()
    }
    fn fluid(&self) -> Rc<RenderingContextFactory> {
        unimplemented!()
    }
    fn files(&self) -> Result<Rc<dyn FalProvider>> {
        unimplemented!()
    }
    fn now(&self) -> i64 {
        1_700_000_000
    }
    fn timezone(&self) -> TimeZone {
        TimeZone::Utc
    }
}

fn extbase() -> Rc<Extbase> {
    let registry = Registry::new([blog_example::extension(), showcase::extension()]);
    Extbase::new(registry, Rc::new(Clock))
}

// Class schemas

fn dump_type(t: &Type) -> Json {
    let list = |types: Option<&Vec<Type>>| -> Vec<Json> {
        types.into_iter().flatten().map(dump_type).collect()
    };
    json!({
        "builtin": t.builtin.as_str(),
        "class": t.class_name,
        "nullable": t.nullable,
        "collection": t.is_collection(),
        "keys": list(t.collection.as_ref().map(|c| &c.keys)),
        "values": list(t.collection.as_ref().map(|c| &c.values)),
    })
}

fn dump_validators(validators: &[ValidatorDefinition]) -> Json {
    validators
        .iter()
        .map(|v| {
            json!({
                "options": dump(&v.options.clone().into(), &IndexMap::new(), false),
                "name": v.name,
                "className": v.class_name,
            })
        })
        .collect()
}

fn dump_property(property: &Property) -> Json {
    json!({
        "name": property.name(),
        "visibility": property.visibility().as_str(),
        "types": property.types().iter().map(dump_type).collect::<Vec<_>>(),
        "primaryType": property.primary_type().map(dump_type),
        "nullable": property.is_nullable(),
        "objectStorage": property.is_object_storage_type(),
        "lazy": property.is_lazy(),
        "transient": property.is_transient(),
        "cascade": property.cascade(),
        "validators": dump_validators(property.validators()),
        "fileUpload": property.file_upload_configuration().map(|upload| json!({
            "validation": dump(&upload.validation.clone().into(), &IndexMap::new(), false),
            "duplicationBehavior": upload.duplication_behavior.value(),
            "uploadFolder": upload.upload_folder,
            "addRandomSuffix": upload.add_random_suffix,
            "createUploadFolderIfNotExist": upload.create_upload_folder_if_not_exist,
        })),
    })
}

fn dump_parameter(parameter: &Parameter) -> Json {
    let default = parameter.default_value().cloned().unwrap_or(Value::Null);
    json!({
        "name": parameter.name(),
        "type": parameter.type_name(),
        "allowsNull": parameter.allows_null(),
        "optional": parameter.is_optional(),
        "hasDefaultValue": parameter.default_value().is_some(),
        "defaultValue": dump(&default, &IndexMap::new(), false),
        "ignoreValidation": parameter.ignores_validation(),
        "validators": dump_validators(parameter.validators()),
    })
}

fn dump_method(method: &Method) -> Json {
    let authorize = method.authorizations().iter().map(|authorize| {
        let groups = authorize.require_groups.iter();
        json!({
            "callback": authorize.callback.as_ref().map(|callback| match callback {
                AuthorizeCallback::Method(method) => json!(method),
                AuthorizeCallback::Class(class, method) => json!([class, method]),
            }),
            "requireLogin": authorize.require_login,
            "requireGroups": groups.map(|g| dump(g, &IndexMap::new(), false)).collect::<Vec<_>>(),
        })
    });
    json!({
        "visibility": method.visibility().as_str(),
        "parameters": method.parameters().iter().map(dump_parameter).collect::<Vec<_>>(),
        "authorize": authorize.collect::<Vec<_>>(),
        "rateLimit": method.rate_limit_configuration().map(|limit| json!({
            "limit": limit.limit,
            "interval": limit.interval,
            "policy": limit.policy,
            "message": limit.message,
        })),
    })
}

fn sorted<T: Ord>(items: impl Iterator<Item = T>) -> Vec<T> {
    let mut items: Vec<T> = items.collect();
    items.sort();
    items
}

fn compare_schema(class: &str, schema: &ClassSchema, expected: &Json) -> Vec<String> {
    let mut failures = Vec::new();
    let mut check = |what: String, actual: Json, expected: &Json| {
        if actual != *expected {
            failures.push(format!(
                "{class} {what}\n  expected {expected}\n  actual   {actual}"
            ));
        }
    };
    let properties = expected["properties"].as_array().unwrap();
    check(
        "properties".into(),
        schema.properties().map(Property::name).collect(),
        &properties.iter().map(|p| p["name"].clone()).collect(),
    );
    for property in properties {
        let name = property["name"].as_str().unwrap();
        let actual = schema.get_property(name).map(dump_property);
        check(name.into(), actual.unwrap_or_default(), property);
    }
    let methods = expected["methods"].as_object();
    let names = methods.into_iter().flatten().map(|(name, _)| name.as_str());
    check(
        "methods".into(),
        json!(sorted(schema.methods().map(Method::name))),
        &json!(sorted(names)),
    );
    for (name, method) in methods.into_iter().flatten() {
        let actual = schema.get_method(name).map(dump_method);
        check(format!("{name}()"), actual.unwrap_or_default(), method);
    }
    failures
}

fn assert_no_failures(count: usize, failures: &[String]) {
    assert!(
        failures.is_empty(),
        "{} of {count} differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn declared_models_match_the_reflected_ones() {
    let extbase = extbase();
    let fixture = fixture();
    let models = fixture["models"].as_object().unwrap();
    let mut failures = Vec::new();
    for (class, expected) in models {
        let schema = extbase.class_schema(class).unwrap();
        failures.extend(compare_schema(class, &schema, expected));
        let ancestors = json!(sorted(schema.ancestors().iter()));
        if ancestors != expected["ancestors"] {
            failures.push(format!("{class} ancestors {ancestors}"));
        }
        for (state, object) in [
            ("constructed", extbase.create(class, Vec::new())),
            ("skeleton", extbase.instantiate(class)),
        ] {
            let actual = dump(
                &object.unwrap().get_properties().into(),
                &IndexMap::new(),
                false,
            );
            if actual != expected[state] {
                failures.push(format!(
                    "{class} {state}\n  expected {}\n  actual   {actual}",
                    expected[state]
                ));
            }
        }
    }
    assert_eq!(models.len(), 23);
    assert_no_failures(models.len(), &failures);
}

#[test]
fn declared_actions_match_the_reflected_ones() {
    let extbase = extbase();
    let fixture = fixture();
    let controllers = fixture["controllers"].as_object().unwrap();
    let mut failures = Vec::new();
    for (class, expected) in controllers {
        extbase.registry().controller(class).unwrap();
        let schema = extbase.class_schema(class).unwrap();
        failures.extend(compare_schema(class, &schema, expected));
    }
    assert_eq!(controllers.len(), 4);
    assert_no_failures(controllers.len(), &failures);
}

#[test]
fn declared_enums_match() {
    let extbase = extbase();
    for (class, expected) in fixture()["enums"].as_object().unwrap() {
        let cases = extbase.registry().enumeration(class).unwrap();
        let actual: Json = cases
            .cases()
            .map(|case| match case {
                Value::Object(case) => json!([
                    dump(&case.property("name").unwrap(), &IndexMap::new(), false),
                    dump(&case.property("value").unwrap(), &IndexMap::new(), false),
                ]),
                _ => Json::Null,
            })
            .collect();
        assert_eq!(&actual, expected, "{class}");
    }
}

#[test]
fn declared_repositories_match() {
    let extbase = extbase();
    let fixture = fixture();
    let repositories = fixture["repositories"].as_object().unwrap();
    assert_eq!(repositories.len(), 10);
    for (class, expected) in repositories {
        let repository = extbase.registry().repository(class).unwrap();
        let orderings: Json = repository
            .default_orderings()
            .iter()
            .map(|(property, direction)| {
                json!([
                    property,
                    match direction {
                        SortDirection::Ascending => "ASC",
                        SortDirection::Descending => "DESC",
                    }
                ])
            })
            .collect();
        let actual = json!({
            "objectType": repository.object_type(),
            "defaultOrderings": {"array": orderings},
        });
        assert_eq!(&actual, expected, "{class}");
    }
}

#[test]
fn unknown_members_throw_like_upstream() {
    let fixture = fixture();
    let schema = extbase()
        .class_schema("TYPO3Tests\\BlogExample\\Domain\\Model\\UntypedPropertyExample")
        .unwrap();
    for (what, error) in [
        ("property", schema.get_property("missing").unwrap_err()),
        ("method", schema.get_method("missing").unwrap_err()),
        ("childType", schema.child_type("missing").unwrap_err()),
        (
            "untypedChildType",
            schema.child_type("untyped").unwrap_err(),
        ),
    ] {
        let Error::Exception(error) = error else {
            panic!("{what}: {error}")
        };
        let actual = json!([error.class, error.code, error.message]);
        assert_eq!(actual, fixture["lookups"][what], "{what}");
    }
}

#[test]
fn undeclared_classes_are_unsupported() {
    let extbase = extbase();
    let class = "TYPO3Tests\\BlogExample\\Domain\\Model\\Missing";
    let named = |error: Error| matches!(error, Error::Unsupported(what) if what.contains(class));
    assert!(extbase.class_schema(class).is_err_and(named));
    assert!(extbase.create(class, Vec::new()).is_err_and(named));
    let registry = extbase.registry();
    assert!(registry.controller(class).is_err_and(named));
    assert!(registry.repository(class).is_err_and(named));
    assert!(registry.validator(class).is_err_and(named));
    assert!(registry.type_converter(class).is_err_and(named));
}

#[test]
fn listeners_of_unknown_events_are_unsupported() {
    let unsupported = |result: Result<Extension>, name: &str| match result {
        Err(Error::Unsupported(what)) => assert!(what.contains(name), "{what}"),
        _ => panic!("a listener of {name} that is never called"),
    };
    let event = "TYPO3\\CMS\\Core\\Cache\\Event\\AddCacheTagEvent";
    let extension = || Extension::new("test");
    let listener = extension().event_listener(event, |_: &mut EntityPersistedEvent, _| Ok(()));
    unsupported(listener, event);
    let event = "TYPO3\\CMS\\Extbase\\Event\\Mvc\\BeforeActionCallEvent";
    let listener = extension().event_listener(event, |_: &mut EntityPersistedEvent, _| Ok(()));
    unsupported(listener, event);
}

// Scenarios

type Variables = IndexMap<String, Value>;

/// The relations a step gives its proxy; logs what is loaded.
struct Relations {
    related: Vec<Value>,
    has_many: bool,
    loads: Rc<RefCell<Vec<Json>>>,
}

impl Relations {
    fn log(&self, operation: &str, property: &str, field_value: &Value) {
        let value = dump(field_value, &IndexMap::new(), false);
        self.loads
            .borrow_mut()
            .push(json!([operation, property, value]));
    }
}

impl RelationLoader for Relations {
    fn fetch_related(
        &self,
        _: &Rc<DomainObject>,
        property: &str,
        field_value: &Value,
    ) -> Result<Vec<Value>> {
        self.log("fetch", property, field_value);
        Ok(self.related.clone())
    }

    fn load_property_value(
        &self,
        parent: &Rc<DomainObject>,
        property: &str,
        field_value: &Value,
    ) -> Result<Value> {
        let related = self.fetch_related(parent, property, field_value)?;
        Ok(related.first().cloned().unwrap_or(Value::Null))
    }

    fn count_related(
        &self,
        _: &Rc<DomainObject>,
        property: &str,
        field_value: &Value,
    ) -> Result<Option<usize>> {
        if !self.has_many {
            return Ok(None);
        }
        self.log("count", property, field_value);
        Ok(Some(self.related.len()))
    }
}

fn dump(value: &Value, variables: &Variables, dates: bool) -> Json {
    let object = match value {
        Value::Null => return Json::Null,
        Value::Bool(value) => return json!(value),
        Value::Int(value) => return json!(value),
        Value::Float(value) => return json!({"float": value.to_string()}),
        Value::String(value) => return json!(String::from_utf8_lossy(value)),
        Value::Array(array) => {
            let entries = array.iter().map(|(key, value)| {
                json!([
                    dump(&key.to_value(), variables, dates),
                    dump(value, variables, dates)
                ])
            });
            return json!({"array": entries.collect::<Vec<_>>()});
        }
        Value::Object(object) => object,
    };
    if let Some((name, _)) = variables
        .iter()
        .find(|(_, variable)| compare::identical(variable, value))
    {
        return json!({"is": name});
    }
    let class = object.class_name();
    if object.instance_of("UnitEnum") {
        let name = object.property("name").unwrap();
        return json!({"enum": format!("{class}::{}", name.as_str().unwrap())});
    }
    if let Some(date) = object
        .as_any()
        .and_then(|o| o.downcast_ref::<PhpDateTime>())
    {
        return if dates {
            json!({"class": class, "timestamp": date.get().timestamp})
        } else {
            json!({"class": class})
        };
    }
    if let Some(proxy) = LazyLoadingProxy::from_value(value) {
        return json!({"proxy": proxy.type_and_uid_string().unwrap()});
    }
    if let Some(storage) = ObjectStorage::from_value(value) {
        if !storage.is_initialized() {
            return json!({"lazy": class});
        }
        let items = storage.entries().unwrap().into_iter().map(|(object, inf)| {
            json!([
                dump(&object, variables, dates),
                dump(&inf, variables, dates)
            ])
        });
        let items: Vec<_> = items.collect();
        return json!({"class": class, "dirty": storage.is_dirty(), "items": items});
    }
    if let Some(object) = DomainObject::from_value(value) {
        return json!({"class": class, "uid": object.uid(), "clone": object.is_clone()});
    }
    if let Some(message) = Message::from_value(value) {
        return json!({
            "class": class,
            "message": message.message,
            "code": message.code,
            "arguments": dump(&message.arguments.clone().into(), variables, dates),
            "title": message.title,
        });
    }
    json!({"class": class})
}

struct Scenario {
    extbase: Rc<Extbase>,
    variables: Variables,
    /// The messages among the variables, shared with the results they are added to.
    messages: RefCell<HashMap<String, Rc<Message>>>,
    loads: Rc<RefCell<Vec<Json>>>,
}

impl Scenario {
    fn argument(&self, argument: &Json) -> Value {
        match argument {
            Json::Null => Value::Null,
            Json::Bool(value) => (*value).into(),
            Json::Number(number) => number
                .as_i64()
                .map_or_else(|| number.as_f64().unwrap().into(), Value::Int),
            Json::String(text) => text.as_str().into(),
            Json::Array(items) => Value::Array(items.iter().map(|i| self.argument(i)).collect()),
            Json::Object(object) => {
                if let Some(name) = object.get("ref") {
                    return self.variables[name.as_str().unwrap()].clone();
                }
                if let Some(date) = object.get("date") {
                    let timestamp = date.as_i64().unwrap();
                    return Value::object(PhpDateTime::new(timestamp, TimeZone::Utc, false));
                }
                let (class, case) = object["enum"].as_str().unwrap().split_once("::").unwrap();
                let cases = self.extbase.registry().enumeration(class).unwrap();
                cases.case(case).unwrap()
            }
        }
    }

    fn create(&self, name: &str, class: &str, arguments: Vec<Value>) -> Result<Value> {
        let kind = match class.strip_prefix("TYPO3\\CMS\\Extbase\\") {
            Some("Persistence\\ObjectStorage") => return Ok(ObjectStorage::new().to_value()),
            Some("Error\\Result") => return Ok(ErrorResult::new().to_value()),
            Some("Error\\Message") => MessageKind::Message,
            Some("Error\\Error") => MessageKind::Error,
            Some("Error\\Warning") => MessageKind::Warning,
            Some("Error\\Notice") => MessageKind::Notice,
            Some("Validation\\Error") => MessageKind::ValidationError,
            _ => return Ok(self.extbase.create(class, arguments)?.to_value()),
        };
        let Value::Int(code) = arguments[1] else {
            panic!("a message without code")
        };
        let mut message = Message::new(kind, arguments[0].as_str().unwrap(), code);
        if let Some(Value::Array(list)) = arguments.get(2) {
            message = message.with_arguments(list.clone());
        }
        if let Some(title) = arguments.get(3) {
            message = message.with_title(title.as_str().unwrap());
        }
        let message = Rc::new(message);
        let value = message.to_value();
        self.messages.borrow_mut().insert(name.to_owned(), message);
        Ok(value)
    }

    fn object(&self, name: &str) -> Rc<dyn typo3_php::Object> {
        match &self.variables[name] {
            Value::Object(object) => object.clone(),
            _ => panic!("{name} is no object"),
        }
    }

    fn all(&self) -> Array {
        self.variables
            .iter()
            .map(|(name, value)| (Key::from(name.as_str()), value.clone()))
            .collect()
    }

    /// `ErrorResult::add*()` are typed in Rust; its PHP methods are for templates only.
    fn call_result(&self, result: &ErrorResult, step: &Json) -> bool {
        let argument = step[3][0]["ref"].as_str().unwrap_or_default();
        let Some(message) = self.messages.borrow().get(argument).cloned() else {
            return false;
        };
        let method = step[2].as_str().unwrap();
        match method {
            "addError" => result.add_error(message),
            "addWarning" => result.add_warning(message),
            "addNotice" => result.add_notice(message),
            _ => return false,
        }
        true
    }

    fn step(&mut self, step: &Json) -> Result<Json> {
        let text = |index: usize| step[index].as_str().unwrap_or_default().to_owned();
        let arguments = |scenario: &Self| -> Vec<Value> {
            let list = step[3].as_array().into_iter().flatten();
            list.map(|argument| scenario.argument(argument)).collect()
        };
        let name = text(1);
        let created = match text(0).as_str() {
            "new" => self.create(&name, &text(2), arguments(self))?,
            "instantiate" => self.extbase.instantiate(&text(2))?.to_value(),
            "clone" => self.object(&text(2)).php_clone().unwrap(),
            operation @ ("proxy" | "lazyStorage") => {
                let parent = DomainObject::from_value(&self.variables[&text(2)]).unwrap();
                let related = step[5].as_array().unwrap().iter();
                let loader = Rc::new(Relations {
                    related: related
                        .map(|name| self.variables[name.as_str().unwrap()].clone())
                        .collect(),
                    has_many: text(6) == "HAS_MANY",
                    loads: self.loads.clone(),
                });
                let field_value = self.argument(&step[4]);
                if operation == "proxy" {
                    LazyLoadingProxy::new(parent, &text(3), field_value, loader).to_value()
                } else {
                    ObjectStorage::lazy(parent, &text(3), field_value, loader).to_value()
                }
            }
            "call" => {
                let arguments = arguments(self);
                if let Some(result) = ErrorResult::from_value(&self.variables[&name])
                    && self.call_result(&result, step)
                {
                    return Ok(Json::Null);
                }
                let result = self.object(&name).call_method(&text(2), arguments)?;
                let dumped = dump(&result, &self.variables, true);
                if let Some(variable) = step[4].as_str() {
                    self.variables.insert(variable.to_owned(), result);
                }
                return Ok(dumped);
            }
            "string" => {
                let string = self.object(&name).to_php_string().unwrap();
                return Ok(json!(String::from_utf8(string).unwrap()));
            }
            "json" => {
                let json = json_encode(&self.variables[&name], 0).unwrap();
                return Ok(json!(String::from_utf8(json).unwrap()));
            }
            "iterate" => {
                let items = self.object(&name).iterate().unwrap();
                return Ok(items
                    .iter()
                    .map(|(_, item)| dump(item, &self.variables, true))
                    .collect());
            }
            "count" => return Ok(json!(self.object(&name).count().unwrap())),
            "compare" => {
                let (a, b) = (&self.variables[&name], &self.variables[&text(2)]);
                let equal = compare::equals(a, b, &mut Warnings(&mut Vec::new()));
                return Ok(json!([equal, compare::identical(a, b)]));
            }
            "path" => {
                let provider = StandardVariableProvider::new(self.all().into());
                let value = provider.get_by_path(name.as_bytes())?;
                return Ok(dump(&value, &self.variables, true));
            }
            "render" => {
                let context = RenderingContext::new(ViewHelperRegistry::standalone());
                context.template_paths().set_template_source(name);
                let view = TemplateView::new(Some(context));
                view.assign_multiple(&self.all())?;
                return Ok(dump(&view.render(None)?, &self.variables, true));
            }
            operation => panic!("unknown step {operation}"),
        };
        self.variables.insert(name, created);
        Ok(Json::Null)
    }
}

/// PHP names the calling scope, which the Rust side does not know.
fn without_scope(message: &str) -> &str {
    message.split(" from ").next().unwrap()
}

#[test]
fn scenarios_match() {
    let fixture = fixture();
    let mut failures = Vec::new();
    let mut count = 0;
    for (name, steps) in fixture["scenarios"].as_object().unwrap() {
        let mut scenario = Scenario {
            extbase: extbase(),
            variables: IndexMap::new(),
            messages: RefCell::default(),
            loads: Rc::default(),
        };
        for step in steps.as_array().unwrap() {
            count += 1;
            let result = scenario.step(&step["step"]);
            let matches = match (&result, step.get("exception")) {
                (Ok(result), None) => *result == step["result"],
                (Err(Error::Exception(actual)), Some(expected)) => {
                    actual.class == expected[0].as_str().unwrap()
                        && actual.code == expected[1].as_i64().unwrap()
                        && without_scope(&actual.message)
                            == without_scope(expected[2].as_str().unwrap())
                }
                _ => false,
            };
            let loads = Json::Array(scenario.loads.take());
            if !matches || loads != step["loads"] {
                failures.push(format!(
                    "{name}: {}\n  expected {}{} {}\n  actual   {result:?} {loads}",
                    step["step"],
                    step["result"],
                    step.get("exception").unwrap_or(&Json::Null),
                    step["loads"]
                ));
            }
            assert!(scenario.extbase.take_reported_error().is_none());
        }
    }
    assert_eq!(count, 486);
    assert_no_failures(count, &failures);
}

/// Errors in templates' `foreach` and `count()` of a lazy relation must not get lost.
#[test]
fn failing_lazy_relations_report_their_error() {
    struct Failing;
    impl RelationLoader for Failing {
        fn fetch_related(&self, _: &Rc<DomainObject>, _: &str, _: &Value) -> Result<Vec<Value>> {
            Err(Error::unsupported("this relation"))
        }
        fn load_property_value(&self, _: &Rc<DomainObject>, _: &str, _: &Value) -> Result<Value> {
            Err(Error::unsupported("this relation"))
        }
        fn count_related(&self, _: &Rc<DomainObject>, _: &str, _: &Value) -> Result<Option<usize>> {
            Err(Error::unsupported("this relation"))
        }
    }
    let extbase = extbase();
    let class = "TYPO3Tests\\BlogExample\\Domain\\Model\\Blog";
    let blog = extbase.create(class, Vec::new()).unwrap();
    let storage = ObjectStorage::lazy(blog.clone(), "posts", 1.into(), Rc::new(Failing));
    let proxy = LazyLoadingProxy::new(blog.clone(), "administrator", 1.into(), Rc::new(Failing));
    blog.write("administrator", proxy.to_value()).unwrap();
    let expected = Error::unsupported("this relation");

    use typo3_php::Object;
    assert!(storage.count().is_none());
    assert_eq!(extbase.take_reported_error().as_ref(), Some(&expected));
    assert!(proxy.to_php_string().is_none());
    assert_eq!(extbase.take_reported_error().as_ref(), Some(&expected));
    assert_eq!(
        Error::from(proxy.call_method("getName", Vec::new()).unwrap_err()),
        expected
    );
}

/// Models refer to each other; releasing them frees the memory at the end of a request.
#[test]
fn released_objects_are_freed() {
    let extbase = extbase();
    let model = "TYPO3Tests\\BlogExample\\Domain\\Model\\";
    let blog = extbase.create(&format!("{model}Blog"), Vec::new()).unwrap();
    let post = extbase.create(&format!("{model}Post"), Vec::new()).unwrap();
    blog.call("addPost", vec![post.to_value()]).unwrap();
    post.call("setBlog", vec![blog.to_value()]).unwrap();
    let weak = Rc::downgrade(&post);
    blog.release();
    post.release();
    drop((blog, post));
    assert!(weak.upgrade().is_none());
}
