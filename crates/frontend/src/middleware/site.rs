//! `SiteResolver`, `SiteBaseRedirectResolver` and `StaticRouteResolver`.

use typo3_site::Site;
use typo3_site::value::Value;

use crate::application::Next;
use crate::error_controller::{self, reasons};
use crate::http::Response;
use crate::pipeline::{FrontendRequest, Scope, SiteRoute};
use crate::{Error, routing};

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

/// `StaticRouteResolver`: routes of type "staticText"; "uri" and "asset" are not ported.
pub(super) fn static_route_resolver<'a>(
    _scope: &Scope<'a>,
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
        route_type @ ("uri" | "asset") => Err(Error::unsupported(format!(
            "static route of type \"{route_type}\""
        ))),
        _ => Err(Error::exception(
            1537348083,
            "Can only handle static file configurations with type uri, staticText or asset",
        )),
    }
}
