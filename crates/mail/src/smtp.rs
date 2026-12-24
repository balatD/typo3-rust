//! `Transport\Smtp\SmtpTransport`, `EsmtpTransport` and their authenticators. A connection sends one
//! mail, so the thresholds to restart and ping it have no effect.

use std::time::{Duration, Instant};

use typo3_authentication::php::{base64_decode, base64_encode, to_int};
use typo3_fluid::Exception;
use typo3_fluid_typo3::php::php_empty;
use typo3_php::string::replace_all;

use crate::message::Message;
use crate::stream::{Connection, MAX_REPLY, TlsOptions, pipe, transport_error};
use crate::{Address, Result};

/// Upstream waits 60 seconds for each reply, but here one request blocks all others.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
pub(crate) const DELIVERY_TIMEOUT: Duration = Duration::from_secs(30);
/// For the farewell, when the mail is already delivered or refused.
const QUIT_TIMEOUT: Duration = Duration::from_secs(2);

/// `EsmtpTransport`.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Smtp {
    pub host: String,
    pub port: u16,
    pub tls: bool,
    pub auto_tls: bool,
    pub require_tls: bool,
    pub tls_options: TlsOptions,
    pub username: String,
    pub password: String,
    pub domain: String,
    pub timeout: Duration,
}

/// Without the password.
impl std::fmt::Debug for Smtp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self {
            host, port, tls, ..
        } = self;
        write!(f, "{host}:{port}, tls: {tls}")
    }
}

const DEFAULT_DOMAIN: &str = "[127.0.0.1]";

pub(crate) fn mailer_error(message: impl Into<String>) -> Exception {
    let class = "Symfony\\Component\\Mailer\\Exception\\InvalidArgumentException";
    Exception::new(class, message, 0)
}

impl Smtp {
    /// `new EsmtpTransport()`; `tls` is null when the port decides.
    pub fn new(host: &str, port: u16, tls: Option<bool>) -> Self {
        let tls = tls.unwrap_or(port == 465 || (port == 0 && host != "localhost"));
        let port = match port {
            0 if tls => 465,
            0 => 25,
            port => port,
        };
        Self {
            host: host.to_owned(),
            port,
            tls,
            auto_tls: true,
            require_tls: false,
            tls_options: TlsOptions::default(),
            username: String::new(),
            password: String::new(),
            domain: DEFAULT_DOMAIN.to_owned(),
            timeout: DELIVERY_TIMEOUT,
        }
    }

    /// `setLocalDomain()`.
    pub fn set_domain(&mut self, domain: &str) -> Result<()> {
        if domain.bytes().any(|c| c.is_ascii_control()) {
            return Err(mailer_error(
                "The local domain name must not contain control characters.",
            ));
        }
        self.domain = if domain.parse::<std::net::Ipv4Addr>().is_ok() {
            format!("[{domain}]")
        } else if domain.parse::<std::net::Ipv6Addr>().is_ok() {
            format!("[IPv6:{domain}]")
        } else {
            domain.to_owned()
        };
        Ok(())
    }

    pub fn send(&self, message: &Message) -> Result<()> {
        let deadline = Instant::now() + self.timeout;
        let tls = self.tls.then_some(&self.tls_options);
        let connect_timeout = CONNECT_TIMEOUT.min(self.timeout);
        let connection = Connection::open(&self.host, self.port, tls, connect_timeout, deadline)?;
        let mut session = Session {
            connection,
            smtp_utf8: false,
        };
        session.expect_reply(&[220])?;
        self.greet(&mut session)?;
        session.deliver(message)
    }

    /// `doEhloCommand()`.
    fn greet(&self, session: &mut Session) -> Result<()> {
        let hello = format!("EHLO {}\r\n", self.domain);
        let tls_missing =
            || transport_error("TLS required but neither TLS or STARTTLS are in use.", 0);
        let reply = match session.command(&hello, &[250]) {
            Ok(reply) => reply,
            Err(_) if self.require_tls && !session.connection.is_tls() => {
                return Err(tls_missing());
            }
            Err(error) => {
                let hello = format!("HELO {}\r\n", self.domain);
                return match session.command(&hello, &[250]) {
                    Ok(_) => Ok(()),
                    Err(failure) if failure.code == 0 => Err(error),
                    Err(failure) => Err(failure),
                };
            }
        };
        let mut capabilities = capabilities(&reply);
        let has = |capabilities: &[(String, Vec<String>)], name: &str| {
            capabilities.iter().any(|(other, _)| other == name)
        };
        if self.auto_tls && !session.connection.is_tls() && has(&capabilities, "STARTTLS") {
            session.command("STARTTLS\r\n", &[220])?;
            if session.connection.has_pending_data() {
                return Err(transport_error(
                    "Unable to connect with STARTTLS: the server sent unexpected data before the TLS handshake.",
                    0,
                ));
            }
            session
                .connection
                .start_tls(&self.host, &self.tls_options)?;
            capabilities = self::capabilities(&session.command(&hello, &[250])?);
        }
        if self.require_tls && !session.connection.is_tls() {
            return Err(tls_missing());
        }
        session.smtp_utf8 = has(&capabilities, "SMTPUTF8");
        // The last one counts, as in a PHP array.
        let auth = capabilities.iter().rev().find(|(name, _)| name == "AUTH");
        match auth {
            Some((_, modes)) if !php_empty(&self.username) => self.authenticate(session, modes),
            _ => Ok(()),
        }
    }

    /// `handleAuth()`.
    fn authenticate(&self, session: &mut Session, modes: &[String]) -> Result<()> {
        let modes: Vec<String> = modes.iter().map(|mode| mode.to_lowercase()).collect();
        let mut code = 0;
        let mut names = Vec::new();
        let mut errors = String::new();
        for name in ["CRAM-MD5", "LOGIN", "PLAIN", "XOAUTH2"] {
            if !modes.contains(&name.to_lowercase()) {
                continue;
            }
            names.push(name);
            let error = match self.authenticate_with(session, name) {
                Ok(()) => return Ok(()),
                Err(error) if is_unexpected(&error) => error,
                Err(error) => return Err(error),
            };
            code = error.code;
            // May be the end of the connection, which the next command sees.
            let _ = session.command("RSET\r\n", &[250]);
            errors += &format!(" Authenticator \"{name}\" returned \"{}\".", error.message);
        }
        let list = |names: &[String]| names.join("\", \"");
        if names.is_empty() {
            let message = format!(
                "Failed to find an authenticator supported by the SMTP server, which currently supports: \"{}\".",
                list(&modes)
            );
            return Err(transport_error(message, 504));
        }
        let names: Vec<String> = names.into_iter().map(str::to_owned).collect();
        let message = format!(
            "Failed to authenticate on SMTP server with username \"{}\" using the following authenticators: \"{}\".{errors}",
            self.username,
            list(&names)
        );
        let code = if code == 0 { 535 } else { code };
        Err(transport_error(message, code))
    }

    /// `authenticate()` of the authenticators.
    fn authenticate_with(&self, session: &mut Session, name: &str) -> Result<()> {
        let Self {
            username, password, ..
        } = self;
        let encode = |text: &str| base64_encode(text.as_bytes());
        let answer = match name {
            "CRAM-MD5" => {
                let challenge = session.command("AUTH CRAM-MD5\r\n", &[334])?;
                let challenge = String::from_utf8_lossy(&challenge).into_owned();
                let challenge = base64_decode(challenge.get(4..).unwrap_or_default());
                if php_empty(password) {
                    return Err(mailer_error("A non-empty secret is required."));
                }
                encode(&format!("{username} {}", hmac_md5(password, &challenge)))
            }
            "LOGIN" => {
                session.command("AUTH LOGIN\r\n", &[334])?;
                session.command(&format!("{}\r\n", encode(username)), &[334])?;
                encode(password)
            }
            "PLAIN" => {
                let credentials = format!("{username}\0{username}\0{password}");
                format!("AUTH PLAIN {}", encode(&credentials))
            }
            _ => {
                let credentials = format!("user={username}\x01auth=Bearer {password}\x01\x01");
                format!("AUTH XOAUTH2 {}", encode(&credentials))
            }
        };
        let result = session.command(&format!("{answer}\r\n"), &[235]);
        result.map(|_| ()).map_err(|mut error| {
            // A server that repeats what it got must not reveal the password in the message.
            let secret = answer.rsplit(' ').next().unwrap_or_default();
            if error.message.contains(secret) || error.message.contains(password.as_str()) {
                error.message = format!("The server answered with code {}.", error.code);
            }
            error
        })
    }
}

fn hmac_md5(key: &str, data: &[u8]) -> String {
    use hmac::{Hmac, Mac};
    let mut mac = Hmac::<md5::Md5>::new_from_slice(key.as_bytes()).expect("any key length");
    mac.update(data);
    let digest = mac.finalize().into_bytes();
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// `parseCapabilities()`: names with their parameters.
fn capabilities(reply: &[u8]) -> Vec<(String, Vec<String>)> {
    let reply = String::from_utf8_lossy(reply);
    let lines = reply.trim().split("\r\n").skip(1);
    let capability = |line: &str| {
        let (code, rest) = (line.get(..3)?, line.get(3..)?);
        let rest = rest.strip_prefix([' ', '-'])?;
        if !code.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        let end = rest
            .find(|c: char| !c.is_ascii_alphanumeric() && c != '-')
            .unwrap_or(rest.len());
        let (name, value) = rest.split_at(end);
        if name.is_empty() || !(value.is_empty() || value.starts_with([' ', '='])) {
            return None;
        }
        let value = value.trim_start_matches([' ', '=']).to_ascii_uppercase();
        let parameters = if php_empty(&value) {
            Vec::new()
        } else {
            value.split(' ').map(str::to_owned).collect()
        };
        Some((name.to_ascii_uppercase(), parameters))
    };
    lines.filter_map(capability).collect()
}

fn is_unexpected(error: &Exception) -> bool {
    error.class == UNEXPECTED_RESPONSE
}

const UNEXPECTED_RESPONSE: &str =
    "Symfony\\Component\\Mailer\\Exception\\UnexpectedResponseException";

/// `SmtpTransport` after the connection is open.
struct Session {
    connection: Connection,
    smtp_utf8: bool,
}

impl Session {
    /// `executeCommand()`.
    fn command(&mut self, command: &str, codes: &[i64]) -> Result<Vec<u8>> {
        self.connection.write(command.as_bytes())?;
        self.expect_reply(codes)
    }

    /// `getFullResponse()` and `assertResponseCode()`.
    fn expect_reply(&mut self, codes: &[i64]) -> Result<Vec<u8>> {
        let mut reply = Vec::new();
        loop {
            let line = self.connection.read_line()?;
            reply.extend(&line);
            if line.get(3).is_none_or(|c| *c == b' ') {
                break;
            }
            if reply.len() > MAX_REPLY {
                return Err(transport_error("The reply of the server is too long.", 0));
            }
        }
        let text = String::from_utf8_lossy(&reply);
        let start: String = text.trim_start().chars().take(3).collect();
        let code = to_int(&start.into());
        if codes.contains(&code) {
            return Ok(reply);
        }
        let got = if code == 0 {
            "empty code".to_owned()
        } else {
            format!("code \"{code}\"")
        };
        let with = if reply.is_empty() {
            String::new()
        } else {
            format!(", with message \"{}\"", text.trim())
        };
        let codes: Vec<String> = codes.iter().map(i64::to_string).collect();
        let message = format!(
            "Expected response code \"{}\" but got {got}{with}.",
            codes.join("/")
        );
        Err(Exception::new(UNEXPECTED_RESPONSE, message, code))
    }

    /// `doSend()` and what `send()` and the destructor do afterwards.
    fn deliver(mut self, message: &Message) -> Result<()> {
        let result = self.transfer(message);
        self.connection.hurry(QUIT_TIMEOUT);
        if let Err(error) = &result
            && is_unexpected(error)
            && error.code != 421
        {
            let _ = self.command("RSET\r\n", &[250]);
        }
        let _ = self.command("QUIT\r\n", &[221]);
        self.connection.close();
        result
    }

    fn transfer(&mut self, message: &Message) -> Result<()> {
        let sender = message.sender()?;
        let unicode = message.recipients.iter().any(has_unicode_local_part);
        if unicode && !self.smtp_utf8 {
            return Err(mailer_error(
                "Invalid addresses: non-ASCII characters not supported in local-part of email.",
            ));
        }
        let extension = if unicode { " SMTPUTF8" } else { "" };
        let sender = format!("MAIL FROM:<{}>{extension}\r\n", sender.address());
        self.command(&sender, &[250])?;
        for recipient in &message.recipients {
            let recipient = format!("RCPT TO:<{}>\r\n", recipient.address());
            self.command(&recipient, &[250, 251, 252])?;
        }
        self.command("DATA\r\n", &[354])?;
        let content = replace_all(&message.content, b"\r\n.", b"\r\n..");
        self.connection.write(&content)?;
        self.command("\r\n.\r\n", &[250])?;
        Ok(())
    }
}

fn has_unicode_local_part(address: &Address) -> bool {
    let address = address.address();
    let local = address.rsplit_once('@').map_or(address, |(local, _)| local);
    !local.is_ascii()
}

impl Message {
    /// `Envelope::getSender()`.
    pub(crate) fn sender(&self) -> Result<&Address> {
        if has_unicode_local_part(&self.sender) {
            let message = format!(
                "Invalid sender \"{}\": non-ASCII characters not supported in local-part of email.",
                self.sender.address()
            );
            return Err(mailer_error(message));
        }
        Ok(&self.sender)
    }
}

/// `SendmailTransport`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Sendmail {
    pub command: String,
}

/// `escapeshellarg()`.
fn shell_argument(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

impl Sendmail {
    pub fn new(command: &str) -> Result<Self> {
        if !command.contains(" -bs") && !command.contains(" -t") {
            let message = format!(
                "Unsupported sendmail command flags \"{command}\"; must be one of \"-bs\" or \"-t\" but can include additional flags."
            );
            return Err(Exception::new("InvalidArgumentException", message, 0));
        }
        Ok(Self {
            command: command.to_owned(),
        })
    }

    pub fn send(&self, message: &Message) -> Result<()> {
        let deadline = Instant::now() + DELIVERY_TIMEOUT;
        if self.command.contains(" -bs") {
            let connection = Connection::start(&self.command, deadline)?;
            let mut session = Session {
                connection,
                smtp_utf8: false,
            };
            session.expect_reply(&[220])?;
            session.command(&format!("HELO {DEFAULT_DOMAIN}\r\n"), &[250])?;
            return session.deliver(message);
        }
        let mut command = self.command.replace(" -t", "");
        if !command.contains(" -f") {
            command += &format!(" -f{}", shell_argument(message.sender()?.address()));
        }
        let mut content = replace_all(&message.content, b"\r\n", b"\n");
        if !command.contains(" -i") && !command.contains(" -oi") {
            content = replace_all(&content, b"\n.", b"\n..");
        }
        command += " --";
        for recipient in &message.recipients {
            command += &format!(" {}", shell_argument(recipient.address()));
        }
        pipe(&command, &content, deadline)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::net::TcpListener;

    use super::*;

    fn message() -> Message {
        let address = Address::new("a@example.com", "").unwrap();
        Message {
            sender: address.clone(),
            recipients: vec![address],
            content: b"Subject: x\r\n\r\nx".to_vec(),
        }
    }

    /// A server that hangs, or sends a byte from time to time, gets no more than the time limit.
    #[test]
    fn servers_that_hang_do_not_block() {
        for (tls, greeting) in [
            (false, ""),
            (true, ""),
            (false, "220-"),
            (false, "220 x\r\n"),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let server = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let _ = stream.write_all(greeting.as_bytes());
                while greeting == "220-" && stream.write_all(b"x").is_ok() {
                    std::thread::sleep(Duration::from_millis(20));
                }
                std::io::copy(&mut stream, &mut std::io::sink())
            });
            let mut smtp = Smtp::new("127.0.0.1", port, Some(tls));
            smtp.timeout = Duration::from_millis(300);
            let start = Instant::now();
            let error = smtp.send(&message()).unwrap_err();
            assert!(start.elapsed() < Duration::from_secs(5));
            if !tls {
                let expected = format!("Connection to \"127.0.0.1:{port}\" timed out.");
                assert_eq!(error.message, expected);
            }
            let _ = server.join().unwrap();
        }
    }

    #[test]
    fn processes_that_hang_are_ended() {
        for command in ["sleep 60; # -bs", "sleep 60; # -t"] {
            let start = Instant::now();
            let deadline = start + Duration::from_millis(300);
            let result = if command.contains("-bs") {
                Connection::start(command, deadline)
                    .and_then(|mut process| process.read_line().map(|_| ()))
            } else {
                pipe(command, b"x", deadline)
            };
            assert!(result.is_err());
            assert!(start.elapsed() < Duration::from_secs(5));
        }
    }

    #[test]
    fn replies_without_end_are_refused() {
        let start = Instant::now();
        let deadline = start + Duration::from_secs(20);
        let mut process = Connection::start("yes x | tr -d '\\n'", deadline).unwrap();
        let error = process.read_line().unwrap_err();
        assert!(error.message.ends_with("is too long."), "{}", error.message);
        assert!(start.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn mails_get_thirty_seconds() {
        assert_eq!(Smtp::new("host", 25, None).timeout, Duration::from_secs(30));
    }
}
