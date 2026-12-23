//! `Backend\ModuleController` and `SecondController`, the controllers of the backend modules.

use typo3_extbase::configuration::ConfigurationType;
use typo3_extbase::mvc::{
    ActionArguments, ActionContext, ActionTarget, Controller, Forward, Response, UriBuilder,
};
use typo3_extbase::reflection::{Authorize, ClassSchema, Method, Parameter, RateLimit, Type};
use typo3_extbase::{Error, Result};
use typo3_fluid_typo3::messaging::{FlashMessage, Severity};
use typo3_php::array::ArrayPath;
use typo3_php::format::{JSON_UNESCAPED_SLASHES, json_encode};
use typo3_php::{Array, Value};

use super::class;
use super::upload_extension::{REPOSITORY, SINGLE_FILE};

/// `$this->request->getArguments()` without the token of the backend route.
fn request_arguments(context: &ActionContext) -> Array {
    let mut arguments = context.request.arguments.clone();
    arguments.remove(&"token".into());
    arguments
}

fn json(value: Array, flags: u32) -> String {
    String::from_utf8(json_encode(&value.into(), flags).unwrap()).unwrap()
}

pub struct ModuleController;

impl ModuleController {
    fn info(&self, context: &ActionContext) -> Result<String> {
        let framework = context.extbase.configuration_manager().get_configuration(
            ConfigurationType::Framework,
            None,
            None,
        )?;
        let request = &context.request;
        let info: Array = [
            ("extension", Value::from(request.extension_name.as_str())),
            ("plugin", request.plugin_name.as_str().into()),
            ("controller", request.controller_name.as_str().into()),
            ("action", request.action_name.as_str().into()),
            ("format", request.format.as_str().into()),
            ("arguments", request_arguments(context).into()),
            ("framework", framework.into()),
        ]
        .into_iter()
        .collect();
        Ok(json(info, 0))
    }

    fn uris(&self, context: &mut ActionContext) -> Result<String> {
        type Configure = fn(&mut UriBuilder) -> Result<String>;
        fn to<'a>(action: &'a str) -> ActionTarget<'a> {
            ActionTarget {
                action: Some(action),
                ..ActionTarget::default()
            }
        }
        let list: &[(&str, Configure)] = &[
            ("plain", |b| b.uri_for(&ActionTarget::default())),
            ("action", |b| {
                let mut arguments: Array = [("a", 1)].into_iter().collect();
                arguments.set_at(&["b", "c"], "ä");
                b.uri_for(&ActionTarget {
                    arguments,
                    ..to("info")
                })
            }),
            ("controller", |b| {
                b.uri_for(&ActionTarget {
                    controller: Some("Second"),
                    ..to("show")
                })
            }),
            ("unknown", |b| b.uri_for(&to("nowhere"))),
            ("other module", |b| {
                b.uri_for(&ActionTarget {
                    controller: Some("Second"),
                    plugin: Some("oracle_admin"),
                    ..to("show")
                })
            }),
            ("absolute", |b| {
                b.create_absolute_uri = true;
                b.section = "top".into();
                b.uri_for(&to("info"))
            }),
            ("query string", |b| {
                b.add_query_string = true.into();
                b.uri_for(&to("info"))
            }),
            ("excluded", |b| {
                b.add_query_string = true.into();
                b.arguments_to_be_excluded_from_query_string = vec!["id".into(), "token".into()];
                b.uri_for(&to("info"))
            }),
            ("format", |b| {
                b.format = "xml".into();
                b.uri_for(&to("info"))
            }),
            ("route", |b| {
                b.arguments.insert("route", "web_layout");
                b.arguments.insert("id", 2);
                b.build()
            }),
        ];
        let mut uris = Array::new();
        for (name, configure) in list {
            uris.insert(*name, configure(context.uri_builder.reset())?);
        }
        Ok(json(uris, JSON_UNESCAPED_SLASHES))
    }
}

impl Controller for ModuleController {
    fn schema(&self) -> ClassSchema {
        let mut schema = ClassSchema::controller(class!("Controller\\Backend\\ModuleController"))
            .method(
                Method::action("createFileAction")
                    .parameter(Parameter::new("item", Type::object(SINGLE_FILE))),
            )
            .method(Method::action("guardedAction").authorize(Authorize {
                require_login: true,
                ..Authorize::default()
            }))
            .method(Method::action("limitedAction").rate_limit(RateLimit {
                limit: 1,
                interval: "1 hour".into(),
                ..RateLimit::default()
            }));
        for name in [
            "index",
            "plain",
            "info",
            "uris",
            "flash",
            "messages",
            "redirect",
            "forward",
            "status",
            "failed",
            "json",
            "form",
            "exception",
            "secret",
            "newFile",
        ] {
            schema = schema.method(Method::action(&format!("{name}Action")));
        }
        schema
    }

    fn call_action(
        &self,
        method: &str,
        context: &mut ActionContext,
        arguments: &ActionArguments,
    ) -> Result<Response> {
        let shown_now = |message: &str, severity| FlashMessage {
            message: message.into(),
            title: String::new(),
            severity,
            store_in_session: false,
        };
        match method {
            "indexAction" => {
                let items: Array = [("a", "One"), ("b", "<Two>")].into_iter().collect();
                let mut view = context.module_view("Backend/Module/Index");
                view.title = "Oracle".into();
                view.title_context = "Index".into();
                view.variables.insert("items", items);
                view.variables.insert("settings", context.settings.clone());
                Ok(context.module_response(view))
            }
            "plainAction" | "formAction" => context.html_response(None),
            "infoAction" => {
                let info = self.info(context)?;
                context.json_response(Some(&info))
            }
            "urisAction" => {
                let uris = self.uris(context)?;
                context.json_response(Some(&uris))
            }
            "flashAction" => {
                context.add_flash_message("Saved <b>", "Title", 0)?;
                context.enqueue_flash_message(shown_now("Never shown", Severity::Error))?;
                context.redirect("messages", None, None, &Array::new())
            }
            "messagesAction" => {
                let mut view = context.module_view("Backend/Module/Messages");
                view.shows_flash_messages = true;
                context.enqueue_flash_message(shown_now("Now", Severity::Warning))?;
                Ok(context.module_response(view))
            }
            "redirectAction" => {
                let arguments = [("a", 1)].into_iter().collect();
                context.redirect("show", Some("Second"), None, &arguments)
            }
            "forwardAction" => Ok(Response::forward(Forward {
                controller_name: Some("Second".into()),
                arguments: Some([("x", "forwarded")].into_iter().collect()),
                ..Forward::to("show")
            })),
            "statusAction" => Err(context.throw_status(410, "Gone", Some("Gone away"))),
            "failedAction" => Ok(context
                .html_response(Some("failed"))?
                .with_status(409)
                .with_header("X-Module", "oracle")),
            "jsonAction" => context.json_response(Some("{\"json\":true}")),
            "guardedAction" => context.html_response(Some("guarded")),
            "limitedAction" => context.html_response(Some("limited")),
            "exceptionAction" => Err(Error::new(
                "DomainException",
                1766500001,
                "Failure of the module",
            )),
            "newFileAction" => {
                let item = context.extbase.create(SINGLE_FILE, Vec::new())?;
                context.assign("item", item.to_value())?;
                context.html_response(None)
            }
            "createFileAction" => {
                let item = arguments.required_object("item")?;
                item.set_pid(2)?;
                let extbase = context.extbase.clone();
                extbase
                    .persistence_manager()
                    .repository(REPOSITORY)?
                    .add(&item)?;
                context.redirect("info", None, None, &Array::new())
            }
            "secretAction" => context.html_response(Some("secret")),
            _ => context.unknown_action(method),
        }
    }
}

pub struct SecondController;

impl Controller for SecondController {
    fn schema(&self) -> ClassSchema {
        ClassSchema::controller(class!("Controller\\SecondController"))
            .method(Method::action("indexAction"))
            .method(Method::action("showAction"))
    }

    fn call_action(
        &self,
        method: &str,
        context: &mut ActionContext,
        _: &ActionArguments,
    ) -> Result<Response> {
        match method {
            "indexAction" => context.html_response(Some("second index")),
            "showAction" => {
                let arguments = json(request_arguments(context), 0);
                let html = format!("show {} {arguments}", context.request.plugin_name);
                context.html_response(Some(&html))
            }
            _ => context.unknown_action(method),
        }
    }
}
