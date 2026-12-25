//! `MfaConfigurationController`: users set up and change their own providers.

use typo3_authentication::mfa::{Change, Provider};
use typo3_fluid_typo3::messaging::Severity;
use typo3_frontend::Response;
use typo3_php::{Array, Value};

use super::{Controller, LABELS, PROVIDER_LABELS, parameter, sprintf, submission};
use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::php::{path, to_string};
use crate::simple_data_handler::sanitize_local_url;
use crate::site_configuration::{link_button, save_button};
use crate::template::{Button, InputButton, ModuleTemplate};

const CORE: &str = "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:";

const ACTIONS: [&str; 7] = [
    "overview",
    "setup",
    "activate",
    "deactivate",
    "unlock",
    "edit",
    "save",
];

pub(crate) fn handle_request(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let controller = Controller::new(scope, request)?;
    let action = parameter(request, "action", "overview");
    if !ACTIONS.contains(&action.as_str()) {
        return Ok(Response::html("Action not allowed", 400, &[]));
    }
    let provider = controller.allowed_provider(&parameter(request, "identifier", ""));
    if let Some(provider) = provider {
        let is_active = provider.is_active(&controller.properties());
        let problem = match action.as_str() {
            "setup" | "activate" if is_active => Some("providerActive"),
            "deactivate" | "unlock" | "edit" | "save" if !is_active => Some("providerNotActive"),
            _ => None,
        };
        if let Some(problem) = problem {
            return controller.refuse(problem);
        }
    }
    match (action.as_str(), provider) {
        ("overview", _) => controller.overview(),
        (_, None) => controller.refuse("providerNotFound"),
        ("setup", Some(provider)) => controller.setup_form(provider),
        ("activate", Some(provider)) => controller.activate(provider),
        ("deactivate", Some(provider)) => controller.deactivate(provider),
        ("unlock", Some(provider)) => controller.unlock(provider),
        ("edit", Some(provider)) => controller.edit_form(provider),
        (_, Some(provider)) => controller.save(provider),
    }
}

impl Controller<'_, '_> {
    /// `getActionUri()`.
    fn redirect_to(&self, action: &str, provider: Option<Provider>) -> Result<Response, Error> {
        let mut parameters: Array = [("action", action)].into_iter().collect();
        if let Some(provider) = provider {
            parameters.insert("identifier", provider.identifier());
        }
        let url = self.shell.uri("mfa", &parameters)?;
        Ok(Response::redirect(&url, 302, &[]))
    }

    fn refuse(&self, label: &str) -> Result<Response, Error> {
        let message = self.shell.sl(&format!("{LABELS}{label}"))?;
        self.enqueue(message, String::new(), Severity::Error)?;
        self.redirect_to("overview", None)
    }

    /// The message about an action and whether it worked.
    fn report(&self, action: &str, is_done: bool, provider: Provider) -> Result<(), Error> {
        let (outcome, severity) = if is_done {
            ("success", Severity::Ok)
        } else {
            ("failure", Severity::Error)
        };
        let message = self.label(&format!("{action}.{outcome}"), provider)?;
        self.enqueue(message, String::new(), severity)
    }

    /// Shows new recovery codes, which cannot be read again.
    fn show_new_codes(
        &self,
        action: &str,
        change: &Change,
        severity: Severity,
    ) -> Result<(), Error> {
        if change.new_codes.is_empty() {
            return Ok(());
        }
        let label = |name: &str| {
            let key = format!("{PROVIDER_LABELS}{action}.recoveryCodes.{name}");
            self.shell.sl(&key)
        };
        let message = sprintf(&label("message")?, &[change.new_codes.join(" ").into()]);
        self.enqueue(message, label("title")?, severity)
    }

    /// `getDefaultProviderIdentifier()`; one that is not usable is removed from the settings.
    fn preferred_provider(&self) -> Result<Option<Provider>, Error> {
        let uc = self.shell.uc();
        let identifier = path(&uc, &["mfa", "defaultProvider"]).map(to_string);
        let provider = self.allowed_provider(&identifier.unwrap_or_default());
        let properties = self.properties();
        let provider = provider.filter(|provider| provider.is_active(&properties));
        if provider.is_none() {
            self.set_default_provider("")?;
        }
        Ok(provider)
    }

    /// `getRecommendedProviderIdentifier()`: only until it is active.
    fn missing_recommended_provider(&self) -> Result<Option<Provider>, Error> {
        let properties = self.properties();
        let recommended = self.recommended_provider()?;
        Ok(recommended.filter(|provider| !provider.is_active(&properties)))
    }

    fn overview(&self) -> Result<Response, Error> {
        let mut view = ModuleTemplate::new(&self.shell, "mfa")?;
        let request = self.request;
        let return_url = parameter(request, "returnUrl", "");
        let environment = &self.scope.instance.environment;
        let mut return_url = sanitize_local_url(&return_url, request, environment);
        if return_url.is_empty() {
            return_url = self.shell.uri("user_setup", &Array::new())?;
        }
        let label = format!("{CORE}labels.goBack");
        let back = link_button(&view, &label, "actions-view-go-back", return_url)?;
        view.doc_header.add_button(Button::Link(back), "left", 1);
        let identifier = |provider: Option<Provider>| {
            Value::from(provider.map(Provider::identifier).unwrap_or_default())
        };
        let default_provider = identifier(self.preferred_provider()?);
        let is_missing = self.is_required && Provider::active(&self.properties()).is_empty();
        let variables = [
            ("providers", self.objects(self.allowed.iter().copied())),
            ("defaultProvider", default_provider),
            (
                "recommendedProvider",
                identifier(self.missing_recommended_provider()?),
            ),
            ("setupRequired", is_missing.into()),
        ];
        view.render_response(Some("Mfa/Overview"), None, variables.into_iter().collect())
    }

    /// `addFormButtons()` and the view with the part of the provider.
    fn form(
        &self,
        provider: Provider,
        template: &str,
        mut variables: Array,
    ) -> Result<Response, Error> {
        let mut view = ModuleTemplate::new(&self.shell, "mfa")?;
        view.shared_icons = true;
        let overview = [("action", "overview")].into_iter().collect();
        let overview = self.shell.uri("mfa", &overview)?;
        let mut close = link_button(
            &view,
            &format!("{CORE}labels.close"),
            "actions-close",
            overview,
        )?;
        close.classes = "t3js-editform-close".into();
        view.doc_header.add_button(Button::Link(close), "left", 1);
        let save = InputButton {
            name: "save".into(),
            ..save_button(&view, "mfaConfigurationController")?
        };
        view.doc_header.add_button(Button::Input(save), "left", 2);
        let Some(content) = self.provider_content(provider, template)? else {
            // `PropagateResponseException` of the recovery codes
            let referrer = &self.request.normalized_params.http_referer;
            return Ok(Response::redirect(referrer, 303, &[]));
        };
        variables.insert("provider", self.object(provider));
        variables.insert("providerContent", content);
        view.render_response(Some(&format!("Mfa/{template}")), None, variables)
    }

    fn setup_form(&self, provider: Provider) -> Result<Response, Error> {
        self.form(provider, "Setup", Array::new())
    }

    fn edit_form(&self, provider: Provider) -> Result<Response, Error> {
        if provider.is_locked(&self.properties()) {
            return self.refuse("providerIsLocked");
        }
        let is_default = self.preferred_provider()? == Some(provider);
        let variables = [("isDefaultProvider", is_default)].into_iter().collect();
        self.form(provider, "Edit", variables)
    }

    /// `activateAction()`: the first usable provider becomes the default one.
    fn activate(&self, provider: Provider) -> Result<Response, Error> {
        let is_recommended = self.missing_recommended_provider()? == Some(provider);
        let request = submission(self.request);
        if !self.with_providers(|user| user.activate(provider, request))? {
            self.report("activate", false, provider)?;
            return self.redirect_to("setup", Some(provider));
        }
        let properties = self.properties();
        let has_other = |other: &Provider| {
            *other != provider
                && other.is_default_provider_allowed()
                && other.is_active(&properties)
        };
        if is_recommended
            || (self.preferred_provider()?.is_none()
                && provider.is_default_provider_allowed()
                && !self.allowed.iter().any(has_other))
        {
            self.set_default_provider(provider.identifier())?;
        }
        // The session began without a second step, which it must not ask for now.
        if !self.has_passed() {
            self.set_passed()?;
        }
        self.report("activate", true, provider)?;
        self.redirect_to("overview", None)
    }

    fn deactivate(&self, provider: Provider) -> Result<Response, Error> {
        let is_done = self.with_providers(|user| user.deactivate(provider))?;
        if is_done {
            // It is the default provider no more, which removes it from the settings.
            self.preferred_provider()?;
        }
        self.report("deactivate", is_done, provider)?;
        self.redirect_to("overview", None)
    }

    fn unlock(&self, provider: Provider) -> Result<Response, Error> {
        let change = self.with_providers(|user| user.unlock(provider))?;
        self.show_new_codes("unlock", &change, Severity::Warning)?;
        self.report("unlock", change.is_done, provider)?;
        self.redirect_to("overview", None)
    }

    fn save(&self, provider: Provider) -> Result<Response, Error> {
        let request = submission(self.request);
        let change = self.with_providers(|user| user.update(provider, request))?;
        self.show_new_codes("update", &change, Severity::Ok)?;
        if change.is_done {
            let body = self.request.body.as_ref();
            let default = body.and_then(|body| body.get(&"defaultProvider".into()));
            if default.is_some_and(Value::to_bool) {
                self.set_default_provider(provider.identifier())?;
            } else if self.preferred_provider()? == Some(provider) {
                self.set_default_provider("")?;
            }
        }
        self.report("save", change.is_done, provider)?;
        self.redirect_to("edit", Some(provider))
    }
}
