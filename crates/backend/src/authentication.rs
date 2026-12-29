//! The backend side of `BackendUserAuthentication`: the authentication context and login
//! request of a backend request.

use typo3_authentication::LoginRequest;
pub(crate) use typo3_authentication::{BackendUser, Context};

use crate::application::{BackendRequest, Scope};
use crate::session::CookieScope;

impl<'a> Scope<'a> {
    /// The authentication context of the request.
    pub(crate) fn auth(&self) -> Context<'_> {
        Context {
            database: self.database,
            backend: &self.backend.configuration.backend,
            system: &self.instance.system,
            frontend: &self.instance.frontend,
            hash: &self.backend.hash,
            environment: &self.instance.environment,
            packages: &self.instance.packages,
            tca: &self.instance.tca,
            application_context: &self.instance.application_context,
            env: &self.instance.env,
            exec_time: self.globals.exec_time,
            now: self.globals.now,
            remote_address: &self.remote_address,
            log_ip: self.log_ip(),
            security: &self.security,
            form_protection_token: &self.form_protection_token,
            events: &self.instance.events,
        }
    }
}

/// `CookieScopeTrait::getCookieScope()` of the backend.
pub(crate) fn cookie_scope(scope: &Scope<'_>, request: &BackendRequest) -> CookieScope {
    typo3_authentication::cookie_scope(
        &scope.auth(),
        &request.normalized_params.request_host_only,
        &request.normalized_params.site_path,
    )
}

/// What `start()` reads of a backend request.
pub(crate) fn login_request<'r>(
    scope: &Scope<'_>,
    request: &'r BackendRequest,
) -> LoginRequest<'r> {
    LoginRequest {
        cookies: &request.server.cookie_params,
        query: &request.query,
        body: request.body.as_ref(),
        cookie_scope: cookie_scope(scope, request),
    }
}
