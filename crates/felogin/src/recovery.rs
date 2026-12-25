//! `Controller\PasswordRecoveryController`, `Configuration\RecoveryConfiguration` and
//! `Service\RecoveryService`.

use std::rc::Rc;
use std::time::Duration;

use typo3_authentication::Database;
use typo3_authentication::event::EnrichPasswordValidationContextDataEvent;
use typo3_authentication::password_hashing::PasswordHashFactory;
use typo3_authentication::password_policy::{ContextData, PasswordPolicyValidator, PolicyMessage};
use typo3_authentication::php::{date, random_bytes, random_hex};
use typo3_authentication::security::HashAlgo;
use typo3_authentication::session::invalidate_all_sessions_by_user_id;
use typo3_extbase::error::{ErrorResult, Message};
use typo3_extbase::mvc::{
    ActionArguments, ActionContext, ActionTarget, Controller, Forward, Response,
};
use typo3_extbase::property::trusted_properties::hash_service;
use typo3_extbase::reflection::{ClassSchema, Method, Parameter, RateLimit, Type};
use typo3_extbase::{Error, Extbase, Result};
use typo3_fluid_typo3::php::{hsc, php_empty, php_trim, to_int, value_to_string};
use typo3_html::utility::valid_email;
use typo3_localization::LocaleArgument;
use typo3_mail::{Address, FluidEmail, TemplatePathOverrides};
use typo3_php::array::ArrayPath;
use typo3_php::compare::identical;
use typo3_php::{Array, Value};

use crate::event::{PasswordChangeEvent, SendRecoveryEmailEvent};
use crate::repository::UserRepository;
use crate::{class, int, storage_page_ids, text};

const CONTROLLER: &str = class!("Controller\\PasswordRecoveryController");

pub(crate) struct PasswordRecoveryController;

/// `RecoveryConfiguration`.
struct RecoveryConfiguration {
    sender: Address,
    reply_to: Option<Address>,
    template: String,
    /// When the link expires.
    expires: i64,
}

fn incomplete(message: &str, code: i64) -> Error {
    let class = class!("Configuration\\IncompleteConfigurationException");
    Error::new(class, code, message)
}

impl RecoveryConfiguration {
    fn new(extbase: &Extbase, settings: &Array) -> Result<Self> {
        let services = extbase.services();
        let variables = services.configuration_variables();
        let configured = |setting: &str, default: &str| -> Result<String> {
            let value = text(settings, &[setting])?;
            if php_empty(&value) {
                text(&variables, &["MAIL", default])
            } else {
                Ok(value)
            }
        };
        let address = configured("email_from", "defaultMailFromAddress")?;
        if php_empty(&address) {
            return Err(incomplete(
                "Either \"$GLOBALS['TYPO3_CONF_VARS']['MAIL']['defaultMailFromAddress']\" or extension key \"plugin.tx_felogin_login.settings.email_from\" cannot be empty!",
                1573825624,
            ));
        }
        let name = configured("email_fromName", "defaultMailFromName")?;
        if php_empty(&name) {
            return Err(incomplete(
                "Either \"$GLOBALS['TYPO3_CONF_VARS']['MAIL']['defaultMailFromName']\" or extension key \"plugin.tx_felogin_login.settings.email_fromName\" cannot be empty!",
                1573825625,
            ));
        }
        let sender = Address::new(&address, &name)?;
        let reply_to = text(&variables, &["MAIL", "defaultMailReplyToAddress"])?;
        let reply_to = if php_empty(&reply_to) {
            None
        } else {
            let name = text(&variables, &["MAIL", "defaultMailReplyToName"])?;
            Some(Address::new(
                &reply_to,
                if name == "0" { "" } else { &name },
            )?)
        };
        let template = text(settings, &["email", "templateName"])?;
        if php_empty(&template) {
            return Err(incomplete(
                "Key \"plugin.tx_felogin_login.settings.email.templateName\" cannot be empty! Ensure that TypoScript is properly included.",
                1584998393,
            ));
        }
        let hours = match int(settings, "forgotLinkHashValidTime") {
            0 => 12,
            hours => hours,
        };
        Ok(Self {
            sender,
            reply_to,
            template,
            expires: services.context().date.timestamp + 3600 * hours,
        })
    }

    /// `getForgotHash()`: what the link has, its end and a random part.
    fn create_hash(&self, context: &ActionContext) -> Result<String> {
        let random = hash_service(&context.extbase)?.hmac(
            &random_hex(16),
            class!("Configuration\\RecoveryConfiguration"),
            HashAlgo::Sha3_256,
        );
        Ok(format!("{}|{random}", self.expires))
    }
}

/// What the database has of the hash of a link.
fn signature(context: &ActionContext, hash: &str) -> Result<String> {
    Ok(hash_service(&context.extbase)?.hmac(hash, CONTROLLER, HashAlgo::Sha3_256))
}

/// `getTranslation()`.
fn translate(context: &ActionContext, key: &str) -> Result<String> {
    Ok(context.translate(key, "felogin", None)?.unwrap_or_default())
}

/// `RecoveryService::getReceiverName()`.
fn receiver_name(user: &Array) -> Result<String> {
    let mut name = text(user, &["first_name"])?;
    for field in ["middle_name", "last_name"] {
        let part = text(user, &[field])?;
        if !php_empty(&part) {
            name += &format!(" {part}");
        }
    }
    let username = text(user, &["username"])?;
    let name = php_trim(&name);
    Ok(if php_empty(name) {
        username
    } else {
        format!("{name} ({username})")
    })
}

/// `RecoveryService::prepareMail()`.
fn prepare_mail(
    context: &mut ActionContext,
    configuration: &RecoveryConfiguration,
    user: &Array,
    hash: &str,
) -> Result<FluidEmail> {
    let receiver = Address::new(&text(user, &["email"])?, &receiver_name(user)?)?;
    context.uri_builder.reset().create_absolute_uri = true;
    let url = context.uri_builder.uri_for(&ActionTarget {
        action: Some("showChangePassword"),
        controller: Some("PasswordRecovery"),
        extension: Some("felogin"),
        plugin: Some("Login"),
        arguments: [("hash", hash)].into_iter().collect(),
    })?;
    let format = match context.settings.at(&["dateFormat"]) {
        None | Some(Value::Null) => "Y-m-d H:i".to_owned(),
        Some(format) => value_to_string(format)?,
    };
    let paths = |name: &str| match context.settings.at(&["email", name]) {
        Some(Value::Array(paths)) => paths.clone(),
        _ => Array::new(),
    };
    let mut mail = context.extbase.create_email(&TemplatePathOverrides {
        templates: paths("templateRootPaths"),
        layouts: paths("layoutRootPaths"),
        partials: paths("partialRootPaths"),
    })?;
    mail.assign("receiverName", receiver.name())?;
    mail.assign("userData", user.clone())?;
    mail.assign("url", url)?;
    mail.assign("validUntil", date(&format, configuration.expires))?;
    mail.template.clone_from(&configuration.template);
    mail.email
        .set_subject(&translate(context, "password_recovery_mail_header")?);
    mail.email
        .set_addresses("From", vec![configuration.sender.clone()]);
    mail.email.set_addresses("To", vec![receiver]);
    if let Some(reply_to) = &configuration.reply_to {
        mail.email.set_addresses("Reply-To", vec![reply_to.clone()]);
    }
    Ok(mail)
}

/// The result of an earlier action of the request, to add errors to.
fn mapping_results(context: &ActionContext) -> Rc<ErrorResult> {
    let results = context.request.original_request_mapping_results.clone();
    results.unwrap_or_else(ErrorResult::new)
}

fn forward(action: &str, arguments: Option<Array>, results: Rc<ErrorResult>) -> Response {
    Response::forward(Forward {
        controller_name: Some("PasswordRecovery".into()),
        extension_name: Some("felogin".into()),
        arguments,
        arguments_validation_result: Some(results),
        ..Forward::to(action)
    })
}

/// `validateHashArgument()`: the hash of a valid link, else the response instead of the form.
fn validate_hash(context: &mut ActionContext) -> Result<std::result::Result<String, Response>> {
    let hash = match context.request.argument("hash") {
        Some(Value::String(hash)) => String::from_utf8_lossy(hash).into_owned(),
        _ => String::new(),
    };
    // `validateHashFormat()`
    if hash.find('|') != Some(10) {
        let controller = Some("PasswordRecovery");
        let recovery = context.redirect("recovery", controller, Some("felogin"), &Array::new())?;
        return Ok(Err(recovery));
    }
    let expires = to_int(&php_trim(&hash[..10]).into());
    let now = context.extbase.services().context().date.timestamp;
    let users = UserRepository::new(&context.extbase);
    if now > expires
        || users
            .find_by_forgot_hash(&signature(context, &hash)?)?
            .is_none()
    {
        let results = mapping_results(context);
        let message = translate(context, "change_password_notvalid_message")?;
        results.add_error(Message::error(message, 1554994253));
        return Ok(Err(forward("recovery", None, results)));
    }
    Ok(Ok(hash))
}

/// `getPasswordPolicyValidator()`.
fn password_policy(context: &ActionContext) -> Result<PasswordPolicyValidator> {
    let variables = context.extbase.services().configuration_variables();
    let policy = match variables.at(&["FE", "passwordPolicy"]) {
        None | Some(Value::Null) => "default",
        Some(policy) => policy.as_str().unwrap_or_default(),
    };
    let policies = match variables.at(&["SYS", "passwordPolicies"]) {
        Some(Value::Array(policies)) => policies.clone(),
        _ => Array::new(),
    };
    Ok(PasswordPolicyValidator::new(
        &policies,
        "updateUserPassword",
        policy,
    )?)
}

/// The text of a requirement or violation in the language of the page.
fn policy_text(context: &ActionContext, message: &PolicyMessage) -> Result<String> {
    let services = context.extbase.services();
    let fluid = services.fluid();
    let locale = fluid
        .services()
        .locale_from_request(Some(&services.request()));
    let localization = &fluid.services().localization;
    let labels = localization.create_language_service(LocaleArgument::Locale(&locale));
    let label = labels.sl(&message.label)?;
    let Some(length) = message.minimum_length else {
        return Ok(label);
    };
    let text = typo3_php::format::sprintf(
        label.as_bytes(),
        &[length.into()],
        typo3_php::format::FormatArguments::Variadic,
        &mut typo3_php::Warnings(&mut Vec::new()),
    )?;
    Ok(String::from_utf8_lossy(&text).into_owned())
}

/// Calls `f` with `PasswordHashFactory`.
fn with_password_hashing<T>(
    context: &ActionContext,
    f: impl FnOnce(&PasswordHashFactory<'_>) -> Result<T>,
) -> Result<T> {
    let variables = context.extbase.services().configuration_variables();
    let available = variables.at(&["SYS", "availablePasswordHashAlgorithms"]);
    f(&PasswordHashFactory {
        available: available.unwrap_or(&Value::Null),
        frontend: variables.at(&["FE", "passwordHashing"]),
        backend: variables.at(&["BE", "passwordHashing"]),
    })
}

/// `$this->request->getArgument()`.
fn raw_argument(context: &ActionContext, name: &str) -> Result<Value> {
    context.request.argument(name).cloned().ok_or_else(|| {
        Error::new(
            "TYPO3\\CMS\\Extbase\\Mvc\\Exception\\NoSuchArgumentException",
            1176558158,
            format!("An argument \"{name}\" does not exist for this request."),
        )
    })
}

impl PasswordRecoveryController {
    fn recovery(&self, context: &mut ActionContext, identifier: &Value) -> Result<Response> {
        if !identifier.to_bool() {
            return context.html_response(None);
        }
        let extbase = context.extbase.clone();
        let configuration = RecoveryConfiguration::new(&extbase, &context.settings)?;
        // A refusal must not depend on whether the user exists.
        let mailer = extbase.mailer()?;
        mailer.ensure_supported()?;

        let users = UserRepository::new(&extbase);
        let pages = storage_page_ids(context)?;
        let user = users.find_by_username_or_email(&value_to_string(identifier)?, &pages)?;
        if let Some(user) = user {
            let email = text(&user, &["email"])?;
            if valid_email(email.as_bytes()) && consume_attempt(context, &email)? {
                let hash = configuration.create_hash(context)?;
                users.update_forgot_hash(int(&user, "uid"), &signature(context, &hash)?)?;
                let email = prepare_mail(context, &configuration, &user, &hash)?;
                let event = extbase.dispatch(|| SendRecoveryEmailEvent {
                    email: email.clone(),
                    user,
                })?;
                let email = event.map_or(email, |event| event.email);
                extbase.send_email(&mailer, email)?;
            }
        }
        // Hides how long the search and the mail took: 200 milliseconds to 3 seconds.
        let random = random_bytes(8)
            .into_iter()
            .fold(0, |random, byte| random << 8 | u64::from(byte));
        let delay = Duration::from_micros(200_000 + random % 2_800_001);
        extbase.services().delay_response(delay);

        let message = translate(context, "forgot_reset_message_emailSent")?;
        context.add_flash_message(&message, "", 0)?;
        context.redirect("login", Some("Login"), Some("felogin"), &Array::new())
    }

    fn show_change_password(
        &self,
        context: &mut ActionContext,
        arguments: &ActionArguments,
    ) -> Result<Response> {
        if let Err(response) = validate_hash(context)? {
            return Ok(response);
        }
        let mut requirements = Array::new();
        for requirement in password_policy(context)?.requirements()? {
            let text = policy_text(context, &requirement)?;
            requirements.insert(requirement.identifier, hsc(&text));
        }
        context.assign("hash", arguments.value("hash"))?;
        context.assign("passwordRequirements", requirements)?;
        context.html_response(None)
    }

    fn change_password(
        &self,
        context: &mut ActionContext,
        arguments: &ActionArguments,
    ) -> Result<Response> {
        let hash = match validate_hash(context)? {
            Ok(hash) => hash,
            Err(response) => return Ok(response),
        };
        let extbase = context.extbase.clone();
        let users = UserRepository::new(&extbase);
        let forgot_hash = signature(context, &hash)?;
        let results = mapping_results(context);
        let password = raw_argument(context, "newPass")?;
        let is_empty = !password.to_bool() || !raw_argument(context, "newPassRepeat")?.to_bool();
        if is_empty {
            let message = translate(context, "empty_password_and_password_repeat")?;
            results.add_error(Message::error(message, 1554971665));
        } else {
            self.validate_password(context, &forgot_hash, &password, &results)?;
        }
        if results.has_errors() {
            let arguments = [("hash", raw_argument(context, "hash")?)];
            let arguments = Some(arguments.into_iter().collect());
            return Ok(forward("showChangePassword", arguments, results));
        }

        let password = value_to_string(&arguments.value("newPass"))?;
        let password_hash = with_password_hashing(context, |factory| {
            let instance = factory.default_hash_instance("FE")?;
            Ok(instance.hashed_password(password.as_bytes())?)
        })?
        .unwrap_or_default();
        let user = find_user(&users, &forgot_hash)?;
        let uid = int(&user, "uid");
        extbase.dispatch(|| PasswordChangeEvent {
            user,
            password_hash: password_hash.clone(),
            raw_password: password,
            request: context.request.clone(),
        })?;
        users.update_password_and_invalidate_hash(&forgot_hash, &password_hash)?;
        let (connection, tca) = (extbase.services().connection(), extbase.services().tca());
        let database = Database {
            connection: &connection,
            tca: &tca,
        };
        invalidate_all_sessions_by_user_id(&database, "fe_sessions", uid)?;

        let message = translate(context, "change_password_done_message")?;
        context.add_flash_message(&message, "", 0)?;
        let arguments = [("redirectReferrer", "off")].into_iter().collect();
        context.redirect("login", Some("Login"), Some("felogin"), &arguments)
    }

    /// `validateNewPassword()`.
    fn validate_password(
        &self,
        context: &ActionContext,
        forgot_hash: &str,
        password: &Value,
        results: &ErrorResult,
    ) -> Result<()> {
        if !identical(password, &raw_argument(context, "newPassRepeat")?) {
            let message = translate(context, "password_must_match_repeated")?;
            results.add_error(Message::error(message, 1554912163));
        }
        let user = find_user(&UserRepository::new(&context.extbase), forgot_hash)?;
        let policy = password_policy(context)?;
        let mut data = Array::new();
        for (name, field) in [
            ("currentUsername", "username"),
            ("currentFirstname", "first_name"),
            ("currentLastname", "last_name"),
        ] {
            data.insert(name, text(&user, &[field])?);
        }
        let data = ContextData {
            login_mode: "FE".into(),
            current_password_hash: text(&user, &["password"])?,
            data,
        };
        let events = context.extbase.services().context().events;
        let event = events.dispatch(|| EnrichPasswordValidationContextDataEvent {
            context_data: data.clone(),
            user_data: user,
            initiating_class: CONTROLLER.into(),
        })?;
        let data = event.map_or(data, |event| event.context_data);
        let password = value_to_string(password)?;
        let violations = with_password_hashing(context, |factory| {
            Ok(policy.violations(password.as_bytes(), &data, factory)?)
        })?;
        for violation in violations {
            let message = policy_text(context, &violation)?;
            results.add_error(Message::error(message, 1667647475));
        }
        Ok(())
    }
}

/// The user of a hash that has been validated.
fn find_user(users: &UserRepository<'_>, forgot_hash: &str) -> Result<Array> {
    users
        .find_by_forgot_hash(forgot_hash)?
        .ok_or_else(|| Error::unsupported("a user that vanishes during the request"))
}

/// Whether the address may get one more mail (`!hasExceededMaximumAttemptsForReset()`).
fn consume_attempt(context: &ActionContext, email: &str) -> Result<bool> {
    // "feloginPasswordRecovery.rateLimiterFactory" in Services.yaml
    let limit = RateLimit {
        limit: 5,
        interval: "15 minutes".into(),
        policy: "sliding_window".into(),
        ..RateLimit::default()
    };
    context
        .extbase
        .services()
        .consume_rate_limit("felogin-password-recovery", Some(email), &limit)
}

impl Controller for PasswordRecoveryController {
    fn schema(&self) -> ClassSchema {
        let string = |name: &str| Parameter::new(name, Type::string());
        ClassSchema::controller(CONTROLLER)
            .method(Method::action("recoveryAction").parameter(
                Parameter::new("userIdentifier", Type::string().nullable()).default(Value::Null),
            ))
            .method(
                Method::action("showChangePasswordAction").parameter(string("hash").default("")),
            )
            .method(
                Method::action("changePasswordAction")
                    .parameter(string("newPass"))
                    .parameter(string("hash")),
            )
    }

    /// An incomplete configuration fails for every action.
    fn construct(&self, extbase: &Extbase, settings: &Array) -> Result<()> {
        extbase.mailer()?;
        RecoveryConfiguration::new(extbase, settings)?;
        Ok(())
    }

    fn call_action(
        &self,
        method: &str,
        context: &mut ActionContext,
        arguments: &ActionArguments,
    ) -> Result<Response> {
        match method {
            "recoveryAction" => self.recovery(context, &arguments.value("userIdentifier")),
            "showChangePasswordAction" => self.show_change_password(context, arguments),
            "changePasswordAction" => self.change_password(context, arguments),
            _ => context.unknown_action(method),
        }
    }
}
