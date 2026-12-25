//! `crates/backend/oracle/Extensions/rust_oracle_access` in Rust.

use typo3_extbase::mvc::{Response, RouteContext};
use typo3_extbase::{Error, Extension, Result};
use typo3_php::{Array, Value};

macro_rules! class {
    ($name:literal) => {
        concat!("TYPO3\\CMS\\RustOracleAccess\\", $name)
    };
}

pub fn extension() -> Extension {
    Extension::new("rust_oracle_access")
        .backend_route(class!("PageController::listAction"), list)
        .backend_route(class!("PageController::infoAction"), info)
        .backend_route(class!("PageController::errorAction"), |_| {
            Err(Error::new(
                "RuntimeException",
                1733400000,
                "The target failed",
            ))
        })
        .backend_route(class!("InvokableTarget"), |_| {
            let mut response = Response::new("text/html; charset=utf-8", "invoked")
                .with_status(202)
                .with_header("X-Oracle", "invoked");
            response.headers.reverse();
            Ok(response)
        })
}

fn list(context: &RouteContext) -> Result<Response> {
    let array = |entries: &[(&str, &str)]| -> Array { entries.iter().copied().collect() };
    let mut nested = array(&[("name", "a.b"), ("format", "txt")]);
    nested.insert("x", array(&[("y", "ä/&")]));
    let links = [
        ("access_list", Array::new()),
        ("access_other_name", array(&[("id", "1")])),
        ("access_module", Array::new()),
        ("access_module_alias", Array::new()),
        ("access_module.detail", array(&[("item", "5"), ("id", "1")])),
        ("access_detail", array(&[("item", "1"), ("view", "short")])),
        ("access_detail", array(&[("item", "2")])),
        ("access_detail", array(&[("item", "text")])),
        ("access_detail", Array::new()),
        ("access_file", nested),
        ("access_file", array(&[("name", ".."), ("format", "txt")])),
        ("access_post", Array::new()),
        ("access_invoke", Array::new()),
        ("access_public", Array::new()),
        ("access_no_login", Array::new()),
        ("access_admin_module", Array::new()),
        ("access_user_module", Array::new()),
        ("access_unknown_module", Array::new()),
        ("access_sudo", Array::new()),
        ("access_referrer", Array::new()),
        ("access_refresh", Array::new()),
        ("access_error", Array::new()),
        ("access_admin", Array::new()),
        ("ajax_access_info", Array::new()),
        ("ajax_access_post", Array::new()),
        ("ajax_access_admin_module", Array::new()),
        ("access_unknown", Array::new()),
    ];
    let links = links.iter().map(|(route, parameters)| {
        let text = match context.uri(route, parameters) {
            Ok(uri) => uri,
            Err(Error::Exception(exception)) => {
                format!("{}: {}", exception.class, exception.message)
            }
            Err(error) => return Err(error),
        };
        Ok(Value::from(format!("{route}: {text}")))
    });
    let links = links.collect::<Result<Array>>()?;
    let user = context.user()?;
    let mut view = context.module_view("Access/List");
    view.title = "Access".into();
    view.title_context = "List".into();
    view.variables.insert("links", links);
    let name = user.user_field("username").cloned();
    view.variables.insert("user", name.unwrap_or(Value::Null));
    Ok(context.module_response(view))
}

fn info(context: &RouteContext) -> Result<Response> {
    let mut query = context.request.query_params.clone();
    query.remove(&"token".into());
    let header = context
        .headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("X-Oracle"));
    let name = match context.user() {
        Ok(user) => user.user_field("username").cloned(),
        Err(_) => None,
    };
    let optional = |value: &Option<String>| value.as_deref().map_or(Value::Null, Value::from);
    let data: Array = [
        ("route", optional(&context.request.route)),
        ("arguments", context.arguments.clone().into()),
        ("module", optional(&context.request.module)),
        ("method", context.method()?.into()),
        ("query", query.into()),
        (
            "body",
            context
                .request
                .parsed_body
                .clone()
                .map_or(Value::Null, Value::Array),
        ),
        ("header", header.map_or("", |(_, value)| value).into()),
        ("user", name.unwrap_or(Value::Null)),
    ]
    .into_iter()
    .collect();
    // JsonResponse::DEFAULT_JSON_FLAGS: hex tags, apostrophes, ampersands and quotes, plain slashes
    let json = typo3_php::format::json_encode(&data.into(), 1 | 2 | 4 | 8 | 64);
    let json = json.ok_or_else(|| Error::unsupported("JSON"))?;
    Ok(Response::new("application/json; charset=utf-8", json))
}
