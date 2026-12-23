//! `Controller\LoginController`.

use typo3_authentication::security::RequestToken;
use typo3_extbase::mvc::{ActionArguments, ActionContext, Controller, Forward, Response, View};
use typo3_extbase::reflection::{ClassSchema, Method, Parameter, Type};
use typo3_extbase::{Error, Result};
use typo3_fluid::TemplateView;
use typo3_fluid_typo3::php::{to_int, value_to_string};
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Value};

use crate::event::{
    BeforeRedirectEvent, LoginConfirmedEvent, LoginErrorOccurredEvent, LogoutConfirmedEvent,
    ModifyLoginFormViewEvent,
};
use crate::redirect::{self, RedirectConfiguration};
use crate::{class, int, is_logged_in, parameter, storage_page_ids};

pub(crate) struct LoginController;

/// What `initializeAction()` keeps in the controller.
struct State {
    login_type: String,
    redirect_url: String,
    configuration: RedirectConfiguration,
}

impl State {
    fn new(context: &mut ActionContext) -> Result<Self> {
        let request = context.extbase.services().request();
        let login_type = parameter(&request, "logintype");
        let login_type = login_type.map_or(Ok(String::new()), |value| value_to_string(&value))?;
        let configuration = RedirectConfiguration::from_settings(&context.settings)?;
        let mut redirect_url = String::new();
        if ["login", "logout"].contains(&&*login_type) && !is_redirect_disabled(context) {
            let referrer = match context.request.argument("redirectReferrer") {
                Some(Value::Array(_)) => {
                    return Err(Error::new(
                        typo3_php::Error::TYPE_ERROR,
                        0,
                        concat!(
                            class!("Redirect\\RedirectHandler"),
                            "::processRedirect(): Argument #4 ($redirectModeReferrer) must be of type string, array given"
                        ),
                    ));
                }
                Some(referrer) => value_to_string(referrer)?,
                None => String::new(),
            };
            redirect_url =
                redirect::process_redirect(context, &login_type, &configuration, &referrer)?;
        }
        Ok(Self {
            login_type,
            redirect_url,
            configuration,
        })
    }

    fn is_logout(&self, context: &ActionContext) -> bool {
        self.login_type == "logout" && !is_logged_in(context)
    }

    fn is_login_error(&self, context: &ActionContext) -> bool {
        self.login_type == "login" && !is_logged_in(context)
    }

    /// `handleRedirect()`.
    fn redirect(&self, context: &mut ActionContext) -> Result<Option<Response>> {
        if self.redirect_url.is_empty() {
            return Ok(None);
        }
        let event = context.extbase.dispatch(|| BeforeRedirectEvent {
            login_type: self.login_type.clone(),
            redirect_url: self.redirect_url.clone(),
            request: context.request.clone(),
        })?;
        let url = event.map_or_else(|| self.redirect_url.clone(), |event| event.redirect_url);
        if url.is_empty() {
            return Ok(None);
        }
        context.redirect_to_uri(&url).map(Some)
    }
}

fn is_redirect_disabled(context: &ActionContext) -> bool {
    let setting = |name: &str| context.settings.at(&[name]).is_some_and(Value::to_bool);
    let request = context.extbase.services().request();
    parameter(&request, "noredirect").is_some_and(|value| to_int(&value) == 1)
        || setting("noredirect")
        || setting("redirectDisable")
}

/// `$this->view` for listeners.
fn view(context: &ActionContext) -> Result<TemplateView> {
    match &context.view {
        View::Fluid(view) => Ok(view.clone()),
        View::Json(_) => Err(Error::unsupported("the login form as JSON")),
    }
}

/// `getPermaloginStatus()`: -1 hides the checkbox.
fn permalogin_status(context: &ActionContext) -> i64 {
    let variables = context.extbase.services().configuration_variables();
    let permalogin = variables.at(&["FE", "permalogin"]).map_or(0, to_int);
    let is_disabled = permalogin > 1
        || int(&context.settings, "showPermaLogin") == 0
        || matches!(variables.at(&["FE", "lifetime"]), Some(Value::Int(0)));
    if is_disabled { -1 } else { permalogin }
}

impl LoginController {
    fn login(&self, state: &State, context: &mut ActionContext) -> Result<Response> {
        let extbase = context.extbase.clone();
        let request = context.request.clone();
        let form = view(context)?;
        if state.is_logout(context) {
            extbase.dispatch(|| LogoutConfirmedEvent {
                view: form.clone(),
                request: request.clone(),
            })?;
        } else if state.is_login_error(context) {
            extbase.dispatch(|| LoginErrorOccurredEvent {
                request: request.clone(),
            })?;
        }
        if is_logged_in(context) {
            let shows_logout = context
                .settings
                .at(&["showLogoutFormAfterLogin"])
                .is_some_and(Value::to_bool);
            return Ok(Response::forward(
                if state.login_type == "login" && !shows_logout {
                    Forward {
                        arguments: Some([("showLoginMessage", true)].into_iter().collect()),
                        ..Forward::to("overview")
                    }
                } else {
                    Forward::to("logout")
                },
            ));
        }
        if let Some(response) = state.redirect(context)? {
            return Ok(response);
        }
        extbase.dispatch(|| ModifyLoginFormViewEvent {
            view: form,
            request: request.clone(),
        })?;

        let message = if state.is_login_error(context) {
            "error"
        } else if state.login_type == "logout" {
            "logout"
        } else {
            "welcome"
        };
        let disabled = is_redirect_disabled(context);
        let redirect_url = if disabled {
            String::new()
        } else {
            redirect::login_form_redirect_url(context, &state.configuration)?
        };
        let referrer = request.argument("redirectReferrer");
        let referrer = referrer.map_or(Ok(String::new()), value_to_string)?;
        let pages: Vec<String> = storage_page_ids(context)?
            .iter()
            .map(i64::to_string)
            .collect();
        let mut token = RequestToken::create("core/user-auth/fe", extbase.services().now());
        token.params.insert("pid", pages.join(","));
        context.assign("messageKey", message)?;
        context.assign("permaloginStatus", permalogin_status(context))?;
        context.assign("redirectURL", redirect_url)?;
        context.assign("redirectReferrer", referrer)?;
        context.assign("referer", redirect::referrer_for_login_form(context)?)?;
        context.assign("noRedirect", disabled)?;
        context.assign("requestToken", Value::object(token))?;
        context.html_response(None)
    }

    fn overview(
        &self,
        state: &State,
        context: &mut ActionContext,
        arguments: &ActionArguments,
    ) -> Result<Response> {
        if !is_logged_in(context) {
            return Ok(Response::forward(Forward::to("login")));
        }
        let overview = view(context)?;
        context.extbase.dispatch(|| LoginConfirmedEvent {
            view: overview,
            request: context.request.clone(),
        })?;
        if let Some(response) = state.redirect(context)? {
            return Ok(response);
        }
        context.assign("user", user(context)?)?;
        context.assign("showLoginMessage", arguments.value("showLoginMessage"))?;
        context.html_response(None)
    }
}

/// The record of the user.
fn user(context: &ActionContext) -> Result<Option<Array>> {
    Ok(context.extbase.services().frontend_user()?.user)
}

impl Controller for LoginController {
    fn schema(&self) -> ClassSchema {
        ClassSchema::controller(class!("Controller\\LoginController"))
            .method(Method::action("loginAction"))
            .method(
                Method::action("overviewAction")
                    .parameter(Parameter::new("showLoginMessage", Type::bool()).default(false)),
            )
            .method(Method::action("logoutAction"))
    }

    fn call_action(
        &self,
        method: &str,
        context: &mut ActionContext,
        arguments: &ActionArguments,
    ) -> Result<Response> {
        let state = State::new(context)?;
        match method {
            "loginAction" => self.login(&state, context),
            "overviewAction" => self.overview(&state, context, arguments),
            "logoutAction" => {
                context.assign("user", user(context)?)?;
                context.assign("noRedirect", is_redirect_disabled(context))?;
                context.html_response(None)
            }
            _ => context.unknown_action(method),
        }
    }
}
