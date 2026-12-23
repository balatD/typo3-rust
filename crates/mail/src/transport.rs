//! `Mail\Mailer` with `TransportFactory`, `MboxTransport` and symfony's `NullTransport`.

use std::io::Write;
use std::path::PathBuf;

use typo3_core::Environment;
use typo3_core::path::{DEFAULT_FILE_DENY_PATTERN, FileNameValidator};
use typo3_fluid::Exception;
use typo3_fluid_typo3::php::{php_empty, value_to_string};
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Value};

use crate::{Address, Email, FluidEmail, Result};

enum Transport {
    Mbox {
        name: String,
        file: PathBuf,
        /// `SYS.fileCreateMask`.
        mode: Option<u32>,
    },
    Null,
    Unported(String),
}

pub struct Mailer {
    transport: Transport,
    settings: Array,
}

fn setting(settings: &Array, name: &str) -> Result<String> {
    settings
        .get(&name.into())
        .map_or(Ok(String::new()), value_to_string)
}

impl Mailer {
    /// `new Mailer()`; `variables` is `TYPO3_CONF_VARS`.
    pub fn new(variables: &Array, environment: &Environment) -> Result<Self> {
        let Some(Value::Array(settings)) = variables.at(&["MAIL"]) else {
            return Err(typo3_fluid_typo3::unsupported(
                "mails without the section MAIL of TYPO3_CONF_VARS in the snapshot",
            ));
        };
        let refused = |message: &str| {
            let class = "TYPO3\\CMS\\Core\\Exception";
            Err(Exception::new(class, message, 1291068569))
        };
        let spool = setting(settings, "transport_spool_type")?;
        let transport = match setting(settings, "transport")?.as_str() {
            "" => return refused("Key \"transport\" must be set in the mail settings"),
            "spool" => return refused("Mail transport can not be set to \"spool\""),
            _ if !php_empty(&spool) => Transport::Unported(format!("spool \"{spool}\"")),
            "null" | "Symfony\\Component\\Mailer\\Transport\\NullTransport" => Transport::Null,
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
                let validator =
                    FileNameValidator::new(pattern.unwrap_or(DEFAULT_FILE_DENY_PATTERN));
                if !validator.is_valid(&name) {
                    return refused(
                        "$GLOBALS['TYPO3_CONF_VARS']['MAIL']['transport_mbox_file'] failed against deny-pattern",
                    );
                }
                let file = environment.real_path(&name);
                let mask = variables.at(&["SYS", "fileCreateMask"]);
                let mode = mask.and_then(|mask| u32::from_str_radix(mask.as_str()?, 8).ok());
                Transport::Mbox { name, file, mode }
            }
            other => Transport::Unported(format!("transport \"{other}\"")),
        };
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

    /// The headers `send()` adds before it dispatches `BeforeMailerSentMessageEvent`.
    pub fn enrich(&self, email: &mut Email) -> Result<()> {
        let valid = |address: &str| typo3_html::utility::valid_email(address.as_bytes());
        if email.addresses("From").is_empty() {
            let address = setting(&self.settings, "defaultMailFromAddress")?;
            if !valid(&address) {
                return Err(typo3_fluid_typo3::unsupported(
                    "a mail sender from the name of the host",
                ));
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
        let message = email.email.to_message(now)?;
        let Transport::Mbox { name, file, mode } = &self.transport else {
            return Ok(());
        };
        let mut options = std::fs::OpenOptions::new();
        let written = options
            .append(true)
            .create(true)
            .open(file)
            .and_then(|mut file| file.write_all(&message));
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
