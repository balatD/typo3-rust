//! `SiteResolver`, `SiteBaseRedirectResolver` and `StaticRouteResolver`.

use typo3_page_renderer::SystemResources;
use typo3_php::Key;
use typo3_routing::php::parse_str;
use typo3_routing::{PageRouter, RouteTarget, UriType};
use typo3_site::Site;
use typo3_site::value::Value;

use crate::application::Next;
use crate::bridge::{php_int, php_string};
use crate::error_controller::{self, reasons};
use crate::fal::fal_error;
use crate::http::Response;
use crate::pipeline::{FrontendRequest, Scope, SiteRoute};
use crate::request_handler::page_renderer_error;
use crate::{Error, error_handler, routing};

/// `SiteResolver`.
pub(super) fn site_resolver<'a>(
    scope: &Scope<'a>,
    mut request: FrontendRequest<'a>,
    next: Next<'_, 'a>,
) -> Result<Response, Error> {
    let routing_request = routing::request(&request);
    let (identifier, language, tail, uri) = routing::with_environment(scope, |environment| {
        let result = typo3_routing::SiteMatcher::new(environment)
            .match_request(&routing_request)
            .map_err(routing::error)?;
        Ok::<_, Error>((
            result.site.map(|site| site.identifier.clone()),
            result.language,
            result.tail,
            result.uri,
        ))
    })?;
    let site: Option<&'a Site> =
        identifier.and_then(|identifier| scope.instance.sites().sites.get(&identifier));
    if let Some(site) = site
        && !site.invalid_sets.is_empty()
    {
        let invalid = site
            .invalid_sets
            .keys()
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        return error_controller::internal_error(
            scope,
            &request,
            &format!(
                "Site {} depends on unavailable sets: {invalid}",
                site.identifier
            ),
            reasons("site.sets.invalid"),
        );
    }
    request.site = site;
    request.language = language.clone();
    request.site_route = Some(SiteRoute {
        uri,
        language,
        tail,
    });
    next(request)
}

/// `SiteBaseRedirectResolver`.
pub(super) fn base_redirect_resolver<'a>(
    scope: &Scope<'a>,
    request: FrontendRequest<'a>,
    next: Next<'_, 'a>,
) -> Result<Response, Error> {
    if let Some(site) = request.site
        && request.language.is_none()
    {
        if request
            .site_route
            .as_ref()
            .is_some_and(|route| route.tail.is_empty())
        {
            if let Some(language) = site.default_language()
                && language.enabled
            {
                return Ok(Response::redirect(&language.base.to_string(), 307, &[]));
            }
            if let Some(language) = site.enabled_languages().next() {
                return Ok(Response::redirect(&language.base.to_string(), 307, &[]));
            }
        }
        return error_controller::page_not_found(
            scope,
            &request,
            "The requested page does not exist",
            reasons("page"),
        );
    }
    if let Some(language) = &request.language
        && !language.enabled
        && !scope
            .backend_user
            .borrow()
            .as_ref()
            .is_some_and(|user| user.check_language_access(language.language_id))
    {
        return error_controller::page_not_found(
            scope,
            &request,
            "Page is not available in the requested language.",
            reasons("language"),
        );
    }
    if request.language.is_some()
        && let Some(route) = &request.site_route
        && route.tail == "/"
    {
        let mut uri = request.server.uri.clone();
        uri.path = uri.path.trim_end_matches('/').to_string();
        return Ok(Response::redirect(&uri.to_string(), 307, &[]));
    }
    next(request)
}

/// `StaticRouteResolver`.
pub(super) fn static_route_resolver<'a>(
    scope: &Scope<'a>,
    request: FrontendRequest<'a>,
    next: Next<'_, 'a>,
) -> Result<Response, Error> {
    let Some(site) = request.site else {
        return next(request);
    };
    let Some(Value::Array(configuration)) = site
        .configuration
        .get("routes")
        .filter(|routes| routes.truthy())
    else {
        return next(request);
    };
    let path = request.server.uri.path.trim_start_matches('/');
    let base_path = site.base.path.trim_matches('/');
    // array_column() renumbers the routes it finds; upstream indexes the configuration by
    // that position.
    let position = configuration
        .values()
        .filter_map(|route| route.get("route"))
        .map(|route| match route {
            Value::Null => None,
            route => {
                let route = route.to_php_string();
                (!route.is_empty()).then(|| {
                    format!("{base_path}/{}", route.trim_start_matches('/'))
                        .trim_start_matches('/')
                        .to_string()
                })
            }
        })
        .position(|route| route.is_some_and(|route| !route.is_empty() && route == path));
    let Some(route) = position.and_then(|index| configuration.get(index as i64)) else {
        return next(request);
    };
    let Some(route_type) = route.get("type").filter(|value| !value.is_null()) else {
        return next(request);
    };
    match route_type.to_php_string().as_str() {
        "staticText" => match route.get("content") {
            Some(Value::String(content)) => Ok(Response::html(
                content,
                200,
                &[("Content-Type", "text/plain; charset=utf-8")],
            )),
            _ => Err(Error::exception(
                1704704705,
                "A static route of type \"staticText\" must have a content defined.",
            )),
        },
        "uri" => {
            let source = route.get("source").map(Value::to_php_string);
            uri_route(scope, &request, site, &source.unwrap_or_default())
        }
        "asset" => {
            let asset = route.get("asset").map(Value::to_php_string);
            asset_route(scope, &request, &asset.unwrap_or_default())
        }
        _ => Err(Error::exception(
            1537348083,
            "Can only handle static file configurations with type uri, staticText or asset",
        )),
    }
}

/// `resolveByType()` for "uri": the content of a page, an address or a file.
fn uri_route(
    scope: &Scope<'_>,
    request: &FrontendRequest<'_>,
    site: &Site,
    source: &str,
) -> Result<Response, Error> {
    let details = error_handler::resolve_link(scope, request, source)?;
    let detail = |name: &str| {
        details
            .get(&Key::from(name))
            .filter(|value| !value.is_null())
    };
    let text = |name: &str| detail(name).map(php_string);
    let address = match text("type").as_deref() {
        Some("url") => text("url").unwrap_or_default(),
        Some("page") => {
            let mut parameters = parse_str(&text("parameters").unwrap_or_default());
            let page_type = text("pagetype").unwrap_or_else(|| "0".into());
            parameters.insert("type", Value::String(page_type));
            let page = RouteTarget::PageId(detail("pageuid").map_or(0, php_int));
            let context = scope.context.borrow().clone();
            let address = routing::with_environment(scope, |environment| {
                let language = request.language.as_ref();
                PageRouter::new(environment, site, context)?.generate_uri(
                    &page,
                    &parameters,
                    language,
                    "",
                    UriType::AbsoluteUrl,
                )
            });
            match address {
                Ok(address) => address.to_string(),
                Err(error) if error.class.ends_with("\\InvalidRouteArgumentsException") => {
                    let headers = [("Content-Type", "text/plain")];
                    return Ok(Response::html("Invalid route", 404, &headers));
                }
                Err(error) => return Err(routing::error(error)),
            }
        }
        Some("file") => {
            let Some(typo3_php::Value::Array(file)) = detail("file") else {
                let message = "TYPO3\\CMS\\Frontend\\Middleware\\StaticRouteResolver::getFromFile(): Argument #1 ($file) must be of type TYPO3\\CMS\\Core\\Resource\\File, null given";
                return Err(Error::type_error(message));
            };
            let uid = file.get(&Key::from("uid")).map_or(0, php_int);
            let request = error_handler::content_object_request(scope, request);
            let services = request.services.as_ref().expect("a request has services");
            let files = services.fal(&request)?;
            let fal = files.get();
            let file = typo3_resource::factory::get_file_object(&fal, uid, None);
            let file = file.map_err(fal_error)?;
            let content = file.contents(&fal).map_err(fal_error)?;
            let content_type = file.mime_type(&fal).map_err(fal_error)?;
            return Ok(content_response(content, vec![content_type]));
        }
        _ => {
            let message = "Can only handle URIs of type page, url or file.";
            return Err(Error::exception(1537348076, message));
        }
    };
    let answer = error_handler::fetch(scope, &address, &[])?
        .map_err(|problem| Error::exception(0, format!("{address}: {problem}")))?;
    if answer.status >= 400 {
        let message = format!("{address} answers with status {}", answer.status);
        return Err(Error::exception(answer.status.into(), message));
    }
    Ok(match answer.status {
        200 => content_response(answer.body, answer.content_type),
        _ => content_response(Vec::new(), vec!["text/plain; charset=utf-8".into()]),
    })
}

/// `resolveByType()` for "asset": a file of an extension or a storage.
fn asset_route(
    scope: &Scope<'_>,
    request: &FrontendRequest<'_>,
    asset: &str,
) -> Result<Response, Error> {
    if matches!(asset, "" | "0") {
        return Err(Error::exception(
            1721134959,
            "A static route of type \"asset\" must have an asset defined.",
        ));
    }
    let request = error_handler::content_object_request(scope, request);
    let services = request.services.as_ref().expect("a request has services");
    let files = services.fal(&request)?;
    let (path, content) = services
        .resources
        .with_stored_files(files.clone(), || asset_file(&services.resources, asset))?;
    let content_type = typo3_resource::mime::file_info_mime_type(&files.get(), &path, "");
    let content_type = content_type.map_err(fal_error)?.unwrap_or_default();
    Ok(content_response(content, vec![content_type]))
}

/// Path and content of the file of an "asset" route.
fn asset_file(resources: &SystemResources, asset: &str) -> Result<(String, Vec<u8>), Error> {
    let resource = resources.create_resource(asset).map_err(|_| {
        Error::exception(1721134960, format!("Could not resolve asset \"{asset}\""))
    })?;
    if !resource.is_system_resource() {
        let message =
            format!("The asset \"{asset}\" (resolved to \"{resource}\") is not a system resource.");
        return Err(Error::exception(1758785685, message));
    }
    let path = resources.file_path(&resource).map_err(|error| {
        let message = format!(
            "Referenced system resource \"{asset}\" (resolved as \"{resource}\") does not exist, or is not a file"
        );
        Error::exception(error.code.max(0) as u64, message)
    })?;
    let content = resources.contents(&resource).map_err(page_renderer_error)?;
    Ok((path, content))
}

fn content_response(content: Vec<u8>, content_type: Vec<String>) -> Response {
    let mut response = Response::new(200);
    response.headers.set("Content-Type", content_type);
    match String::from_utf8(content) {
        Ok(content) => response.body = content,
        Err(error) => response.binary_body = Some(error.into_bytes()),
    }
    response
}
