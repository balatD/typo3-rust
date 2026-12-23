//! `PluginController`, `OtherController`, `JsonController` and `PresetController`.

use typo3_extbase::configuration::ConfigurationType;
use typo3_extbase::mvc::{
    ActionArguments, ActionContext, ActionTarget, Controller, Forward, Redirect, Response,
    UriBuilder, View,
};
use typo3_extbase::pagination::{Pagination, Paginator};
use typo3_extbase::persistence::SortDirection;
use typo3_extbase::reflection::{ClassSchema, Method, Parameter, Type};
use typo3_extbase::{Error, Result};
use typo3_fluid_typo3::messaging::{FlashMessage, Severity};
use typo3_php::array::ArrayPath;
use typo3_php::format::{JSON_UNESCAPED_SLASHES, JSON_UNESCAPED_UNICODE, json_encode};
use typo3_php::{Array, Value};

use super::class;

/// `$this->request->getArgument($name)` as string.
fn raw(context: &ActionContext, name: &str, default: &str) -> String {
    match context.request.argument(name) {
        Some(value) => typo3_fluid_typo3::php::value_to_string(value).unwrap(),
        None => default.to_owned(),
    }
}

fn number(context: &ActionContext, name: &str, default: i64) -> i64 {
    context
        .request
        .argument(name)
        .map_or(default, typo3_fluid_typo3::php::to_int)
}

fn json(value: impl Into<Value>) -> String {
    let json = json_encode(
        &value.into(),
        JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE,
    );
    let json = String::from_utf8(json.unwrap()).unwrap();
    format!("<pre>{}</pre>", typo3_fluid_typo3::php::hsc(&json))
}

fn exec_time(context: &ActionContext) -> i64 {
    context.extbase.services().fluid().services().exec_time
}

pub struct PluginController;

impl PluginController {
    fn info(&self, context: &ActionContext) -> Result<String> {
        let request = &context.request;
        let mut framework = context.extbase.configuration_manager().get_configuration(
            ConfigurationType::Framework,
            None,
            None,
        )?;
        framework.unset_at(&["controllerConfiguration"]);
        let original = request.original_request.as_ref();
        let info: Array = [
            ("extension", Value::from(request.extension_name.as_str())),
            ("plugin", request.plugin_name.as_str().into()),
            ("controller", request.controller_name.as_str().into()),
            ("class", request.controller_class.as_str().into()),
            ("action", request.action_name.as_str().into()),
            ("format", request.format.as_str().into()),
            ("arguments", request.arguments.clone().into()),
            (
                "original",
                original.map(|request| request.action_name.as_str()).into(),
            ),
            ("settings", context.settings.clone().into()),
            ("framework", framework.into()),
        ]
        .into_iter()
        .collect();
        Ok(json(info))
    }

    fn uris(&self, context: &mut ActionContext) -> Result<String> {
        type Configure = fn(&mut UriBuilder) -> Result<String>;
        fn to<'a>(action: &'a str) -> ActionTarget<'a> {
            ActionTarget {
                action: Some(action),
                ..ActionTarget::default()
            }
        }
        fn other<'a>(action: &'a str, controller: &'a str) -> ActionTarget<'a> {
            ActionTarget {
                controller: Some(controller),
                ..to(action)
            }
        }
        fn with(action: &str, arguments: Array) -> ActionTarget<'_> {
            ActionTarget {
                arguments,
                ..to(action)
            }
        }
        let list: &[(&str, Configure)] = &[
            ("plain", |b| b.uri_for(&ActionTarget::default())),
            ("action", |b| b.uri_for(&to("list"))),
            ("arguments", |b| {
                let mut arguments: Array = [("a", 1)].into_iter().collect();
                arguments.set_at(&["b", "c"], "ä & ö");
                arguments.set_at(&["b", "d"], Value::Null);
                b.uri_for(&with("info", arguments))
            }),
            ("other controller", |b| b.uri_for(&other("index", "Other"))),
            ("other plugin by action", |b| {
                b.uri_for(&other("second", "Other"))
            }),
            ("ambiguous plugin", |b| {
                b.uri_for(&ActionTarget {
                    extension: Some("RustOracleExtbase"),
                    ..other("info", "Other")
                })
            }),
            ("unknown action", |b| b.uri_for(&to("unknown"))),
            ("plugin name", |b| {
                b.uri_for(&ActionTarget {
                    plugin: Some("Second"),
                    ..other("second", "Other")
                })
            }),
            ("other extension", |b| {
                b.uri_for(&ActionTarget {
                    extension: Some("BlogExample"),
                    ..other("list", "Blog")
                })
            }),
            ("unknown extension", |b| {
                b.uri_for(&ActionTarget {
                    extension: Some("Nowhere"),
                    plugin: Some("Any"),
                    ..other("list", "Blog")
                })
            }),
            ("page", |b| {
                b.target_page_uid = Some(2);
                b.uri_for(&to("list"))
            }),
            ("restricted page", |b| {
                b.target_page_uid = Some(3);
                b.uri_for(&to("list"))
            }),
            ("linked restricted page", |b| {
                b.target_page_uid = Some(3);
                b.link_access_restricted_pages = true;
                b.uri_for(&to("list"))
            }),
            ("missing page", |b| {
                b.target_page_uid = Some(4711);
                b.uri_for(&to("list"))
            }),
            ("page type", |b| {
                b.target_page_type = 98;
                b.uri_for(&to("list"))
            }),
            ("format", |b| {
                b.format = "xml".into();
                b.uri_for(&to("list"))
            }),
            ("mapped format", |b| {
                b.format = "txt".into();
                b.uri_for(&to("list"))
            }),
            ("section", |b| {
                b.section = "top".into();
                b.uri_for(&to("list"))
            }),
            ("absolute", |b| {
                b.create_absolute_uri = true;
                b.uri_for(&to("list"))
            }),
            ("absolute scheme", |b| {
                b.create_absolute_uri = true;
                b.absolute_uri_scheme = Some("https".into());
                b.uri_for(&to("list"))
            }),
            ("language", |b| {
                b.language = Some("1".into());
                b.uri_for(&to("list"))
            }),
            ("no cache", |b| {
                b.no_cache = true;
                b.uri_for(&to("list"))
            }),
            ("prefix", |b| {
                b.argument_prefix = Some("my".into());
                b.uri_for(&with("list", [("a", 1)].into_iter().collect()))
            }),
            ("additional", |b| {
                b.arguments.set_at(&["foo", "bar"], "baz");
                b.arguments.set_at(&["tx_rustoracleextbase_main", "a"], 0);
                b.arguments.set_at(&["tx_rustoracleextbase_main", "b"], 2);
                b.uri_for(&with("info", [("a", 1)].into_iter().collect()))
            }),
            ("query string", |b| {
                b.add_query_string = true.into();
                b.uri_for(&to("list"))
            }),
            ("untrusted query string", |b| {
                b.add_query_string = "untrusted".into();
                b.uri_for(&to("list"))
            }),
            ("excluded query string", |b| {
                b.add_query_string = "untrusted".into();
                b.arguments_to_be_excluded_from_query_string =
                    vec!["tx_rustoracleextbase_main[keep]".into(), "cHash".into()];
                b.uri_for(&to("list"))
            }),
            ("page without plugin", |b| {
                b.target_page_uid = Some(2);
                b.arguments.insert("x", "y");
                b.build()
            }),
        ];
        let mut uris = Array::new();
        for (name, configure) in list {
            let uri: Value = match configure(context.uri_builder.reset()) {
                Ok(uri) => uri.into(),
                Err(Error::Exception(exception)) => exception.code.into(),
                Err(error) => return Err(error),
            };
            uris.insert(*name, uri);
        }
        Ok(json(uris))
    }
}

impl Controller for PluginController {
    fn schema(&self) -> ClassSchema {
        let mut schema = ClassSchema::controller(class!("Controller\\PluginController")).method(
            Method::action("typedAction")
                .parameter(Parameter::new("title", Type::string()))
                .parameter(Parameter::new("number", Type::int()).default(5))
                .parameter(Parameter::new("flag", Type::bool()).default(false))
                .parameter(Parameter::new("list", Type::array().nullable()).default(Value::Null)),
        );
        for name in [
            "list",
            "info",
            "uncached",
            "forward",
            "loop",
            "redirect",
            "redirectUri",
            "status",
            "header",
            "failed",
            "json",
            "flash",
            "messages",
            "translate",
            "pages",
            "blogs",
            "form",
            "fields",
            "layout",
            "withoutTemplate",
            "assets",
            "uris",
            "exception",
        ] {
            schema = schema.method(Method::action(&format!("{name}Action")));
        }
        schema
    }

    fn initialize_action(&self, method: &str, context: &mut ActionContext) -> Result<()> {
        context.settings.insert("initialized", method);
        Ok(())
    }

    fn call_action(
        &self,
        method: &str,
        context: &mut ActionContext,
        arguments: &ActionArguments,
    ) -> Result<Response> {
        match method {
            "listAction" => {
                let items: Array = [("first", "One"), ("second", "Two & <b>three</b>")]
                    .into_iter()
                    .collect();
                context.assign("items", items)?;
                context.html_response(None)
            }
            "infoAction" => {
                let info = self.info(context)?;
                context.html_response(Some(&info))
            }
            "uncachedAction" => {
                let html = format!("<p>uncached at {}</p>", exec_time(context));
                context.html_response(Some(&html))
            }
            "forwardAction" => {
                let mut forward = Forward::to(&raw(context, "to", "info"));
                for (name, target) in [
                    ("controllerName", &mut forward.controller_name),
                    ("extensionName", &mut forward.extension_name),
                ] {
                    if context.request.argument(name).is_some() {
                        *target = Some(raw(context, name, ""));
                    }
                }
                if context.request.argument("keep").is_none() {
                    let mut arguments = Array::new();
                    arguments.insert("forwarded", "yes");
                    let mut list: Array = [1].into_iter().collect();
                    list.insert("two", Value::Null);
                    arguments.insert("list", list);
                    arguments.insert("@action", "dropped");
                    forward.arguments = Some(arguments);
                }
                Ok(Response::forward(forward))
            }
            "loopAction" => Ok(Response::forward(Forward::to("loop"))),
            "redirectAction" => {
                let [to, controller, extension] = [
                    ("to", "info"),
                    ("controllerName", ""),
                    ("extensionName", ""),
                ]
                .map(|(name, default)| raw(context, name, default));
                let page_uid = context.request.argument("pageUid").is_some();
                let page_uid = page_uid.then(|| number(context, "pageUid", 0));
                let status = number(context, "statusCode", 303) as u16;
                let arguments = context.request.argument("with").cloned();
                context.redirect_to(&Redirect {
                    target: ActionTarget {
                        action: Some(&to),
                        controller: Some(controller.as_str()).filter(|name| !name.is_empty()),
                        extension: Some(extension.as_str()).filter(|name| !name.is_empty()),
                        plugin: None,
                        arguments: typo3_php::operators::to_array(
                            &arguments.unwrap_or(Value::Null),
                        ),
                    },
                    page_uid,
                    status,
                })
            }
            "redirectUriAction" => {
                let uri = raw(context, "uri", "");
                context.redirect_to_uri(&uri)
            }
            "statusAction" => Err(match context.request.argument("content") {
                Some(_) => context.throw_status(410, "Gone", Some(&raw(context, "content", ""))),
                None => context.throw_status(503, "Busy", None),
            }),
            "headerAction" => {
                let mut response = context.html_response(Some("<p>with headers</p>"))?;
                response.headers.push(("X-Plugin".into(), "one".into()));
                response.headers.push(("X-Plugin".into(), "two".into()));
                Ok(response.with_header("Cache-Control", "plugin"))
            }
            "failedAction" => {
                let html = format!("<p>failed at {}</p>", exec_time(context));
                let status = number(context, "statusCode", 404) as u16;
                Ok(context.html_response(Some(&html))?.with_status(status))
            }
            "jsonAction" => context.json_response(Some("{\"json\":true}")),
            "flashAction" => {
                context.add_flash_message("Kept for \"later\"", "Session", 0)?;
                context.enqueue_flash_message(FlashMessage {
                    message: "Shown now".into(),
                    title: String::new(),
                    severity: Severity::Warning,
                    store_in_session: false,
                })?;
                if context.request.argument("to").is_some() {
                    let to = raw(context, "to", "");
                    return context.redirect(&to, None, None, &Array::new());
                }
                context.html_response(Some("<p>flash</p>"))
            }
            "messagesAction" => {
                if context.request.argument("add").is_some() {
                    context.enqueue_flash_message(FlashMessage {
                        message: raw(context, "add", ""),
                        title: "Added".into(),
                        severity: Severity::Error,
                        store_in_session: false,
                    })?;
                }
                context.html_response(None)
            }
            "pagesAction" => {
                let paginator = Paginator::of_array(
                    &(1..=23).collect(),
                    number(context, "page", 1),
                    number(context, "size", 5),
                )?;
                let links = number(context, "links", 3);
                context.assign("paginator", Value::object(paginator.clone()))?;
                context.assign(
                    "simple",
                    Value::object(Pagination::simple(paginator.clone())),
                )?;
                context.assign(
                    "sliding",
                    Value::object(Pagination::sliding_window(paginator, links)),
                )?;
                context.html_response(None)
            }
            "blogsAction" => {
                let extbase = context.extbase.clone();
                let blogs = "TYPO3Tests\\BlogExample\\Domain\\Repository\\BlogRepository";
                let mut query = extbase
                    .persistence_manager()
                    .repository(blogs)?
                    .create_query()?
                    .set_orderings([("uid", SortDirection::Ascending)]);
                query.settings.respect_storage_page = false;
                let paginator = Paginator::of_query_result(
                    &query.execute()?,
                    number(context, "page", 1),
                    number(context, "size", 2),
                )?;
                let links = number(context, "links", 3);
                context.assign("paginator", Value::object(paginator.clone()))?;
                context.assign(
                    "simple",
                    Value::object(Pagination::simple(paginator.clone())),
                )?;
                context.assign(
                    "sliding",
                    Value::object(Pagination::sliding_window(paginator, links)),
                )?;
                context.html_response(None)
            }
            "fieldsAction" => {
                let mut options = Array::new();
                options.insert("a", "Option A");
                options.insert("b", "Option <B>");
                options.insert(3, "Three");
                context.assign("options", options)?;
                context.html_response(None)
            }
            "translateAction"
            | "formAction"
            | "layoutAction"
            | "withoutTemplateAction"
            | "assetsAction" => context.html_response(None),
            "urisAction" => {
                let uris = self.uris(context)?;
                context.html_response(Some(&uris))
            }
            "typedAction" => {
                let values: Array = ["title", "number", "flag", "list"]
                    .map(|name| arguments.value(name))
                    .into_iter()
                    .collect();
                context.html_response(Some(&json(values)))
            }
            "exceptionAction" => Err(Error::new(
                "DomainException",
                1766500000,
                "Failure of the plugin",
            )),
            _ => context.unknown_action(method),
        }
    }
}

pub struct OtherController;

impl Controller for OtherController {
    fn schema(&self) -> ClassSchema {
        ["index", "info", "second", "guarded", "secret"]
            .iter()
            .fold(
                ClassSchema::controller(class!("Controller\\OtherController")),
                |schema, name| schema.method(Method::action(&format!("{name}Action"))),
            )
    }

    fn call_action(
        &self,
        method: &str,
        context: &mut ActionContext,
        _: &ActionArguments,
    ) -> Result<Response> {
        match method {
            "indexAction" => context.html_response(None),
            "infoAction" => {
                let encode = |value: Array| {
                    String::from_utf8(json_encode(&value.into(), 0).unwrap()).unwrap()
                };
                let info = format!(
                    "{}/{}/{}/{}",
                    context.request.plugin_name,
                    context.request.controller_name,
                    encode(context.request.arguments.clone()),
                    encode(context.settings.clone())
                );
                let html = format!("<p>{}</p>", typo3_fluid_typo3::php::hsc(&info));
                context.html_response(Some(&html))
            }
            "secondAction" => context.html_response(Some("<p>second</p>")),
            "guardedAction" => context.html_response(Some("<p>guarded</p>")),
            "secretAction" => context.html_response(Some("<p>secret</p>")),
            _ => context.unknown_action(method),
        }
    }
}

pub struct JsonController;

impl Controller for JsonController {
    fn schema(&self) -> ClassSchema {
        ClassSchema::controller(class!("Controller\\JsonController"))
            .method(Method::action("valuesAction"))
            .method(Method::action("namedAction"))
    }

    fn uses_json_view(&self) -> bool {
        true
    }

    fn call_action(
        &self,
        method: &str,
        context: &mut ActionContext,
        _: &ActionArguments,
    ) -> Result<Response> {
        let names = |names: &[&str]| names.iter().copied().collect::<Array>();
        let mut configuration = Array::new();
        let mut render = vec!["value".to_owned()];
        if method == "valuesAction" {
            let mut value = Array::new();
            value.insert("a", 1);
            value.insert("ü", "ö/");
            let list: Array = [Value::Float(1.5), Value::Null, true.into()]
                .into_iter()
                .collect();
            value.insert("list", list);
            value.insert("hidden", "x");
            context.assign("value", value)?;
            configuration.set_at(&["value", "_exclude"], names(&["hidden"]));
        } else {
            let pair = |p: i64, q: i64| [("p", p), ("q", q)].into_iter().collect::<Array>();
            let one: Array = [("x", pair(1, 2)), ("y", pair(3, 4))].into_iter().collect();
            let three: Array = [("a", 1), ("b", 2)].into_iter().collect();
            context.assign("one", one)?;
            context.assign("two", "second")?;
            context.assign("three", three)?;
            configuration.set_at(&["one", "_descendAll", "_only"], names(&["q"]));
            configuration.set_at(&["three", "_only"], names(&["b"]));
            render = ["one", "two", "three", "missing", "settings"]
                .map(str::to_owned)
                .to_vec();
        }
        if let View::Json(view) = &mut context.view {
            view.configuration = configuration;
            view.variables_to_render = render;
        }
        context.json_response(None)
    }
}

pub struct PresetController;

impl Controller for PresetController {
    fn schema(&self) -> ClassSchema {
        ClassSchema::controller(class!("Controller\\PresetController"))
            .method(Method::action("modelAction"))
            .method(Method::action("dtoAction"))
    }

    fn call_action(
        &self,
        method: &str,
        context: &mut ActionContext,
        _: &ActionArguments,
    ) -> Result<Response> {
        let (action, class) = if method == "modelAction" {
            ("inputPresetModel", super::upstream::ARGUMENT_MODEL)
        } else {
            ("inputPresetDto", super::upstream::ARGUMENT_DTO)
        };
        let preset = context.extbase.create(class, Vec::new())?;
        preset.call("setValue", vec!["preset".into()])?;
        Ok(Response::forward(Forward {
            controller_name: Some("ArgumentTest".into()),
            arguments: Some([("preset", preset.to_value())].into_iter().collect()),
            ..Forward::to(action)
        }))
    }
}
