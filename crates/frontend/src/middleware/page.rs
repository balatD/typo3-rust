//! `PageResolver` and `PageArgumentValidator`.

use typo3_routing::{CacheHashValidation, PageRouter, SiteRouteResult, validate_cache_hash};
use typo3_site::Value;

use crate::application::Next;
use crate::error_controller::{self, reasons};
use crate::http::Response;
use crate::pipeline::{FrontendRequest, Scope};
use crate::{Error, routing};

/// `PageResolver`.
pub(super) fn page_resolver<'a>(
    scope: &Scope<'a>,
    mut request: FrontendRequest<'a>,
    next: Next<'_, 'a>,
) -> Result<Response, Error> {
    let Some(site) = request.site else {
        return error_controller::page_not_found(
            scope,
            &request,
            "No site configuration found.",
            reasons("page"),
        );
    };
    let Some(route) = request.site_route.clone() else {
        return error_controller::page_not_found(
            scope,
            &request,
            "The requested page does not exist",
            reasons("page"),
        );
    };
    let routing_request = routing::request(&request);
    let context = scope.context.borrow().clone();
    let matched = routing::with_environment(scope, |environment| {
        let previous = SiteRouteResult {
            uri: route.uri.clone(),
            site: Some(site),
            language: route.language.clone(),
            tail: route.tail.clone(),
        };
        PageRouter::new(environment, site, context)?.match_request(&routing_request, &previous)
    });
    let arguments = match matched {
        Ok(arguments) => arguments,
        Err(error) if routing::is_route_not_found(&error) => {
            return error_controller::page_not_found(
                scope,
                &request,
                "The requested page does not exist",
                reasons("page"),
            );
        }
        Err(error) => return Err(routing::error(error)),
    };
    if arguments.page_id() == 0 {
        return error_controller::page_not_found(
            scope,
            &request,
            "The requested page does not exist",
            reasons("page"),
        );
    }
    if arguments.are_dirty() {
        return error_controller::page_not_found(
            scope,
            &request,
            "The requested URL is not distinct",
            reasons("page"),
        );
    }
    request.server.query_params = typo3_routing::php::array_replace_recursive(
        &request.server.query_params,
        arguments.arguments(),
    );
    request.site_route = None;
    request.page_arguments = Some(arguments);
    next(request)
}

/// `PageArgumentValidator`.
pub(super) fn page_argument_validator<'a>(
    scope: &Scope<'a>,
    request: FrontendRequest<'a>,
    next: Next<'_, 'a>,
) -> Result<Response, Error> {
    let instance = scope.instance;
    let page_not_found_on_error = instance
        .fe(&["pageNotFoundOnCHashError"])
        .is_none_or(typo3_php::Value::to_bool);
    let Some(arguments) = request.page_arguments.clone() else {
        return error_controller::page_not_found(
            scope,
            &request,
            "Page Arguments could not be resolved",
            reasons("page.invalid_arguments"),
        );
    };
    let no_cache_parameter_allowed = !instance
        .fe(&["disableNoCacheParameter"])
        .is_none_or(typo3_php::Value::to_bool);
    if no_cache_parameter_allowed {
        let no_cache = arguments
            .arguments()
            .get("no_cache")
            .filter(|value| !value.is_null())
            .or_else(|| {
                request
                    .server
                    .parsed_body
                    .as_ref()
                    .and_then(|body| body.get("no_cache"))
            })
            .is_some_and(Value::truthy);
        if no_cache {
            scope.cache_instruction.disable_cache();
        }
    }
    if !scope.cache_instruction.is_caching_allowed() && !page_not_found_on_error {
        return next(request);
    }
    match validate_cache_hash(&arguments, &request.server.uri, &instance.routing)
        .map_err(routing::error)?
    {
        CacheHashValidation::Valid => next(request),
        CacheHashValidation::CachingDisabled => {
            scope.cache_instruction.disable_cache();
            next(request)
        }
        CacheHashValidation::Redirect { location } => {
            Ok(Response::redirect(&location.to_string(), 308, &[]))
        }
        CacheHashValidation::ComparisonFailed => error_controller::page_not_found(
            scope,
            &request,
            "Request parameters could not be validated (&cHash comparison failed)",
            reasons("cache_hash.comparison"),
        ),
        CacheHashValidation::Empty => error_controller::page_not_found(
            scope,
            &request,
            "Request parameters could not be validated (&cHash empty)",
            reasons("cache_hash.empty"),
        ),
    }
}
