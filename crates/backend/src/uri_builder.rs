//! `TYPO3\CMS\Backend\Routing\UriBuilder`: URLs of backend routes, with the form protection
//! token for routes that are not public.

use std::rc::Rc;

use typo3_php::{Array, Value};

use crate::Error;
use crate::application::{BackendRequest, Scope, backend_path_from_request};
use crate::routing::{ReferenceType, RequestContext, RouteRedirect, Router, generate_url};
use crate::security::{HashAlgo, HashService};

/// The URI builder of one request.
pub(crate) struct UriBuilder<'s, 'a> {
    scope: &'s Scope<'a>,
    context: RequestContext,
}

impl<'s, 'a> UriBuilder<'s, 'a> {
    /// With the request context of `RequestContextFactory::fromBackendRequest()`.
    pub(crate) fn new(scope: &'s Scope<'a>, request: &BackendRequest) -> Self {
        let uri = &request.server.uri;
        let scheme = uri.scheme.clone();
        let port = uri.port();
        Self {
            scope,
            context: RequestContext {
                base_url: backend_path_from_request(scope, request),
                host: uri.host.clone(),
                http_port: if scheme == "http" {
                    port.unwrap_or(80)
                } else {
                    80
                },
                https_port: if scheme == "https" {
                    port.unwrap_or(443)
                } else {
                    443
                },
                scheme,
            },
        }
    }

    /// The builder for views, which outlive the borrow of the request scope: the form
    /// protection session token of the user is resolved now.
    pub(crate) fn detached(&self) -> Result<DetachedUriBuilder, Error> {
        let token = {
            let mut user = self.scope.user.borrow_mut();
            match user
                .as_mut()
                .filter(|user| user.user_field("uid").is_some())
            {
                Some(user) => Some(typo3_authentication::form_protection::session_token(
                    &self.scope.auth(),
                    user,
                )?),
                None => None,
            }
        };
        Ok(DetachedUriBuilder {
            router: self.scope.backend.router.clone(),
            context: self.context.clone(),
            hash: self.scope.backend.hash.clone(),
            session_token: token,
        })
    }

    /// `buildUriFromRoute()`.
    pub(crate) fn build_uri_from_route(
        &self,
        name: &str,
        parameters: &Array,
        reference_type: ReferenceType,
    ) -> Result<String, Error> {
        let route = self.scope.backend.router.route(name).ok_or_else(|| {
            Error::exception(
                "TYPO3\\CMS\\Backend\\Routing\\Exception\\RouteNotFoundException",
                1476050190,
                format!("Unable to generate a URL for the named route \"{name}\" because this route was not found."),
            )
        })?;
        let defaults: Array = route
            .parameters
            .iter()
            .map(|(key, value)| (key.as_str(), Value::from(value.as_str())))
            .collect();
        let mut merged = typo3_php::array::array_merge(&[&defaults, parameters]);
        if reference_type != ReferenceType::Shareable && !route.is_public() {
            let token = typo3_authentication::form_protection::generate_token(
                &self.scope.auth(),
                self.scope.user.borrow_mut().as_mut(),
                "route",
                name,
            )?;
            let mut with_token: Array = [("token", Value::from(token))].into_iter().collect();
            for (key, value) in merged.iter() {
                if with_token.get(key).is_none() {
                    with_token.insert(key.clone(), value.clone());
                }
            }
            merged = with_token;
        }
        generate_url(route, &merged, &self.context, reference_type)
    }

    /// `buildUriWithRedirect()`.
    pub(crate) fn build_uri_with_redirect(
        &self,
        name: &str,
        parameters: &Array,
        redirect: Option<RouteRedirect>,
        reference_type: ReferenceType,
    ) -> Result<String, Error> {
        let Some(mut redirect) = redirect else {
            return self.build_uri_from_route(name, parameters, reference_type);
        };
        if !redirect.resolve(&self.scope.backend.router) {
            return self.build_uri_from_route(name, parameters, reference_type);
        }
        let mut parameters = parameters.clone();
        parameters.insert("redirect", redirect.name.as_str());
        if !redirect.parameters.is_empty() {
            parameters.insert("redirectParams", redirect.formatted_parameters());
        }
        self.build_uri_from_route(name, &parameters, reference_type)
    }
}

/// A `UriBuilder` that owns what it needs: the routes, the request context and the form
/// protection session token of the user (`None` without a logged-in user).
#[derive(Clone)]
pub(crate) struct DetachedUriBuilder {
    router: Rc<Router>,
    context: RequestContext,
    hash: HashService,
    session_token: Option<String>,
}

impl DetachedUriBuilder {
    /// `buildUriFromRoute()`.
    pub(crate) fn build(
        &self,
        name: &str,
        parameters: &Array,
        reference_type: ReferenceType,
    ) -> Result<String, Error> {
        let route = self.router.route(name).ok_or_else(|| {
            Error::exception(
                "TYPO3\\CMS\\Backend\\Routing\\Exception\\RouteNotFoundException",
                1476050190,
                format!("Unable to generate a URL for the named route \"{name}\" because this route was not found."),
            )
        })?;
        let defaults: Array = route
            .parameters
            .iter()
            .map(|(key, value)| (key.as_str(), Value::from(value.as_str())))
            .collect();
        let mut merged = typo3_php::array::array_merge(&[&defaults, parameters]);
        if reference_type != ReferenceType::Shareable && !route.is_public() {
            let token = match &self.session_token {
                Some(session_token) => self.hash.hmac(
                    &format!("route{name}{session_token}"),
                    typo3_authentication::form_protection::HMAC_SECRET,
                    HashAlgo::Sha3_256,
                ),
                None => "dummyToken".to_string(),
            };
            let mut with_token: Array = [("token", Value::from(token))].into_iter().collect();
            for (key, value) in merged.iter() {
                if with_token.get(key).is_none() {
                    with_token.insert(key.clone(), value.clone());
                }
            }
            merged = with_token;
        }
        generate_url(route, &merged, &self.context, reference_type)
    }
}

impl typo3_fluid_typo3::BackendUriBuilder for DetachedUriBuilder {
    fn build_uri_from_route(
        &self,
        name: &str,
        parameters: &Array,
        reference_type: &str,
    ) -> typo3_fluid::Result<String> {
        let reference_type = if reference_type == "url" {
            ReferenceType::AbsoluteUrl
        } else {
            ReferenceType::AbsolutePath
        };
        self.build(name, parameters, reference_type)
            .map_err(|error| match error {
                Error::Exception {
                    class,
                    code,
                    message,
                } => typo3_fluid::Exception::new(class, message, code),
                other => typo3_fluid_typo3::unsupported(other.to_string()),
            })
    }
}
