//! Multi-factor authentication in the backend: `AbstractMfaController` and what its controllers
//! share. `MfaVerificationFailedEvent` is not dispatched to extensions.

mod administration;
mod configuration;
mod login;
mod setup;

use std::rc::Rc;

use typo3_authentication::mfa::{Properties, Provider, Setup, Submission, UserProviders};
use typo3_fluid_typo3::TemplatePathsArray;
use typo3_fluid_typo3::messaging::{FlashMessage, Severity};
use typo3_php::{Array, Object, Value};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::authentication::BackendUser;
use crate::data_handler::{FLASH_MESSAGES, enqueue_in_session};
use crate::php::{date, path, to_int, to_string};
use crate::routing::{ReferenceType, RouteRedirect};
use crate::shell::Shell;
use crate::uri_builder::UriBuilder;
use crate::view::{fluid_error, value_string};

pub(crate) use administration::{
    handle_request as administrate, is_allowed as is_deactivation_allowed, user_record,
};
pub(crate) use configuration::handle_request as configure;
pub(crate) use login::handle_request as authenticate;
pub(crate) use setup::handle_request as set_up;

const LABELS: &str = "LLL:EXT:backend/Resources/Private/Language/locallang_mfa.xlf:";
const PROVIDER_LABELS: &str = "LLL:EXT:core/Resources/Private/Language/locallang_mfa_provider.xlf:";

/// `$request->getQueryParams()[$name] ?? $request->getParsedBody()[$name] ?? $default`.
fn parameter(request: &BackendRequest, name: &str, default: &str) -> String {
    let value = [Some(&request.query), request.body.as_ref()]
        .into_iter()
        .flatten()
        .find_map(|parameters| parameters.get(&name.into()).filter(|v| !v.is_null()));
    value.map_or_else(|| default.to_owned(), to_string)
}

fn body_parameter(request: &BackendRequest, name: &str) -> String {
    let body = request.body.as_ref();
    let value = body.and_then(|body| body.get(&name.into()));
    value.map(to_string).unwrap_or_default()
}

fn submission(request: &BackendRequest) -> Submission<'_> {
    Submission {
        query: &request.query,
        body: request.body.as_ref(),
    }
}

/// `MfaProviderManifest` for templates, with the state of the current user.
struct ProviderObject {
    provider: Provider,
    properties: Properties,
}

impl Object for ProviderObject {
    fn class_name(&self) -> &str {
        "TYPO3\\CMS\\Core\\Authentication\\Mfa\\MfaProviderManifest"
    }

    fn instance_of(&self, class: &str) -> bool {
        [
            self.class_name(),
            "TYPO3\\CMS\\Core\\Authentication\\Mfa\\MfaProviderManifestInterface",
        ]
        .contains(&class)
    }

    fn property(&self, name: &str) -> Option<Value> {
        let provider = self.provider;
        Some(match name {
            "identifier" => provider.identifier().into(),
            "title" | "description" | "setupInstructions" => provider.label(name).into(),
            "iconIdentifier" => provider.icon_identifier().into(),
            "defaultProviderAllowed" => provider.is_default_provider_allowed().into(),
            _ => return None,
        })
    }

    fn has_method(&self, name: &str) -> bool {
        matches!(name, "getIdentifier" | "isActive" | "isLocked")
    }

    fn call_method(&self, name: &str, _: Vec<Value>) -> Result<Value, typo3_php::Error> {
        Ok(match name {
            "isActive" => self.provider.is_active(&self.properties).into(),
            "isLocked" => self.provider.is_locked(&self.properties).into(),
            _ => self.provider.identifier().into(),
        })
    }
}

/// A provider as the templates of mails see it.
pub(crate) fn provider_object(provider: Provider, properties: Properties) -> Value {
    Value::Object(Rc::new(ProviderObject {
        provider,
        properties,
    }))
}

struct Controller<'s, 'a> {
    scope: &'s Scope<'a>,
    request: &'s BackendRequest,
    shell: Shell<'s, 'a>,
    is_required: bool,
    /// `$this->allowedProviders`.
    allowed: Vec<Provider>,
}

impl<'s, 'a> Controller<'s, 'a> {
    /// `initializeMfaConfiguration()`.
    fn new(scope: &'s Scope<'a>, request: &'s BackendRequest) -> Result<Self, Error> {
        let shell = Shell::new(scope, request)?;
        let is_required = scope
            .user
            .borrow_mut()
            .as_mut()
            .expect("the route needs a user")
            .is_mfa_setup_required(&scope.auth())?;
        let ts_config = shell.ts_config()?;
        let disabled = path(&ts_config, &["auth.", "mfa.", "disableProviders"]);
        let disabled = disabled.map(to_string).unwrap_or_default();
        let is_allowed = |provider: &Provider| {
            let identifier = provider.identifier();
            let user = scope.user.borrow();
            user.as_ref()
                .is_some_and(|user| user.check("mfa_providers", identifier))
                && !disabled.split(',').any(|disabled| disabled == identifier)
        };
        Ok(Self {
            scope,
            request,
            is_required,
            allowed: Provider::ALL.into_iter().filter(is_allowed).collect(),
            shell,
        })
    }

    /// The provider, if the user may have it.
    fn allowed_provider(&self, identifier: &str) -> Option<Provider> {
        let provider = Provider::from_identifier(identifier);
        provider.filter(|provider| self.allowed.contains(provider))
    }

    /// `getRecommendedProvider()`: from user TSconfig, else `BE.recommendedMfaProvider`.
    fn recommended_provider(&self) -> Result<Option<Provider>, Error> {
        let ts_config = self.shell.ts_config()?;
        let of_user = path(&ts_config, &["auth.", "mfa.", "recommendedProvider"]);
        let global = self.scope.backend.be(&["recommendedMfaProvider"]);
        Ok([of_user, global].into_iter().flatten().find_map(|name| {
            let provider = self.allowed_provider(&to_string(name));
            provider.filter(|provider| provider.is_default_provider_allowed())
        }))
    }

    fn with_user<R>(&self, f: impl FnOnce(&mut BackendUser) -> R) -> R {
        let mut user = self.scope.user.borrow_mut();
        f(user.as_mut().expect("the route needs a user"))
    }

    /// Reads or changes the providers of the user.
    fn with_providers<R>(
        &self,
        f: impl FnOnce(&mut UserProviders<'_, '_>) -> Result<R, Error>,
    ) -> Result<R, Error> {
        let ctx = self.scope.auth();
        self.with_user(|user| {
            f(&mut UserProviders {
                ctx: &ctx,
                user: user.user.get_or_insert_with(Array::new),
                table: "be_users",
            })
        })
    }

    fn properties(&self) -> Properties {
        self.with_user(|user| user.user.as_ref().map(Properties::of))
            .unwrap_or_default()
    }

    fn has_passed(&self) -> bool {
        self.with_user(|user| user.session_data("mfa"))
            .is_some_and(|passed| passed.to_bool())
    }

    /// `setAndSaveSessionData('mfa', true)`: the second step is done.
    fn set_passed(&self) -> Result<(), Error> {
        let ctx = self.scope.auth();
        self.with_user(|user| user.set_and_save_session_data(&ctx, "mfa", true.into()))
    }

    /// `$user->uc['mfa']['defaultProvider']`.
    fn set_default_provider(&self, identifier: &str) -> Result<(), Error> {
        let ctx = self.scope.auth();
        self.with_user(|user| {
            let mut settings = match user.uc.get(&"mfa".into()) {
                Some(Value::Array(settings)) => settings.clone(),
                _ => Array::new(),
            };
            settings.insert("defaultProvider", identifier);
            user.uc.insert("mfa", settings);
            user.write_uc(&ctx)
        })
    }

    fn object(&self, provider: Provider) -> Value {
        provider_object(provider, self.properties())
    }

    /// Providers by identifier for a template.
    fn objects(&self, providers: impl IntoIterator<Item = Provider>) -> Value {
        let objects: Array = providers
            .into_iter()
            .map(|provider| (provider.identifier(), self.object(provider)))
            .collect();
        objects.into()
    }

    /// `buildUriWithRedirect()` with the redirect of the request.
    fn url(&self, route: &str, parameters: &[(&str, &str)]) -> Result<String, Error> {
        let parameters: Array = parameters.iter().copied().collect();
        UriBuilder::new(self.scope, self.request).build_uri_with_redirect(
            route,
            &parameters,
            RouteRedirect::from_query(&self.request.query)?,
            ReferenceType::AbsolutePath,
        )
    }

    /// Without the session the user has to start over.
    fn log_off(&self) -> Result<(), Error> {
        let ctx = self.scope.auth();
        self.with_user(|user| user.logoff(&ctx))
    }

    fn enqueue(&self, message: String, title: String, severity: Severity) -> Result<(), Error> {
        let message = FlashMessage {
            message,
            title,
            severity,
            store_in_session: true,
        };
        enqueue_in_session(&self.shell, FLASH_MESSAGES, message)
    }

    /// A label with the title of a provider.
    fn label(&self, key: &str, provider: Provider) -> Result<String, Error> {
        let title = self.shell.sl(&provider.label("title"))?;
        self.shell
            .sl(&format!("{LABELS}{key}"))
            .map(|label| sprintf(&label, &[title.into()]))
    }

    /// `handleRequest()` of a provider: its part of a form. `None` when it cannot be set up,
    /// which leaves a message.
    fn provider_content(&self, provider: Provider, view: &str) -> Result<Option<String>, Error> {
        let properties = self.properties();
        let property = |name: &str| properties.get(provider, name).cloned();
        let time = |name: &str| self.date_time(property(name).as_ref().map_or(0, to_int));
        let mut variables = vec![("providerIdentifier", Value::from(provider.identifier()))];
        match view {
            "Setup" => {
                let setup = self.with_providers(|user| {
                    let setup = user.setup(provider);
                    Ok(setup.map(|setup| (user.checksum(&setup), setup)))
                })?;
                let Some((checksum, setup)) = setup else {
                    let label = |name: &str| {
                        let key = format!("setup.recoveryCodes.noActiveProviders.{name}");
                        self.shell.sl(&format!("{PROVIDER_LABELS}{key}"))
                    };
                    self.enqueue(label("message")?, label("title")?, Severity::Warning)?;
                    return Ok(None);
                };
                variables.push(("checksum", checksum.into()));
                match setup {
                    Setup::Totp { secret, url } => variables.extend([
                        ("secret", secret.into()),
                        ("qrCode", typo3_authentication::qr_code::svg(&url)?.into()),
                        ("totpAuthUrl", url.into()),
                    ]),
                    Setup::RecoveryCodes(codes) => {
                        variables.push(("recoveryCodes", codes.join("\n").into()));
                    }
                }
            }
            "Edit" => variables.extend([
                ("name", property("name").unwrap_or(Value::Null)),
                ("lastUsed", time("lastUsed").into()),
                ("updated", time("updated").into()),
                (
                    "amountOfCodesLeft",
                    (properties.recovery_codes().len() as i64).into(),
                ),
            ]),
            _ => variables.push(("isLocked", provider.is_locked(&properties).into())),
        }
        let directory = match provider {
            Provider::Totp => "Totp",
            Provider::RecoveryCodes => "RecoveryCodes",
        };
        let root = |name: &str| vec![(0, format!("EXT:core/Resources/Private/{name}"))];
        let paths = TemplatePathsArray {
            template_root_paths: root("Templates"),
            partial_root_paths: root("Partials"),
            layout_root_paths: root("Layouts"),
        };
        let template = format!("Authentication/MfaProvider/{directory}/{view}");
        let view = crate::view::create_view_of_paths(&self.shell, &paths);
        view.assign_multiple(&variables.into_iter().collect())
            .map_err(fluid_error)?;
        let content = view.render(Some(&template)).map_err(fluid_error)?;
        Ok(Some(value_string(&content)))
    }

    /// `getDateTime()`.
    fn date_time(&self, timestamp: i64) -> String {
        if timestamp == 0 {
            return String::new();
        }
        let format = |name: &str| self.scope.sys_string(&[name]);
        date(
            &format!("{} {}", format("ddmmyy"), format("hhmm")),
            timestamp,
        )
    }
}

fn sprintf(format: &str, arguments: &[Value]) -> String {
    typo3_datahandler::php::sprintf(format, arguments).unwrap_or_else(|| format.into())
}
