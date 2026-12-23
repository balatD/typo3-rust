//! Replays what `Build/Scripts/rustFunctionalOracle.sh crates/extbase/oracle/MvcOracleTest.php`
//! recorded: the configurations of `JsonView`, paginations and controller aliases.

mod blog_example;

use std::rc::Rc;

use serde_json::Value as Json;
use typo3_core::Tca;
use typo3_database::Connection;
use typo3_extbase::domain_object::DomainObject;
use typo3_extbase::mvc::JsonView;
use typo3_extbase::mvc::extension_service::controller_alias;
use typo3_extbase::pagination::{Pagination, Paginator};
use typo3_extbase::{Extbase, HostServices, Registry, Result};
use typo3_fluid_typo3::RenderingContextFactory;
use typo3_fluid_typo3::date::PhpDateTime;
use typo3_fluid_typo3::resource::FalProvider;
use typo3_page::{Context, Globals};
use typo3_php::datetime::TimeZone;
use typo3_php::format::{JSON_UNESCAPED_SLASHES, JSON_UNESCAPED_UNICODE, json_encode};
use typo3_php::{Array, Key, Value};

const MODEL: &str = "TYPO3Tests\\BlogExample\\Domain\\Model\\";

fn fixture() -> Json {
    serde_json::from_str(include_str!("fixtures/mvc.json")).unwrap()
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
    Extbase::new(Registry::new([blog_example::extension()]), Rc::new(Clock))
}

fn blog(extbase: &Rc<Extbase>) -> Result<Value> {
    let create = |class: &str| extbase.create(&format!("{MODEL}{class}"), Vec::new());
    let blog: Rc<DomainObject> = create("Blog")?;
    blog.call("setTitle", vec!["A \"blog\"".into()])?;
    blog.call("setDescription", vec!["Größe".into()])?;
    for title in ["One", "Two"] {
        let post = create("Post")?;
        post.call("setTitle", vec![title.into()])?;
        post.call("setBlog", vec![blog.to_value()])?;
        blog.call("addPost", vec![post.to_value()])?;
    }
    Ok(blog.to_value())
}

/// 2013-08-15 15:25:30 in Los Angeles.
fn dates(extbase: &Rc<Extbase>) -> Result<Value> {
    let dates = extbase.create(&format!("{MODEL}DateExample"), Vec::new())?;
    let zone = TimeZone::parse("America/Los_Angeles").expect("a zone");
    let date = PhpDateTime::new(1_376_605_530, zone, false);
    dates.call("setDatetimeText", vec![Value::object(date)])?;
    Ok(dates.to_value())
}

fn value(json: &Json, extbase: &Rc<Extbase>) -> Result<Value> {
    Ok(match json {
        Json::Null => Value::Null,
        Json::Bool(value) => (*value).into(),
        Json::Number(number) => match number.as_i64() {
            Some(int) => int.into(),
            None => number.as_f64().unwrap().into(),
        },
        Json::String(name) if name == "$blog" => blog(extbase)?,
        Json::String(name) if name == "$dates" => dates(extbase)?,
        Json::String(string) => string.as_str().into(),
        Json::Array(_) | Json::Object(_) => array(json, extbase)?.into(),
    })
}

fn array(json: &Json, extbase: &Rc<Extbase>) -> Result<Array> {
    let mut array = Array::new();
    match json {
        Json::Object(object) => {
            for (key, element) in object {
                array.insert(Key::from_bytes(key.as_bytes()), value(element, extbase)?);
            }
        }
        list => {
            for element in list.as_array().unwrap() {
                array.push(value(element, extbase)?);
            }
        }
    }
    Ok(array)
}

#[test]
fn renders_json() {
    let extbase = extbase();
    for case in fixture()["json"].as_array().unwrap() {
        let mut view = JsonView::default();
        for (name, variable) in array(&case["variables"], &extbase).unwrap().iter() {
            let Key::String(name) = name else {
                unreachable!()
            };
            view.assign(std::str::from_utf8(name).unwrap(), variable.clone());
        }
        if let Some(names) = case["toRender"].as_array() {
            view.variables_to_render = names
                .iter()
                .map(|name| name.as_str().unwrap().to_owned())
                .collect();
        }
        view.configuration = array(&case["configuration"], &extbase).unwrap();
        match view.render(&extbase) {
            Ok(json) => assert_eq!(
                String::from_utf8(json).unwrap(),
                case["json"].as_str().unwrap(),
                "{case}"
            ),
            Err(error) => panic!("{case}: {error:?}"),
        }
    }
}

fn call(object: &Value, names: &[&str]) -> Json {
    let Value::Object(object) = object else {
        unreachable!()
    };
    let values: Array = names
        .iter()
        .map(|name| object.call_method(name, Vec::new()).unwrap())
        .collect();
    let json = json_encode(
        &values.into(),
        JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE,
    );
    serde_json::from_slice(&json.unwrap()).unwrap()
}

#[test]
fn paginates_arrays() {
    const NUMBERS: [&str; 7] = [
        "getPreviousPageNumber",
        "getNextPageNumber",
        "getFirstPageNumber",
        "getLastPageNumber",
        "getStartRecordNumber",
        "getEndRecordNumber",
        "getAllPageNumbers",
    ];
    for case in fixture()["pagination"].as_array().unwrap() {
        let input = &case["input"];
        let [items, size, page, links] = [0, 1, 2, 3].map(|i| input[i].as_i64().unwrap());
        let paginator = Paginator::of_array(&(1..=items).collect(), page, size).unwrap();
        let object = Value::object(paginator.clone());
        let getters = [
            "getPaginatedItems",
            "getCurrentPageNumber",
            "getNumberOfPages",
            "getKeyOfFirstPaginatedItem",
            "getKeyOfLastPaginatedItem",
        ];
        assert_eq!(call(&object, &getters), case["paginator"], "{input}");
        let simple = Value::object(Pagination::simple(paginator.clone()));
        assert_eq!(call(&simple, &NUMBERS), case["simple"], "{input}");
        let sliding = Value::object(Pagination::sliding_window(paginator, links));
        let getters = [
            &NUMBERS[..],
            &[
                "getDisplayRangeStart",
                "getDisplayRangeEnd",
                "getHasLessPages",
                "getHasMorePages",
                "getMaximumNumberOfLinks",
            ],
        ]
        .concat();
        assert_eq!(call(&sliding, &getters), case["sliding"], "{input}");
    }
}

#[test]
fn resolves_controller_aliases() {
    for (class, alias) in fixture()["aliases"].as_object().unwrap() {
        assert_eq!(controller_alias(class), alias.as_str().unwrap(), "{class}");
    }
}
