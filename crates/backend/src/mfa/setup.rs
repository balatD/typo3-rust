//! `MfaSetupController`: the setup a login requires, and the page both steps have in common.

use typo3_authentication::mfa::Provider;
use typo3_fluid_typo3::messaging::Severity;
use typo3_frontend::Response;
use typo3_php::{Array, Value};

use super::{Controller, LABELS, body_parameter, submission};
use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::login_view;
use crate::page::{
    backend_settings, page_renderer_error, resource_request, set_up_basic_page_renderer, sitename,
};
use crate::php::to_string;
use crate::view::{fluid_error, value_string};

pub(crate) fn handle_request(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let controller = Controller::new(scope, request)?;
    let is_switched = controller
        .with_user(|user| user.original_user_id_when_in_switch_user_mode())
        .is_some();
    if controller.has_passed()
        || is_switched
        || !controller.is_required
        || !Provider::active(&controller.properties()).is_empty()
    {
        return Err(Error::exception(
            "InvalidArgumentException",
            1632154036,
            "MFA setup is not necessary. Do not call this endpoint on your own.",
        ));
    }
    let action = request.query.get(&"action".into());
    let action = action.map_or_else(|| "setup".to_owned(), to_string);
    match (action.as_str(), request.server.method.as_str()) {
        ("setup", "GET") => controller.required_setup(),
        ("activate", "POST") => controller.activate_required(),
        ("cancel", "GET") => {
            controller.log_off()?;
            Ok(Response::redirect(&controller.url("login", &[])?, 302, &[]))
        }
        _ => Ok(Response::html("", 404, &[])),
    }
}

impl Controller<'_, '_> {
    /// `isValidIdentifier()`: only what can be the default provider is enough for a login.
    fn default_provider(&self, identifier: &str) -> Option<Provider> {
        let provider = self.allowed_provider(identifier);
        provider.filter(|provider| provider.is_default_provider_allowed())
    }

    /// `setupAction()`.
    fn required_setup(&self) -> Result<Response, Error> {
        let query = |name: &str| self.request.query.get(&name.into());
        let identifier = query("identifier").map(to_string).unwrap_or_default();
        let provider = self.default_provider(&identifier);
        self.prepare_login_page()?;
        let text = |name: &str| {
            let value = query(name).filter(|value| !value.is_null());
            value.cloned().unwrap_or_else(|| "".into())
        };
        let mut variables: Array = [
            ("redirect", text("redirect")),
            ("redirectParams", text("redirectParams")),
            ("siteName", sitename(self.scope).into()),
            ("footerNote", login_view::footnote(self.scope).into()),
        ]
        .into_iter()
        .collect();
        let Some(provider) = provider else {
            let recommended = self.recommended_provider()?;
            let others = self.allowed.iter().copied().filter(|provider| {
                provider.is_default_provider_allowed() && Some(*provider) != recommended
            });
            variables.insert(
                "recommendedProvider",
                recommended.map_or(Value::Null, |provider| self.object(provider)),
            );
            variables.insert("providers", self.objects(others));
            return self.render_login_page("Mfa/Standalone/Selection", variables);
        };
        let content = self.provider_content(provider, "Setup")?;
        variables.insert("provider", self.object(provider));
        variables.insert("providerContent", content.unwrap_or_default());
        variables.insert("hasErrors", query("hasErrors").is_some_and(Value::to_bool));
        self.render_login_page("Mfa/Standalone/Setup", variables)
    }

    /// `activateAction()`.
    fn activate_required(&self) -> Result<Response, Error> {
        let identifier = body_parameter(self.request, "identifier");
        let Some(provider) = self.default_provider(&identifier) else {
            return Ok(Response::redirect(&self.url("setup_mfa", &[])?, 302, &[]));
        };
        let request = submission(self.request);
        if !self.with_providers(|user| user.activate(provider, request))? {
            let parameters = [("identifier", provider.identifier()), ("hasErrors", "1")];
            let url = self.url("setup_mfa", &parameters)?;
            return Ok(Response::redirect(&url, 302, &[]));
        }
        self.set_default_provider(provider.identifier())?;
        self.set_passed()?;
        let title = format!("{LABELS}standalone.setup.success.title");
        self.enqueue(
            self.label("standalone.setup.success.message", provider)?,
            self.shell.sl(&title)?,
            Severity::Ok,
        )?;
        Ok(Response::redirect(&self.url("login", &[])?, 302, &[]))
    }

    /// The page renderer of a page without the frame of the backend.
    pub(super) fn prepare_login_page(&self) -> Result<(), Error> {
        let mut renderer = self.shell.renderer.borrow_mut();
        let locale = self.shell.locale.name();
        set_up_basic_page_renderer(self.scope, self.request, &mut renderer, locale)?;
        renderer.set_title(&format!("TYPO3 CMS Login: {}", sitename(self.scope)));
        renderer
            .load_java_script_module("bootstrap")
            .map_err(page_renderer_error)
    }

    pub(super) fn render_login_page(
        &self,
        template: &str,
        variables: Array,
    ) -> Result<Response, Error> {
        let (scope, request) = (self.scope, self.request);
        let view = self.shell.view_keeping_icons()?;
        view.assign_multiple(&variables).map_err(fluid_error)?;
        let mut renderer = self.shell.renderer.borrow_mut();
        login_view::add_styles(scope, request, &mut renderer);
        renderer.set_backend(backend_settings(scope, request, self.shell.locale.name())?);
        drop(renderer);
        let content = view.render(Some(template)).map_err(fluid_error)?;
        let mut renderer = self.shell.renderer.borrow_mut();
        renderer.set_body_content(&format!("<body>{}", value_string(&content)));
        let html = renderer
            .render(&resource_request(request))
            .map_err(page_renderer_error)?;
        if let Some(nonce) = renderer.nonce() {
            *scope.nonce.borrow_mut() = nonce.clone();
        }
        Ok(Response::html(&html, 200, &[]))
    }
}
