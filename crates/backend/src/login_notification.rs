//! The mails about logins: `Security\EmailLoginNotification` for `AfterUserLoggedInEvent` and
//! `EventListener\FailedLoginAttemptNotification` for `LoginAttemptFailedEvent`, and both listeners
//! of `MfaVerificationFailedEvent`. The listeners of extensions come before those of the core.

use typo3_authentication::event::{EventRequest, MfaVerificationFailedEvent};
use typo3_authentication::mfa::{Properties, Provider};
use typo3_authentication::user::row_to_array;
use typo3_database::{Order, Restrictions};
use typo3_html::utility::valid_email;
use typo3_mail::Address;
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::authentication::{BackendUser, login_request};
use crate::mail::{Mail, is_transport_error};
use crate::php::{to_int, to_string};
use crate::view::fluid_error;

/// `$warningPeriod` and `$failedLoginAttemptsThreshold`.
const WARNING_PERIOD: i64 = 3600;
const THRESHOLD: usize = 3;
/// `SysLog\Type::LOGIN` and `SysLog\Action\Login`.
const LOG_LOGIN: i64 = 255;
const ATTEMPT: i64 = 3;
const SEND_FAILURE_WARNING_EMAIL: i64 = 4;

/// `MfaVerificationFailedEvent`.
pub(crate) fn mfa_failed(
    scope: &Scope<'_>,
    request: &BackendRequest,
    provider: Provider,
) -> Result<(), Error> {
    let user = scope.user.borrow().clone();
    let user = user.expect("the user of the first step");
    let ctx = scope.auth();
    let login = login_request(scope, request);
    ctx.events.dispatch(|| MfaVerificationFailedEvent {
        properties: user.user.as_ref().map(Properties::of).unwrap_or_default(),
        user: user.clone(),
        request: EventRequest::new(&login, ctx.remote_address),
        provider,
    })?;
    send_mfa_mail(scope, request, provider)?;
    warn_about_failures(scope, request, &user)
}

/// `EmailLoginNotification::emailAtLogin()`.
pub(crate) fn email_at_login(scope: &Scope<'_>, request: &BackendRequest) -> Result<(), Error> {
    let mode = scope.backend.be_int(&["warning_mode"]);
    let warning_address = scope.backend.be_string(&["warning_email_addr"]);
    let has_warning = mode > 0 && !warning_address.is_empty() && warning_address != "0";
    let (is_admin, address) = {
        let user = scope.user.borrow();
        let user = user.as_ref().expect("the user who logged in");
        let address = user.user_field("email").map(to_string);
        let address = address.filter(|address| {
            is_email_me_at_login_enabled(user) && valid_email(address.as_bytes())
        });
        (user.is_admin(), address)
    };
    if !has_warning && address.is_none() {
        return Ok(());
    }
    let mail = Mail::new(scope, request)?;
    // 1 for every login, 2 for those of administrators
    if has_warning && (mode & 1 != 0 || (is_admin && mode & 2 != 0)) {
        let prefix = if is_admin {
            "[AdminLoginWarning]"
        } else {
            "[LoginWarning]"
        };
        send_login_mail(scope, &mail, &warning_address, Some(prefix))?;
    }
    if let Some(address) = address {
        send_login_mail(scope, &mail, &address, None)?;
    }
    Ok(())
}

/// `sendEmail()`: a mail that cannot be sent keeps nobody from signing in, an address that is
/// none does.
fn send_login_mail(
    scope: &Scope<'_>,
    mail: &Mail<'_, '_>,
    recipients: &str,
    prefix: Option<&str>,
) -> Result<(), Error> {
    let recipients: Result<Vec<Address>, _> = recipients.split(',').map(Address::parse).collect();
    let recipients = recipients.map_err(fluid_error)?;
    let mut message = mail.create("Security/LoginNotification")?;
    message.email.set_addresses("To", recipients);
    let user = crate::login_view::user_record(scope).unwrap_or_default();
    let language = user.get(&"lang".into()).filter(|lang| lang.to_bool());
    let language = language.cloned().unwrap_or_else(|| "en".into());
    for (name, value) in [
        ("user", Value::Array(user)),
        ("prefix", prefix.map_or(Value::Null, Value::from)),
        ("language", language),
        ("headline", "TYPO3 Backend Login notification".into()),
    ] {
        message.assign(name, value).map_err(fluid_error)?;
    }
    match mail.send(message) {
        Err(error) if typo3_fluid_typo3::is_unsupported(&error) => Err(fluid_error(error)),
        _ => Ok(()),
    }
}

/// `FailedLoginAttemptNotification`: a mail after more than three failures within an hour.
pub(crate) fn warn_about_failures(
    scope: &Scope<'_>,
    request: &BackendRequest,
    user: &BackendUser,
) -> Result<(), Error> {
    let recipient = scope.backend.be_string(&["warning_email_addr"]);
    if !valid_email(recipient.as_bytes()) {
        return Ok(());
    }
    let mut since = scope.globals.exec_time - WARNING_PERIOD;
    let last_mail = log_entries(scope, SEND_FAILURE_WARNING_EMAIL, since, Order::Desc)?;
    if let Some(last_mail) = last_mail.first() {
        since = to_int(last_mail.get(&"tstamp".into()).unwrap_or(&Value::Null));
    }
    let failures = log_entries(scope, ATTEMPT, since, Order::Asc)?;
    let count = failures.len();
    if count <= THRESHOLD {
        return Ok(());
    }
    let mail = Mail::new(scope, request)?;
    let mut message = mail.create("Security/LoginAttemptFailedWarning")?;
    let address = Address::parse(&recipient).map_err(fluid_error)?;
    message.email.set_addresses("To", vec![address]);
    let lines: Array = failures.into_iter().map(log_line).collect();
    message.assign("lines", lines).map_err(fluid_error)?;
    match mail.send(message) {
        Err(error) if !is_transport_error(&error) => return Err(fluid_error(error)),
        _ => {}
    }
    user.writelog(
        &scope.auth(),
        LOG_LOGIN,
        SEND_FAILURE_WARNING_EMAIL,
        0,
        "Failure warning (%s failures within %s seconds) sent by email to %s",
        vec![
            (count as i64).into(),
            WARNING_PERIOD.into(),
            recipient.into(),
        ],
    )
}

/// `FailedMfaAttemptNotification`: tells users that somebody knows their password.
fn send_mfa_mail(
    scope: &Scope<'_>,
    request: &BackendRequest,
    provider: Provider,
) -> Result<(), Error> {
    let user = crate::login_view::user_record(scope).unwrap_or_default();
    let field = |name: &str| {
        let value = user.get(&Key::from(name));
        value.map(to_string).unwrap_or_default()
    };
    let address = field("email");
    if !valid_email(address.as_bytes()) {
        return Ok(());
    }
    let mail = Mail::new(scope, request)?;
    let mut message = mail.create("Mfa/FailedMfaNotification")?;
    let address = Address::new(&address, &field("realName")).map_err(fluid_error)?;
    message.email.set_addresses("To", vec![address]);
    let provider = crate::mfa::provider_object(provider, Properties::of(&user));
    message.assign("provider", provider).map_err(fluid_error)?;
    mail.send(message).map_err(fluid_error)
}

/// The entries of `sys_log` about an action, by time.
fn log_entries(
    scope: &Scope<'_>,
    action: i64,
    since: i64,
    order: Order,
) -> Result<Vec<Array>, Error> {
    let restrictions = Restrictions::default_container(scope.globals.access_time());
    let mut query = scope.database.query_builder(restrictions);
    query.select(&["*"]).from("sys_log", None);
    for (field, value) in [("type", LOG_LOGIN), ("action", action)] {
        let parameter = query.create_named_parameter(value);
        let condition = query.expr().eq(field, &parameter);
        query.and_where(condition);
    }
    let parameter = query.create_named_parameter(since);
    let condition = query.expr().gt("tstamp", &parameter);
    query.and_where(condition).order_by("tstamp", order);
    let rows = query
        .fetch_all()
        .map_err(typo3_authentication::database::database_error)?;
    Ok(rows.iter().map(row_to_array).collect())
}

/// A log entry with its text.
fn log_line(row: Array) -> Value {
    let text = |field: &str| {
        let value = row.get(&Key::from(field));
        value.map(to_string).unwrap_or_default()
    };
    let data = match crate::shell::json_decode(&text("log_data")) {
        Some(Value::Array(data)) => data,
        _ => Array::new(),
    };
    let details = typo3_datahandler::log::format_log_details(&text("details"), &data);
    let details = details.replace("###IP###", &text("IP"));
    let line: Array = [("row", Value::Array(row)), ("text", details.into())]
        .into_iter()
        .collect();
    line.into()
}

/// `getUserSettings()->isEmailMeAtLoginEnabled()`: from `user_settings`, which older records do not
/// have.
fn is_email_me_at_login_enabled(user: &BackendUser) -> bool {
    const SETTING: &str = "emailMeAtLogin";
    let settings = user.user_field("user_settings").map(to_string);
    let settings = settings.and_then(|settings| crate::shell::json_decode(&settings));
    let stored = match &settings {
        Some(Value::Array(settings)) => settings.get(&Key::from(SETTING)),
        _ => None,
    };
    let value = stored.or_else(|| user.uc.get(&Key::from(SETTING)));
    value.is_some_and(Value::to_bool)
}
