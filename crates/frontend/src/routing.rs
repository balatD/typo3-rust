//! The `typo3-routing` environment and request of a frontend request.

use crate::Error;
use crate::conditions;
use crate::pipeline::{FrontendRequest, Scope};

/// Runs `f` with the routing environment of the request: the instance's sites, database and
/// configuration, the current `Context` and `limitToPages` decided by `typo3-condition`.
pub(crate) fn with_environment<R>(
    scope: &Scope<'_>,
    f: impl FnOnce(typo3_routing::Environment<'_>) -> R,
) -> R {
    let context = scope.context.borrow().clone();
    let condition_environment = conditions::request_environment(
        scope.instance,
        &context,
        scope.backend_user.borrow().as_ref(),
    );
    let evaluator = typo3_condition::routing_evaluator(&condition_environment);
    let environment = typo3_routing::Environment {
        connection: &scope.instance.connection,
        tca: &scope.instance.tca,
        sites: scope.instance.sites(),
        context: &context,
        globals: scope.page_globals(),
        configuration: &scope.instance.routing,
        limit_to_pages: Some(&evaluator),
    };
    f(environment)
}

/// What the router reads of the request.
pub(crate) fn request(request: &FrontendRequest<'_>) -> typo3_routing::Request {
    typo3_routing::Request {
        uri: request.server.uri.clone(),
        method: request.server.method.clone(),
        query_params: request.server.query_params.clone(),
        parsed_body: request.server.parsed_body.clone(),
        normalized_params: request.normalized_params.as_ref().map(|params| {
            typo3_routing::NormalizedParams {
                script_name: params.script_name.clone(),
                site_path: params.site_path.clone(),
            }
        }),
    }
}

pub(crate) fn error(error: typo3_routing::Error) -> Error {
    Error::exception(
        error.code.max(0) as u64,
        format!("{}: {}", error.class, error.message),
    )
}

/// `RouteNotFoundException`.
pub(crate) fn is_route_not_found(error: &typo3_routing::Error) -> bool {
    error.class == "TYPO3\\CMS\\Core\\Routing\\RouteNotFoundException"
}
