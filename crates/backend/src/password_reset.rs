//! `Authentication\PasswordReset` and `ResetPasswordController`: users reset their password with a
//! link in a mail.

use sha1::{Digest, Sha1};
use typo3_authentication::event::EnrichPasswordValidationContextDataEvent;
use typo3_authentication::password_hashing::constant_time_eq;
use typo3_authentication::password_policy::{ContextData, PasswordPolicyValidator, PolicyMessage};
use typo3_authentication::rate_limiter::RequestRateLimiter;
use typo3_authentication::user::{log_channel, log_level, row_to_array};
use typo3_database::{QueryBuilder, Restriction, Restrictions, Row, Value as DbValue};
use typo3_frontend::Response;
use typo3_html::utility::valid_email;
use typo3_localization::LocaleArgument;
use typo3_mail::Address;
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::authentication::BackendUser;
use crate::controller::localization_error;
use crate::event::PasswordHasBeenResetEvent;
use crate::login_view;
use crate::mail::Mail;
use crate::page::{set_up_basic_page_renderer, sitename};
use crate::php::{random_bytes, random_hex, to_int, to_string};
use crate::routing::{ReferenceType, RouteRedirect};
use crate::security::HashAlgo;
use crate::uri_builder::UriBuilder;
use crate::view::fluid_error;

/// `TOKEN_VALID_UNTIL` in seconds.
const TOKEN_LIFETIME: i64 = 7200;
/// `SysLog\Type::LOGIN` and `SysLog\Action\Login`.
const LOG_LOGIN: i64 = 255;
const PASSWORD_RESET_REQUEST: i64 = 5;
const PASSWORD_RESET_ACCOMPLISHED: i64 = 6;
/// `SysLog\Error`.
const SECURITY_NOTICE: i64 = 3;
const WARNING: i64 = 4;

/// `getPreparedQueryBuilder()`: the users who may reset their password.
fn query_builder<'a>(scope: &Scope<'a>) -> QueryBuilder<'a> {
    let access_time = scope.globals.access_time();
    let mut restrictions = Restrictions::default();
    for restriction in [
        Restriction::RootLevel {
            table_names: Vec::new(),
        },
        Restriction::Deleted,
        Restriction::StartTime { access_time },
        Restriction::EndTime { access_time },
        Restriction::Hidden,
    ] {
        restrictions.add(restriction);
    }
    let mut query = scope.database.query_builder(restrictions);
    let mut conditions = Vec::new();
    for (field, value) in [
        ("username", ""),
        ("username", "_cli_"),
        ("password", ""),
        ("email", ""),
    ] {
        let parameter = query.create_named_parameter(value);
        conditions.push(query.expr().neq(field, &parameter));
    }
    let for_admins = scope.backend.be(&["passwordResetForAdmins"]);
    if !for_admins.is_some_and(Value::to_bool) {
        let parameter = query.create_named_parameter(0);
        conditions.push(query.expr().eq("admin", &parameter));
    }
    query.from("be_users", None);
    for condition in conditions {
        query.and_where(condition);
    }
    query
}

/// `isEnabled()`.
pub(crate) fn is_enabled(scope: &Scope<'_>) -> Result<bool, Error> {
    let setting = scope.backend.be(&["passwordReset"]);
    if !setting.is_some_and(Value::to_bool) {
        return Ok(false);
    }
    let mut query = query_builder(scope);
    query.select(&["uid"]).set_max_results(1);
    let uid = query.fetch_one_value().map_err(database_error)?;
    Ok(uid.is_some_and(|uid| uid.as_int() > 0))
}

fn database_error(error: typo3_database::Error) -> Error {
    typo3_authentication::database::database_error(error)
}

fn text(record: &Array, field: &str) -> String {
    let value = record.get(&Key::from(field));
    value.map(to_string).unwrap_or_default()
}

/// `initiateReset()`: sends a mail when the address belongs to a user. Nothing tells the caller
/// whether it did.
pub(crate) fn initiate(
    scope: &Scope<'_>,
    request: &BackendRequest,
    email: &str,
) -> Result<(), Error> {
    let mail = Mail::new(scope, request)?;
    if !valid_email(email.as_bytes()) || !consume_attempt(scope, email)? {
        return Ok(());
    }
    let mut query = query_builder(scope);
    let parameter = query.create_named_parameter(email);
    let condition = query.expr().eq("email", &parameter);
    query.select(&["*"]).and_where(condition);
    let users = query.fetch_all().map_err(database_error)?;
    match users.as_slice() {
        [] => Ok(()),
        [user] => {
            let mut user = row_to_array(user);
            user.remove(&Key::from("password"));
            send_reset_mail(scope, request, &mail, user)
        }
        _ => send_ambiguous_mail(scope, request, &mail, email),
    }
}

/// `!hasExceededMaximumAttemptsForReset()`: "backendPasswordRecovery.rateLimiterFactory" of
/// Services.yaml.
fn consume_attempt(scope: &Scope<'_>, email: &str) -> Result<bool, Error> {
    RequestRateLimiter {
        id: "backend-password-recovery",
        limit: 3,
        interval: "30 minutes",
        policy: "sliding_window",
        system: &scope.instance.system,
        key: email,
        now: scope.globals.request_id.microtime as f64 / 1_000_000.0,
    }
    .consume(&mut scope.backend.rate_limits.borrow_mut())
}

fn send_ambiguous_mail(
    scope: &Scope<'_>,
    request: &BackendRequest,
    mail: &Mail<'_, '_>,
    email: &str,
) -> Result<(), Error> {
    let mut message = mail.create("PasswordReset/AmbiguousResetRequested")?;
    let recipient = Address::new(email, "").map_err(fluid_error)?;
    message.email.set_addresses("To", vec![recipient]);
    message.assign("email", email).map_err(fluid_error)?;
    mail.send(message).map_err(fluid_error)?;
    log(
        scope,
        request,
        "Sent password reset email to email address %s but with multiple accounts attached.",
        (PASSWORD_RESET_REQUEST, WARNING),
        0,
        [("email", Value::from(email))].into_iter().collect(),
    )
}

fn send_reset_mail(
    scope: &Scope<'_>,
    request: &BackendRequest,
    mail: &Mail<'_, '_>,
    user: Array,
) -> Result<(), Error> {
    let uid = to_int(user.get(&"uid".into()).unwrap_or(&Value::Null));
    let (email, name) = (text(&user, "email"), text(&user, "realName"));
    let link = create_link(scope, request, uid, &email)?;
    let mut message = mail.create("PasswordReset/ResetRequested")?;
    let recipient = Address::new(&email, &name).map_err(fluid_error)?;
    message.email.set_addresses("To", vec![recipient]);
    let language = match text(&user, "lang") {
        language if language.is_empty() || language == "0" => "en".to_owned(),
        language => language,
    };
    for (name, value) in [
        ("name", name.into()),
        ("email", email.as_str().into()),
        ("language", language.into()),
        ("resetLink", link.into()),
        ("username", text(&user, "username").into()),
        ("userData", Value::Array(user)),
    ] {
        message.assign(name, value).map_err(fluid_error)?;
    }
    mail.send(message).map_err(fluid_error)?;
    log(
        scope,
        request,
        "Sent password reset email to email address %s",
        (PASSWORD_RESET_REQUEST, SECURITY_NOTICE),
        uid,
        [("email", Value::from(email))].into_iter().collect(),
    )
}

/// What the link signs; the database only has a hash of it.
fn signature(scope: &Scope<'_>, token: &str, expires: i64, email: &str, uid: i64) -> String {
    let input = format!("{token}|{expires}|{email}|{uid}");
    let hash = &scope.backend.hash;
    hash.hmac(&input, "password-reset", HashAlgo::Sha3_256)
}

fn identity(email: &str, uid: i64) -> String {
    let digest = Sha1::digest(format!("{email}{uid}"));
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// `generateResetLinkForUser()`.
fn create_link(
    scope: &Scope<'_>,
    request: &BackendRequest,
    uid: i64,
    email: &str,
) -> Result<String, Error> {
    let token = random_hex(96);
    let expires = scope.globals.exec_time + TOKEN_LIFETIME;
    let hash = signature(scope, &token, expires, email, uid);
    update_user(
        scope,
        uid,
        [("password_reset_token", hashed(scope, &hash)?)],
    )?;
    let parameters = [
        ("t", Value::from(token)),
        ("e", expires.into()),
        ("i", identity(email, uid).into()),
    ];
    UriBuilder::new(scope, request).build_uri_from_route(
        "password_reset_validate",
        &parameters.into_iter().collect(),
        ReferenceType::AbsoluteUrl,
    )
}

/// `getDefaultHashInstance('BE')->getHashedPassword()`; without a hash nobody could sign in.
fn hashed(scope: &Scope<'_>, text: &str) -> Result<String, Error> {
    let auth = scope.auth();
    let hash = auth.password_hash_factory().default_hash_instance("BE")?;
    let hash = hash.hashed_password(text.as_bytes())?;
    hash.ok_or_else(|| Error::unsupported("a password that cannot be hashed"))
}

fn update_user<const N: usize>(
    scope: &Scope<'_>,
    uid: i64,
    values: [(&str, String); N],
) -> Result<(), Error> {
    let values: Row = values
        .into_iter()
        .map(|(field, value)| (field.to_owned(), DbValue::Text(value)))
        .collect();
    let user = [("uid", DbValue::Int(uid))];
    scope.database.update("be_users", &values, &user)
}

/// `findValidUserForToken()` for the parameters of the request.
fn find_user(scope: &Scope<'_>, request: &BackendRequest) -> Result<Option<Array>, Error> {
    let expires = request.query.get(&"e".into()).map_or(0, to_int);
    if expires < scope.globals.exec_time {
        return Ok(None);
    }
    let requested = text(&request.query, "i");
    let mut query = query_builder(scope);
    query.select(&[
        "uid",
        "username",
        "realName",
        "email",
        "password_reset_token",
        "password",
    ]);
    let rows = query.fetch_all().map_err(database_error)?;
    let user = rows.iter().map(row_to_array).find(|user| {
        let identity = identity(&text(user, "email"), uid_of(user));
        constant_time_eq(identity.as_bytes(), requested.as_bytes())
    });
    let Some(user) = user else {
        return Ok(None);
    };
    let token = text(&request.query, "t");
    let hash = signature(scope, &token, expires, &text(&user, "email"), uid_of(&user));
    let auth = scope.auth();
    let instance = auth.password_hash_factory().default_hash_instance("BE")?;
    let stored = text(&user, "password_reset_token");
    let is_valid = instance.check_password(hash.as_bytes(), &stored)?;
    Ok(is_valid.then_some(user))
}

fn uid_of(user: &Array) -> i64 {
    user.get(&"uid".into()).map_or(0, to_int)
}

/// `resetPassword()`: whether the user has the submitted password now.
fn reset_password(scope: &Scope<'_>, request: &BackendRequest) -> Result<bool, Error> {
    let submitted = |field: &str| {
        let body = request.body.as_ref();
        body.map(|body| text(body, field)).unwrap_or_default()
    };
    let (password, repeated) = (submitted("password"), submitted("passwordrepeat"));
    let Some(user) = find_user(scope, request)? else {
        return Ok(false);
    };
    if password.is_empty() || password != repeated {
        return Ok(false);
    }
    let context = ContextData {
        login_mode: "BE".into(),
        current_password_hash: text(&user, "password"),
        data: [
            ("currentUsername", text(&user, "username")),
            ("currentFullname", text(&user, "realName")),
        ]
        .into_iter()
        .collect(),
    };
    let events = &scope.instance.events;
    let event = events.dispatch(|| EnrichPasswordValidationContextDataEvent {
        context_data: context.clone(),
        user_data: user.clone(),
        initiating_class: "TYPO3\\CMS\\Backend\\Authentication\\PasswordReset".into(),
    })?;
    let context = event.map_or(context, |event| event.context_data);
    let auth = scope.auth();
    let factory = auth.password_hash_factory();
    let violations = password_policy(scope)?.violations(password.as_bytes(), &context, &factory)?;
    if !violations.is_empty() {
        return Ok(false);
    }
    let uid = uid_of(&user);
    let values = [
        ("password_reset_token", String::new()),
        ("password", hashed(scope, &password)?),
    ];
    update_user(scope, uid, values)?;
    events.dispatch(|| PasswordHasBeenResetEvent { user_id: uid })?;
    typo3_authentication::session::invalidate_all_sessions_by_user_id(
        &scope.database,
        "be_sessions",
        uid,
    )?;
    let data = [
        ("email", Value::from(text(&user, "email"))),
        ("user", uid.into()),
    ];
    log(
        scope,
        request,
        "Password reset successful for user %s",
        (PASSWORD_RESET_ACCOMPLISHED, SECURITY_NOTICE),
        uid,
        data.into_iter().collect::<Array>(),
    )?;
    Ok(true)
}

fn password_policy(scope: &Scope<'_>) -> Result<PasswordPolicyValidator, Error> {
    let policies = match scope.sys(&["passwordPolicies"]) {
        Some(Value::Array(policies)) => policies.clone(),
        _ => Array::new(),
    };
    let policy = match scope.backend.be(&["passwordPolicy"]) {
        None | Some(Value::Null) => "default".to_owned(),
        Some(Value::String(policy)) => String::from_utf8_lossy(policy).into_owned(),
        Some(_) => String::new(),
    };
    PasswordPolicyValidator::new(&policies, "updateUserPassword", &policy)
}

/// `log()`; `kind` has the action and the error.
fn log(
    scope: &Scope<'_>,
    request: &BackendRequest,
    details: &str,
    kind: (i64, i64),
    uid: i64,
    data: Array,
) -> Result<(), Error> {
    let (action, error) = kind;
    let values = [
        ("userid", DbValue::Int(uid)),
        ("type", DbValue::Int(LOG_LOGIN)),
        ("channel", DbValue::Text(log_channel(LOG_LOGIN).into())),
        ("level", DbValue::Text(log_level(LOG_LOGIN, error).into())),
        ("action", DbValue::Int(action)),
        ("error", DbValue::Int(error)),
        ("details", DbValue::Text(details.into())),
        (
            "log_data",
            DbValue::Text(crate::shell::json(&Value::Array(data), 0)),
        ),
        ("tablename", DbValue::Text("be_users".into())),
        ("recuid", DbValue::Int(uid)),
        (
            "IP",
            DbValue::Text(request.normalized_params.remote_address.clone()),
        ),
        ("tstamp", DbValue::Int(scope.globals.exec_time)),
        ("event_pid", DbValue::Int(0)),
        ("workspace", DbValue::Int(0)),
    ];
    let row: Row = values
        .into_iter()
        .map(|(column, value)| (column.to_owned(), value))
        .collect();
    scope.database.insert("sys_log", &row)
}

/// `ResetPasswordController`.
pub(crate) fn dispatch(
    scope: &Scope<'_>,
    request: &BackendRequest,
    action: &str,
) -> Result<Response, Error> {
    let controller = Controller { scope, request };
    if !is_enabled(scope)? {
        return controller.redirect_to_login();
    }
    match action {
        "forgetPasswordFormAction" => controller.forget_password_form(None),
        "initiatePasswordResetAction" => controller.initiate_password_reset(),
        "passwordResetAction" => controller.password_reset(),
        "passwordResetFinishAction" => controller.password_reset_finish(),
        _ => Err(Error::unsupported(format!(
            "the action {action} of ResetPasswordController"
        ))),
    }
}

struct Controller<'s, 'a> {
    scope: &'s Scope<'a>,
    request: &'s BackendRequest,
}

/// The variables of a form in addition to those of all.
type Variables = Vec<(&'static str, Value)>;

impl Controller<'_, '_> {
    fn redirect_to_login(&self) -> Result<Response, Error> {
        let url = self.url("login", &Array::new())?;
        Ok(Response::redirect(&url, 303, &[]))
    }

    /// `buildUriWithRedirect()`.
    fn url(&self, route: &str, parameters: &Array) -> Result<String, Error> {
        UriBuilder::new(self.scope, self.request).build_uri_with_redirect(
            route,
            parameters,
            RouteRedirect::from_query(&self.request.query)?,
            ReferenceType::AbsolutePath,
        )
    }

    /// The parameter `loginProvider` of links.
    fn login_provider(&self) -> Result<Array, Error> {
        match self.request.query.get(&"loginProvider".into()) {
            Some(Value::Array(_)) => Err(Error::engine(
                "Cannot assign array to property ResetPasswordController::$loginProvider of type string",
            )),
            Some(provider) if provider.to_bool() => {
                Ok([("loginProvider", provider.clone())].into_iter().collect())
            }
            _ => Ok(Array::new()),
        }
    }

    /// `initialize()` and the rendering; somebody signed in is sent away.
    fn render(
        &self,
        template: &str,
        variables: impl FnOnce() -> Result<Variables, Error>,
    ) -> Result<Response, Error> {
        let Self { scope, request } = self;
        let is_logged_in = {
            let user = scope.user.borrow();
            user.as_ref().is_some_and(BackendUser::is_logged_in)
        };
        if is_logged_in {
            let url = UriBuilder::new(scope, request).build_uri_from_route(
                "login",
                &Array::new(),
                ReferenceType::AbsolutePath,
            )?;
            return Ok(Response::redirect(&url, 303, &[]));
        }
        login_view::use_browser_language(scope, request);
        let localization = &scope.backend.localization;
        let locale = localization
            .locales
            .create_locale(&scope.language.borrow(), None);
        let language = localization.create_language_service(LocaleArgument::Locale(&locale));
        let mut renderer = crate::view::page_renderer(scope.instance, scope.backend)?;
        set_up_basic_page_renderer(scope, request, &mut renderer, locale.name())?;
        renderer.set_title(&format!("TYPO3 CMS Login: {}", sitename(scope)));
        for module in ["bootstrap", "@typo3/backend/login.js"] {
            renderer
                .load_java_script_module(module)
                .map_err(crate::page::page_renderer_error)?;
        }
        login_view::add_styles(scope, request, &mut renderer);
        let mut all: Array = [
            ("enablePasswordReset", Value::Bool(is_enabled(scope)?)),
            (
                "referrerCheckEnabled",
                scope.feature("security.backend.enforceReferrer").into(),
            ),
            ("loginUrl", request.server.uri.to_string().into()),
            ("loginFootnote", login_view::footnote(scope).into()),
            (
                "copyright",
                crate::controller::copyright_notice(scope, &language)?.into(),
            ),
        ]
        .into_iter()
        .collect();
        for (name, value) in variables()? {
            all.insert(name, value);
        }
        login_view::render(scope, request, renderer, &locale, template, &all)
    }

    /// `forgetPasswordFormAction()`, or the answer for a submitted address.
    fn forget_password_form(&self, email: Option<&str>) -> Result<Response, Error> {
        self.render("Login/ForgetPasswordForm", || {
            let parameters = self.login_provider()?;
            let mut variables = vec![
                (
                    "formUrl",
                    self.url("password_forget_initiate_reset", &parameters)?
                        .into(),
                ),
                ("returnUrl", self.url("login", &parameters)?.into()),
            ];
            if let Some(email) = email {
                variables.push(("email", email.into()));
                if valid_email(email.as_bytes()) {
                    initiate(self.scope, self.request, email)?;
                    variables.push(("resetInitiated", true.into()));
                } else {
                    variables.push(("invalidEmail", true.into()));
                }
            }
            Ok(variables)
        })
    }

    fn initiate_password_reset(&self) -> Result<Response, Error> {
        let body = self.request.body.as_ref();
        let email = match body.and_then(|body| body.get(&"email".into())) {
            Some(Value::String(email)) => String::from_utf8_lossy(email).into_owned(),
            _ => String::new(),
        };
        let mut response = self.forget_password_form(Some(&email))?;
        if response.status == 200 {
            // Hides how long the search and the mail took: 200 milliseconds to 3 seconds.
            let random = random_bytes(8)
                .into_iter()
                .fold(0, |random, byte| random << 8 | u64::from(byte));
            response.delay = 200 + (random % 2801) as u32;
        }
        Ok(response)
    }

    fn password_reset(&self) -> Result<Response, Error> {
        self.reset_password_form(|| {
            let is_valid = find_user(self.scope, self.request)?.is_some();
            Ok(if is_valid { None } else { Some("invalidToken") })
        })
    }

    fn password_reset_finish(&self) -> Result<Response, Error> {
        if find_user(self.scope, self.request)?.is_none() {
            return self.password_reset();
        }
        self.reset_password_form(|| {
            let is_reset = reset_password(self.scope, self.request)?;
            Ok(Some(if is_reset { "resetExecuted" } else { "error" }))
        })
    }

    /// `initializeResetPasswordView()`; `state` returns the variable for what happened.
    fn reset_password_form(
        &self,
        state: impl FnOnce() -> Result<Option<&'static str>, Error>,
    ) -> Result<Response, Error> {
        self.render("Login/ResetPasswordForm", || {
            let login_provider = self.login_provider()?;
            let mut parameters = login_provider.clone();
            let mut variables = Variables::new();
            for (parameter, variable) in
                [("t", "token"), ("i", "identity"), ("e", "expirationDate")]
            {
                let value = self.request.query.get(&parameter.into()).cloned();
                let value = value.unwrap_or_else(|| "".into());
                if value.to_bool() {
                    parameters.insert(parameter, value.clone());
                }
                variables.push((variable, value));
            }
            variables.push((
                "formUrl",
                self.url("password_reset_finish", &parameters)?.into(),
            ));
            variables.push((
                "restartUrl",
                self.url("password_forget", &login_provider)?.into(),
            ));
            let mut requirements = Array::new();
            for requirement in password_policy(self.scope)?.requirements()? {
                requirements.insert(
                    requirement.identifier.clone(),
                    self.policy_text(&requirement)?,
                );
            }
            variables.push(("passwordRequirements", requirements.into()));
            if let Some(state) = state()? {
                variables.push((state, true.into()));
            }
            Ok(variables)
        })
    }

    fn policy_text(&self, message: &PolicyMessage) -> Result<String, Error> {
        let localization = &self.scope.backend.localization;
        let language = self.scope.language.borrow();
        let locale = localization.locales.create_locale(&language, None);
        let labels = localization.create_language_service(LocaleArgument::Locale(&locale));
        let label = labels.sl(&message.label).map_err(localization_error)?;
        let text = message
            .minimum_length
            .and_then(|length| typo3_datahandler::php::sprintf(&label, &[length.into()]));
        Ok(text.unwrap_or(label))
    }
}
