//! The controllers.

use typo3_extbase::domain_object::DomainObject;
use typo3_extbase::mvc::{ActionArguments, ActionContext, Controller, Forward, Response};
use typo3_extbase::persistence::Repository;
use typo3_extbase::reflection::{ClassSchema, Method, ObjectAccess, Parameter, Type};
use typo3_extbase::{Extbase, Result};
use typo3_php::{Array, Value};

use super::class;

const BLOG: &str = class!("Domain\\Model\\Blog");
const POST: &str = class!("Domain\\Model\\Post");

fn blog() -> Parameter {
    Parameter::new("blog", Type::object(BLOG))
}

/// `getStructure()`: the properties of the entities by table and uid.
fn structure(entities: &Value, extbase: &Extbase) -> Result<Array> {
    let Value::Object(object) = entities else {
        unreachable!("no entities");
    };
    let mut structure = Array::new();
    for (_, entity) in object.iterate().unwrap_or_default() {
        let object = DomainObject::from_value(&entity).expect("an entity");
        let manager = extbase.persistence_manager();
        let data_map = manager.build_data_map(object.schema().class_name())?;
        let mut item = Array::new();
        for (name, value) in ObjectAccess::get_gettable_properties(&entity)?.iter() {
            let name = match name {
                typo3_php::Key::String(name) => std::str::from_utf8(name).unwrap(),
                typo3_php::Key::Int(_) => unreachable!("a property without name"),
            };
            let column = data_map
                .column_map(name)
                .map(|column| column.column_name.clone());
            let value = match value {
                Value::Object(object) if object.instance_of("Iterator") => {
                    structure_of(value, extbase)?
                }
                value => value.clone(),
            };
            item.insert(column.as_deref().unwrap_or(name), value);
        }
        let uid = object.uid().unwrap_or_default();
        structure.insert(format!("{}:{uid}", data_map.table_name).as_str(), item);
    }
    Ok(structure)
}

fn structure_of(entities: &Value, extbase: &Extbase) -> Result<Value> {
    Ok(structure(entities, extbase)?.into())
}

/// `getRuntimeIdentifier()`.
fn runtime_identifier(context: &ActionContext) -> String {
    let arguments: Vec<String> = context
        .request
        .arguments
        .iter()
        .map(|(name, value)| {
            let text = |value: &Value| typo3_fluid_typo3::php::value_to_string(value).unwrap();
            format!("{}={}", text(&name.to_value()), text(value))
        })
        .collect();
    let action = &context.request.action_name;
    format!("{action}({})", arguments.join(", "))
}

fn list(context: &mut ActionContext, repository: &Repository) -> Result<()> {
    let extbase = context.extbase.clone();
    let structure = structure(&repository.find_all()?.to_value()?, &extbase)?;
    let mut value = Array::new();
    value.insert(runtime_identifier(context).as_str(), structure);
    context.assign("value", value)
}

pub struct BlogController;

impl Controller for BlogController {
    fn schema(&self) -> ClassSchema {
        let post = || Parameter::new("blogPost", Type::object(POST));
        ClassSchema::controller(class!("Controller\\BlogController"))
            .method(Method::action("listAction"))
            .method(Method::action("detailsAction").parameter(
                Parameter::new("blog", Type::object(BLOG).nullable()).default(Value::Null),
            ))
            .method(Method::action("testSingleAction").parameter(blog()))
            .method(Method::action("testFormAction"))
            .method(Method::action("testForwardAction").parameter(post().ignore_validation()))
            .method(Method::action("testForwardTargetAction").parameter(post()))
            .method(
                Method::action("testRelatedObjectAction")
                    .parameter(blog())
                    .parameter(
                        Parameter::new("blogPost", Type::object(POST).nullable())
                            .default(Value::Null),
                    ),
            )
    }

    fn uses_json_view(&self) -> bool {
        true
    }

    fn error_flash_message(&self, _: &ActionContext) -> Option<String> {
        None
    }

    fn call_action(
        &self,
        method: &str,
        context: &mut ActionContext,
        arguments: &ActionArguments,
    ) -> Result<Response> {
        match method {
            "listAction" => {
                let extbase = context.extbase.clone();
                let persistence = extbase.persistence_manager();
                let repository = class!("Domain\\Repository\\BlogRepository");
                list(context, &persistence.repository(repository)?)?;
                context.html_response(None)
            }
            "testForwardAction" => Ok(Response::forward(Forward {
                arguments: Some(
                    [("blogPost", arguments.value("blogPost"))]
                        .into_iter()
                        .collect(),
                ),
                ..Forward::to("testForwardTarget")
            })),
            "detailsAction" => {
                let title = match arguments.object("blog") {
                    Some(blog) => blog.call("getTitle", Vec::new())?,
                    None => "".into(),
                };
                context.html_response(title.as_str())
            }
            "testSingleAction" => {
                let title = arguments
                    .required_object("blog")?
                    .call("getTitle", Vec::new())?;
                context.html_response(title.as_str())
            }
            "testFormAction" => context.html_response(Some("testFormAction")),
            "testForwardTargetAction" => context.html_response(Some("testForwardTargetAction")),
            "testRelatedObjectAction" => context.html_response(Some("testRelatedObject")),
            _ => context.unknown_action(method),
        }
    }
}

pub struct BlogPostEditingController;

impl Controller for BlogPostEditingController {
    fn schema(&self) -> ClassSchema {
        ClassSchema::controller(class!("Controller\\BlogPostEditingController"))
            .method(Method::action("listAction"))
            .method(Method::action("viewAction").parameter(blog()))
            .method(Method::action("editAction").parameter(blog().ignore_validation()))
            .method(Method::action("newAction"))
            .method(Method::action("persistAction").parameter(blog()))
            .method(Method::action("createAction").parameter(blog()))
    }

    fn call_action(
        &self,
        method: &str,
        context: &mut ActionContext,
        arguments: &ActionArguments,
    ) -> Result<Response> {
        let extbase = context.extbase.clone();
        let persistence = extbase.persistence_manager();
        let blogs = persistence.repository(class!("Domain\\Repository\\BlogRepository"))?;
        let categories =
            persistence.repository(class!("Domain\\Repository\\CategoryRepository"))?;
        match method {
            "listAction" => {
                context.assign("blogs", blogs.find_all()?.to_value()?)?;
                context.html_response(None)
            }
            "viewAction" => {
                context.assign("blog", arguments.value("blog"))?;
                context.html_response(None)
            }
            "editAction" => {
                let categories = categories.find_all()?;
                let mut select = Array::new();
                for category in categories.to_vec()? {
                    if let Some(uid) = category.uid() {
                        select.insert(uid, category.call("getTitle", Vec::new())?);
                    }
                }
                context.assign("categories", categories.to_value()?)?;
                context.assign("categoriesSelect", select)?;
                context.assign("blog", arguments.value("blog"))?;
                context.html_response(None)
            }
            "newAction" => {
                context.assign("blog", extbase.create(BLOG, Vec::new())?.to_value())?;
                context.assign("categories", categories.find_all()?.to_value()?)?;
                context.html_response(None)
            }
            "persistAction" => {
                blogs.update(&arguments.required_object("blog")?)?;
                context.redirect("list", None, None, &Array::new())
            }
            "createAction" => {
                let blog = arguments.required_object("blog")?;
                let pid = context.settings.get(&"pidNewRecords".into());
                blog.set_pid(pid.map_or(0, |pid| {
                    typo3_php::operators::to_int(pid, &mut typo3_php::Warnings(&mut Vec::new()))
                }))?;
                blogs.add(&blog)?;
                persistence.persist_all()?;
                context.redirect("list", None, None, &Array::new())
            }
            _ => context.unknown_action(method),
        }
    }
}

pub struct ContentController;

impl Controller for ContentController {
    fn schema(&self) -> ClassSchema {
        ClassSchema::controller(class!("Controller\\ContentController"))
            .method(Method::action("listAction"))
    }

    fn call_action(
        &self,
        method: &str,
        context: &mut ActionContext,
        _: &ActionArguments,
    ) -> Result<Response> {
        context.unknown_action(method)
    }
}
