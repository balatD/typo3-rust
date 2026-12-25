//! `Mail\Mailer` with `TransportFactory`, `MboxTransport` and the transports of symfony/mailer.

use std::io::Write;
use std::path::PathBuf;

use typo3_core::path::{DEFAULT_FILE_DENY_PATTERN, FileNameValidator};
use typo3_core::{Environment, EventError, Events};
use typo3_fluid::Exception;
use typo3_fluid_typo3::php::{php_empty, php_trim, to_int, value_to_string};
use typo3_php::array::ArrayPath;
use typo3_php::url::{parse_str, parse_url, rawurldecode};
use typo3_php::{Array, Value};

use crate::event::{AfterMailerSentMessageEvent, BeforeMailerSentMessageEvent};
use crate::smtp::{Sendmail, Smtp, mailer_error};
use crate::stream::{TlsOptions, transport_error};
use crate::{Address, Email, FluidEmail, Result};

#[derive(Debug)]
enum Transport {
    Mbox {
        name: String,
        file: PathBuf,
        /// `SYS.fileCreateMask`.
        mode: Option<u32>,
    },
    Null,
    Smtp(Box<Smtp>),
    Sendmail(Sendmail),
    Unported(String),
}

/// Its debug output names the server, but no user and password.
pub struct Mailer {
    transport: Transport,
    settings: Array,
}

impl std::fmt::Debug for Mailer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.transport.fmt(f)
    }
}

fn setting(settings: &Array, name: &str) -> Result<String> {
    settings
        .get(&name.into())
        .map_or(Ok(String::new()), value_to_string)
}

/// `TransportFactory::get()`.
fn create(settings: &Array, variables: &Array, environment: &Environment) -> Result<Transport> {
    let refused = |message: &str| Err(Exception::new("TYPO3\\CMS\\Core\\Exception", message, 0));
    let configured = settings
        .get(&"transport".into())
        .filter(|value| !matches!(value, Value::Null));
    let Some(transport) = configured else {
        return refused("Key \"transport\" must be set in the mail settings");
    };
    let transport = value_to_string(transport)?;
    if transport == "spool" {
        return refused("Mail transport can not be set to \"spool\"");
    }
    let spool = setting(settings, "transport_spool_type")?;
    if !php_empty(&spool) {
        return Ok(Transport::Unported(format!("spool \"{spool}\"")));
    }
    let dsn = setting(settings, "dsn")?;
    match transport.as_str() {
        "smtp" => Ok(Transport::Smtp(Box::new(smtp(settings)?))),
        "sendmail" => {
            let command = setting(settings, "transport_sendmail_command")?;
            let command = if php_empty(&command) {
                "/usr/sbin/sendmail -bs"
            } else {
                &command
            };
            Ok(Transport::Sendmail(Sendmail::new(command)?))
        }
        "mbox" => {
            let name = setting(settings, "transport_mbox_file")?;
            if name.is_empty() {
                return refused(
                    "$GLOBALS['TYPO3_CONF_VARS']['MAIL']['transport_mbox_file'] needs to be set when transport is set to \"mbox\".",
                );
            }
            let pattern = variables
                .at(&["BE", "fileDenyPattern"])
                .and_then(Value::as_str);
            let validator = FileNameValidator::new(pattern.unwrap_or(DEFAULT_FILE_DENY_PATTERN));
            if !validator.is_valid(&name) {
                return refused(
                    "$GLOBALS['TYPO3_CONF_VARS']['MAIL']['transport_mbox_file'] failed against deny-pattern",
                );
            }
            let file = environment.real_path(&name);
            let mask = variables.at(&["SYS", "fileCreateMask"]);
            let mode = mask.and_then(|mask| u32::from_str_radix(mask.as_str()?, 8).ok());
            Ok(Transport::Mbox { name, file, mode })
        }
        "null" | "Symfony\\Component\\Mailer\\Transport\\NullTransport" => Ok(Transport::Null),
        _ if !php_empty(&dsn) && !php_empty(&transport) => from_dsn(&dsn),
        // `switch` compares loosely: '' is equal to a dsn that is not set.
        "dsn" | "" | "0" => refused(
            "$GLOBALS['TYPO3_CONF_VARS']['MAIL']['dsn'] needs to be set when transport is set to \"dsn\".",
        ),
        other => Ok(Transport::Unported(format!("transport \"{other}\""))),
    }
}

fn smtp(settings: &Array) -> Result<Smtp> {
    let server = setting(settings, "transport_smtp_server")?;
    let (host, port) = if server.find(':').is_some_and(|position| position > 0) {
        let mut parts = server.split(':').map(php_trim).filter(|p| !p.is_empty());
        (parts.next().unwrap_or_default(), parts.next())
    } else {
        (server.as_str(), None)
    };
    if host.is_empty() {
        return Err(Exception::new(
            "TYPO3\\CMS\\Core\\Exception",
            "$GLOBALS['TYPO3_CONF_VARS']['MAIL']['transport_smtp_server'] needs to be set when transport is set to \"smtp\".",
            1291068606,
        ));
    }
    let port = port.map_or(25, |port| to_int(&port.into()));
    let port = u16::try_from(port).map_err(|_| {
        transport_error(format!("The port {port} of the mail server is invalid."), 0)
    })?;
    let encrypt = settings.get(&"transport_smtp_encrypt".into());
    let encrypt = encrypt.is_some_and(Value::to_bool).then_some(true);
    let mut smtp = Smtp::new(host, port, encrypt);
    match settings.get(&"transport_smtp_stream_options".into()) {
        None => {}
        Some(options) if !options.to_bool() => {}
        Some(options) => smtp.tls_options = stream_options(options)?,
    }
    smtp.username = setting(settings, "transport_smtp_username")?;
    smtp.password = setting(settings, "transport_smtp_password")?;
    let domain = setting(settings, "transport_smtp_domain")?;
    if !domain.is_empty() {
        smtp.set_domain(&domain)?;
    }
    Ok(smtp)
}

/// `transport_smtp_stream_options`: what PHP's stream context has for `ssl`.
fn stream_options(options: &Value) -> Result<TlsOptions> {
    let unknown = |name: &str| {
        let what = format!("the option \"{name}\" of transport_smtp_stream_options");
        Err(typo3_fluid_typo3::unsupported(what))
    };
    let Value::Array(options) = options else {
        return unknown("");
    };
    let mut result = TlsOptions::default();
    let mut self_signed = false;
    for (wrapper, options) in options.iter() {
        let wrapper = value_to_string(&wrapper.to_value())?;
        let (true, Value::Array(options)) = (wrapper == "ssl", options) else {
            return unknown(&wrapper);
        };
        for (name, value) in options.iter() {
            let name = value_to_string(&name.to_value())?;
            match name.as_str() {
                "verify_peer" => result.verify_peer = value.to_bool(),
                "verify_peer_name" => result.verify_peer_name = value.to_bool(),
                "allow_self_signed" => self_signed = value.to_bool(),
                "peer_name" => result.peer_name = Some(value_to_string(value)?),
                "cafile" => result.authorities = Some(value_to_string(value)?),
                _ => return unknown(&format!("ssl.{name}")),
            }
        }
    }
    if self_signed && result.verify_peer {
        return unknown("ssl.allow_self_signed");
    }
    Ok(result)
}

/// `Transport::fromDsn()` with the factories of symfony/mailer itself. The errors never have the
/// dsn, because it has the password.
fn from_dsn(dsn: &str) -> Result<Transport> {
    for keyword in ["failover", "roundrobin"] {
        if dsn.starts_with(&format!("{keyword}(")) {
            let name = format!("transport \"dsn\" with \"{keyword}\"");
            return Ok(Transport::Unported(name));
        }
    }
    let word = dsn
        .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .unwrap_or(dsn.len());
    if word > 0 && dsn[word..].starts_with('(') {
        let word = &dsn[..word];
        return Err(mailer_error(format!(
            "The \"{word}\" keyword is not valid (valid ones are \"failover\", \"roundrobin\"), "
        )));
    }
    let end = dsn.find([' ', ')']).unwrap_or(dsn.len());
    let transport = from_single_dsn(if end == 0 { dsn } else { &dsn[..end] })?;
    if end != 0 && end != dsn.len() {
        return Err(mailer_error("The mailer DSN has some garbage at the end."));
    }
    Ok(transport)
}

fn from_single_dsn(dsn: &str) -> Result<Transport> {
    let Some(parts) = parse_url(dsn.as_bytes()) else {
        return Err(mailer_error("The mailer DSN is invalid."));
    };
    let text = |part: &Option<Vec<u8>>| {
        part.as_ref()
            .map(|part| String::from_utf8_lossy(part).into_owned())
    };
    let Some(scheme) = text(&parts.scheme) else {
        return Err(mailer_error("The mailer DSN must contain a scheme."));
    };
    let Some(host) = text(&parts.host) else {
        return Err(mailer_error(
            "The mailer DSN must contain a host (use \"default\" by default).",
        ));
    };
    let decoded = |part: &Option<Vec<u8>>| {
        let part = rawurldecode(part.as_deref().unwrap_or_default());
        String::from_utf8_lossy(&part).into_owned()
    };
    let options = parse_str(parts.query.as_deref().unwrap_or_default());
    let option = |name: &str| -> Result<Option<String>> {
        options.get(&name.into()).map(value_to_string).transpose()
    };
    match scheme.as_str() {
        "null" => return Ok(Transport::Null),
        "sendmail" | "sendmail+smtp" => {
            let command = option("command")?;
            let command = command.as_deref().unwrap_or("/usr/sbin/sendmail -bs");
            return Ok(Transport::Sendmail(Sendmail::new(command)?));
        }
        "smtp" | "smtps" => {}
        _ => {
            let name = format!("transport \"dsn\" with the scheme \"{scheme}\"");
            return Ok(Transport::Unported(name));
        }
    }
    let is_true = |value: &str| {
        let value = php_trim(value).to_ascii_lowercase();
        matches!(value.as_str(), "1" | "true" | "on" | "yes")
    };
    // An empty value keeps the default.
    let unless_disabled =
        |value: Option<String>| value.is_none_or(|value| value.is_empty() || is_true(&value));
    for name in ["source_ip", "peer_fingerprint"] {
        if option(name)?.is_some_and(|value| !value.is_empty()) {
            let what = format!("the option \"{name}\" of a mail dsn");
            return Err(typo3_fluid_typo3::unsupported(what));
        }
    }
    let auto_tls = unless_disabled(option("auto_tls")?);
    let tls = match scheme.as_str() {
        "smtps" => Some(true),
        _ if auto_tls => None,
        _ => Some(false),
    };
    let mut smtp = Smtp::new(&host, parts.port.unwrap_or(0), tls);
    smtp.auto_tls = auto_tls;
    smtp.require_tls = option("require_tls")?.is_some_and(|value| is_true(&value));
    if !unless_disabled(option("verify_peer")?) {
        smtp.tls_options.verify_peer = false;
        smtp.tls_options.verify_peer_name = false;
    }
    smtp.username = decoded(&parts.user);
    smtp.password = Some(decoded(&parts.pass))
        .filter(|password| !php_empty(password))
        .unwrap_or_default();
    if let Some(domain) = option("local_domain")? {
        smtp.set_domain(&domain)?;
    }
    Ok(Transport::Smtp(Box::new(smtp)))
}

impl Mailer {
    /// `new Mailer()`; `variables` is `TYPO3_CONF_VARS`.
    pub fn new(variables: &Array, environment: &Environment) -> Result<Self> {
        let Some(Value::Array(settings)) = variables.at(&["MAIL"]) else {
            return Err(typo3_fluid_typo3::unsupported(
                "mails without the section MAIL of TYPO3_CONF_VARS in the snapshot",
            ));
        };
        let transport = create(settings, variables, environment).map_err(|error| {
            if typo3_fluid_typo3::is_unsupported(&error) {
                return error;
            }
            Exception::new("TYPO3\\CMS\\Core\\Exception", error.message, 1291068569)
        })?;
        Ok(Self {
            transport,
            settings: settings.clone(),
        })
    }

    /// `Unsupported` for transports that are not ported. To be asked before anything depends on
    /// whether there is a mail to send.
    pub fn ensure_supported(&self) -> Result<()> {
        match &self.transport {
            Transport::Unported(name) => {
                Err(typo3_fluid_typo3::unsupported(format!("the mail {name}")))
            }
            _ => Ok(()),
        }
    }

    /// `send()` with its events. An error of a listener is that of the mail.
    pub fn dispatch_and_send(
        &self,
        mut message: FluidEmail,
        now: i64,
        events: &Events,
    ) -> Result<()> {
        self.enrich(&mut message.email)?;
        let event = events.dispatch(|| BeforeMailerSentMessageEvent {
            message: message.clone(),
        });
        let event = event.map_err(listener_error)?;
        let mut message = event.map_or(message, |event| event.message);
        self.send(&mut message, now)?;
        let event = events.dispatch(|| AfterMailerSentMessageEvent { message });
        event.map_err(listener_error)?;
        Ok(())
    }

    /// The headers `send()` adds before it dispatches `BeforeMailerSentMessageEvent`.
    pub fn enrich(&self, email: &mut Email) -> Result<()> {
        let valid = |address: &str| typo3_html::utility::valid_email(address.as_bytes());
        if email.addresses("From").is_empty() {
            let mut address = setting(&self.settings, "defaultMailFromAddress")?;
            if !valid(&address) {
                address = format!("no-reply@{}", host_name());
                if !valid(&address) {
                    address = "no-reply@example.com".to_owned();
                }
            }
            let name = setting(&self.settings, "defaultMailFromName")?;
            email.set_addresses("From", vec![Address::new(&address, &name)?]);
        }
        let reply_to = setting(&self.settings, "defaultMailReplyToAddress")?;
        if email.addresses("Reply-To").is_empty() && valid(&reply_to) {
            let name = setting(&self.settings, "defaultMailReplyToName")?;
            email.set_addresses("Reply-To", vec![Address::new(&reply_to, &name)?]);
        }
        if !email.has_header("X-Mailer") {
            email.set_text_header("X-Mailer", "TYPO3");
        }
        Ok(())
    }

    /// Renders the mail and hands it over to the transport.
    pub fn send(&self, email: &mut FluidEmail, now: i64) -> Result<()> {
        self.ensure_supported()?;
        email.render()?;
        self.send_message(&email.email, now)
    }

    /// Hands a mail over that has its text already. An SMTP server gets 30 seconds, because the
    /// server answers one request at a time.
    pub fn send_message(&self, email: &Email, now: i64) -> Result<()> {
        self.ensure_supported()?;
        let message = email.to_sent_message(now)?;
        let (name, file, mode) = match &self.transport {
            Transport::Mbox { name, file, mode } => (name, file, mode),
            Transport::Smtp(smtp) => return smtp.send(&message),
            Transport::Sendmail(sendmail) => return sendmail.send(&message),
            Transport::Null | Transport::Unported(_) => return Ok(()),
        };
        let mut options = std::fs::OpenOptions::new();
        let written = options
            .append(true)
            .create(true)
            .open(file)
            .and_then(|mut file| file.write_all(&message.content));
        written.map_err(|_| {
            let message = format!(
                "Could not write to file \"{name}\" when sending an email to debug transport"
            );
            Exception::new("RuntimeException", message, 1291064151)
        })?;
        #[cfg(unix)]
        if let Some(mode) = mode {
            use std::os::unix::fs::PermissionsExt;
            // As upstream, a failure does not matter.
            let _ = std::fs::set_permissions(file, std::fs::Permissions::from_mode(*mode));
        }
        Ok(())
    }
}

fn listener_error(error: EventError) -> Exception {
    match error.into_exception() {
        Ok((class, code, message)) => Exception::new(class, message, code),
        Err(what) => typo3_fluid_typo3::unsupported(what),
    }
}

/// `php_uname('n')`.
fn host_name() -> String {
    let output = std::process::Command::new("uname").arg("-n").output();
    output
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        .unwrap_or_default()
}
