//! `ContentSecurityPolicyReporter` and `ContentSecurityPolicyHeaders`: Content Security
//! Policies themselves are not ported, so only sites without an active disposition work.

use typo3_site::Value;

use crate::Error;
use crate::application::Next;
use crate::http::Response;
use crate::pipeline::{FrontendRequest, Scope};

/// `CspConfigurationFactory::buildDispositionMap()` is not empty.
fn is_active(scope: &Scope<'_>, request: &FrontendRequest<'_>) -> bool {
    let configuration = request
        .site
        .and_then(|site| site.configuration.get("contentSecurityPolicies"))
        .and_then(Value::as_array);
    let setting = |name: &str| configuration.and_then(|configuration| configuration.get(name));
    if setting("active").is_some_and(|active| !active.is_null() && !active.truthy()) {
        return false;
    }
    let site_specific = ["enforce", "report"]
        .iter()
        .any(|name| matches!(setting(name), Some(Value::Bool(true) | Value::Array(_))));
    if site_specific {
        return true;
    }
    [
        ("enforce", "security.frontend.enforceContentSecurityPolicy"),
        ("report", "security.frontend.reportContentSecurityPolicy"),
    ]
    .iter()
    .any(|(name, feature)| {
        scope
            .instance
            .sys(&["features", feature])
            .is_some_and(typo3_php::Value::to_bool)
            && setting(name) != Some(&Value::Bool(false))
    })
}

/// `ContentSecurityPolicyReporter`: requests to the reporting endpoint are not ported.
pub(super) fn reporter<'a>(
    _scope: &Scope<'a>,
    request: FrontendRequest<'a>,
    next: Next<'_, 'a>,
) -> Result<Response, Error> {
    let targets_report_uri = request
        .normalized_params
        .as_ref()
        .is_some_and(|params| params.request_uri.contains("/@http-reporting?csp=report"));
    if targets_report_uri {
        return Err(Error::unsupported("Content Security Policy reporting"));
    }
    next(request)
}

/// `ContentSecurityPolicyHeaders`.
pub(super) fn headers<'a>(
    scope: &Scope<'a>,
    request: FrontendRequest<'a>,
    next: Next<'_, 'a>,
) -> Result<Response, Error> {
    if is_active(scope, &request) {
        return Err(Error::unsupported("Content Security Policy headers"));
    }
    next(request)
}

/// `ContentSecurityPolicyHeaders::applyToResponse()` for error responses.
pub(crate) fn apply_to_response(
    scope: &Scope<'_>,
    request: &FrontendRequest<'_>,
    response: Response,
) -> Result<Response, Error> {
    if is_active(scope, request) {
        return Err(Error::unsupported("Content Security Policy headers"));
    }
    Ok(response)
}
