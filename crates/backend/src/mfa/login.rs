//! `MfaController`: the second step of the login.

use typo3_authentication::mfa::Provider;
use typo3_frontend::Response;
use typo3_php::{Array, Value};

use super::{Controller, parameter, submission};
use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::login_view;

/// `SysLog\Type::LOGIN`, `SysLog\Action\Login` and `SysLog\Error`.
const LOG_LOGIN: i64 = 255;
const LOGIN: i64 = 1;
const ATTEMPT: i64 = 3;
const MESSAGE: i64 = 0;
const SECURITY_NOTICE: i64 = 3;

pub(crate) fn handle_request(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let controller = Controller::new(scope, request)?;
    let is_verification = match parameter(request, "action", "auth").as_str() {
        "auth" => false,
        "verify" => true,
        "cancel" => return controller.cancel_login(),
        _ => {
            return Err(Error::exception(
                "InvalidArgumentException",
                1611879244,
                "Action not allowed",
            ));
        }
    };
    let provider = controller.allowed_provider(&parameter(request, "identifier", ""));
    let properties = controller.properties();
    let Some(provider) = provider.filter(|provider| provider.is_active(&properties)) else {
        return Err(Error::exception(
            "InvalidArgumentException",
            1611879242,
            "No active MFA provider was found!",
        ));
    };
    if is_verification {
        controller.verify(provider)
    } else {
        controller.login_form(provider)
    }
}

impl Controller<'_, '_> {
    /// `authAction()`.
    fn login_form(&self, provider: Provider) -> Result<Response, Error> {
        self.prepare_login_page()?;
        let query = |name: &str| {
            let value = self.request.query.get(&name.into()).cloned();
            value.filter(|v| !v.is_null()).unwrap_or_else(|| "".into())
        };
        let properties = self.properties();
        let alternatives = self
            .allowed
            .iter()
            .copied()
            .filter(|other| *other != provider && other.is_active(&properties));
        let content = self.provider_content(provider, "Auth")?;
        let variables = [
            ("provider", self.object(provider)),
            ("alternativeProviders", self.objects(alternatives)),
            ("isLocked", provider.is_locked(&properties).into()),
            ("providerContent", content.unwrap_or_default().into()),
            ("footerNote", login_view::footnote(self.scope).into()),
            (
                "formUrl",
                self.url("auth_mfa", &[("action", "verify")])?.into(),
            ),
            ("redirectRoute", query("redirect")),
            ("redirectParams", query("redirectParams")),
            ("hasAuthError", query("failure").to_bool().into()),
        ];
        self.render_login_page("Mfa/Auth", variables.into_iter().collect())
    }

    /// `verifyAction()`.
    fn verify(&self, provider: Provider) -> Result<Response, Error> {
        let request = submission(self.request);
        if !request.has_code(provider) || provider.is_locked(&self.properties()) {
            return self.cancel_login();
        }
        if !self.with_providers(|user| user.verify(provider, request))? {
            let identifier = provider.identifier();
            self.log(
                (ATTEMPT, SECURITY_NOTICE),
                |name| {
                    format!(
                        "Multi-factor authentication failed for user '{name}' with provider '{identifier}'!"
                    )
                },
            )?;
            crate::login_notification::mfa_failed(self.scope, self.request, provider)?;
            let parameters = [("identifier", identifier), ("failure", "1")];
            let url = self.url("auth_mfa", &parameters)?;
            return Ok(Response::redirect(&url, 302, &[]));
        }
        self.log((LOGIN, MESSAGE), |name| {
            format!("Multi-factor authentication successful for user {name}")
        })?;
        self.set_passed()?;
        let ctx = self.scope.auth();
        let login = crate::authentication::login_request(self.scope, self.request);
        self.with_user(|user| user.handle_user_logged_in(&ctx, &login))?;
        crate::login_notification::email_at_login(self.scope, self.request)?;
        Ok(Response::redirect(&self.url("login", &[])?, 302, &[]))
    }

    /// `cancelAction()`.
    fn cancel_login(&self) -> Result<Response, Error> {
        self.log((LOGIN, MESSAGE), |name| {
            format!("Multi-factor authentication canceled for user {name}")
        })?;
        self.log_off()?;
        Ok(Response::redirect(&self.url("login", &[])?, 302, &[]))
    }

    /// `log()`; `kind` has the action and the error.
    fn log(&self, kind: (i64, i64), message: impl FnOnce(&str) -> String) -> Result<(), Error> {
        let ctx = self.scope.auth();
        self.with_user(|user| {
            let name = user.user_field("username").cloned().unwrap_or(Value::Null);
            let record: Array = [
                ("uid", user.user_id().map_or(Value::Null, Value::from)),
                ("username", name.clone()),
            ]
            .into_iter()
            .collect();
            let data = [("user", Value::Array(record))].into_iter().collect();
            let message = message(&crate::php::to_string(&name));
            user.writelog_data(&ctx, LOG_LOGIN, kind.0, kind.1, &message, data)
        })
    }
}
