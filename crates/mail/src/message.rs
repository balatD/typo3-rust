//! `Symfony\Component\Mime\Address` and `Email` with a text and an HTML part.

use typo3_authentication::php::{base64_encode, random_bytes, random_hex};
use typo3_fluid::Exception;
use typo3_php::datetime::{DateTime, TimeZone};

use crate::Result;
use crate::header::{encode_body, encode_words, fold, phrase};

/// `Address`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Address {
    address: String,
    name: String,
}

impl Address {
    pub fn new(address: &str, name: &str) -> Result<Self> {
        let trimmed = trim(address);
        let error = |class: &str, message: String| {
            Exception::new(
                format!("Symfony\\Component\\Mime\\Exception\\{class}"),
                message,
                0,
            )
        };
        if trimmed.chars().any(|c| c.is_ascii_control()) {
            let message = "Email address contains control characters.";
            return Err(error("InvalidArgumentException", message.into()));
        }
        if !typo3_html::utility::valid_email(trimmed.as_bytes()) {
            let message =
                format!("Email \"{address}\" does not comply with addr-spec of RFC 2822.");
            return Err(error("RfcComplianceException", message));
        }
        if !trimmed.rsplit('@').next().unwrap_or_default().is_ascii() {
            return Err(typo3_fluid_typo3::unsupported(
                "mail addresses with international hosts (idn_to_ascii)",
            ));
        }
        // Egulias checks these parts, `valid_email()` does not.
        let (local, domain) = trimmed.rsplit_once('@').unwrap_or_default();
        let quoted = local.strip_prefix('"').and_then(|l| l.strip_suffix('"'));
        let closes_early = |text: &str| {
            let mut escaped = false;
            text.chars().any(|c| {
                let closes = c == '"' && !escaped;
                escaped = c == '\\' && !escaped;
                closes
            }) || escaped
        };
        let literal = domain
            .strip_prefix('[')
            .and_then(|domain| domain.strip_suffix(']'));
        if quoted.is_some_and(closes_early)
            || literal.is_some_and(|text| {
                !text
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b".:-".contains(&c))
            })
        {
            let message =
                format!("Email \"{address}\" does not comply with addr-spec of RFC 2822.");
            return Err(error("RfcComplianceException", message));
        }
        let name: String = name
            .chars()
            .filter(|c| *c == '\t' || !c.is_ascii_control())
            .collect();
        Ok(Self {
            address: trimmed.to_owned(),
            name: trim(&name).to_owned(),
        })
    }

    /// `Address::create()`: "Name <address>" or an address.
    pub fn parse(text: &str) -> Result<Self> {
        let Some((name, rest)) = text.split_once('<') else {
            return Self::new(text, "");
        };
        let Some((address, _)) = rest.rsplit_once('>') else {
            return Err(Exception::new(
                "Symfony\\Component\\Mime\\Exception\\InvalidArgumentException",
                format!(
                    "Could not parse \"{text}\" to a \"Symfony\\Component\\Mime\\Address\" instance."
                ),
                0,
            ));
        };
        Self::new(address, name.trim_matches([' ', '\'', '"']))
    }

    pub fn address(&self) -> &str {
        &self.address
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// The address in a header.
    fn encoded(&self, header: &str, shorten: bool) -> String {
        if self.name.is_empty() {
            return self.address.clone();
        }
        format!("{} <{}>", phrase(header, &self.name, shorten), self.address)
    }
}

/// `toString()`.
impl std::fmt::Display for Address {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.name.is_empty() {
            return f.write_str(&self.address);
        }
        let name = self.name.replace('\\', "\\\\").replace('"', "\\\"");
        write!(f, "\"{name}\" <{}>", self.address)
    }
}

fn trim(text: &str) -> &str {
    typo3_fluid_typo3::php::php_trim(text)
}

#[derive(Debug, Clone)]
enum Header {
    Text(String),
    Addresses(Vec<Address>),
    /// As it is written.
    Raw(String),
}

/// `SentMessage` with its envelope.
#[derive(Debug, Clone)]
pub(crate) struct Message {
    pub sender: Address,
    pub recipients: Vec<Address>,
    pub content: Vec<u8>,
}

/// `Email`: the headers in the order they were set.
#[derive(Debug, Clone, Default)]
pub struct Email {
    headers: Vec<(String, Header)>,
    pub text: Option<Vec<u8>>,
    pub html: Option<Vec<u8>>,
}

impl Email {
    fn get(&self, name: &str) -> Option<&Header> {
        self.headers
            .iter()
            .find(|(header, _)| header.eq_ignore_ascii_case(name))
            .map(|(_, body)| body)
    }

    fn set(&mut self, name: &str, body: Header) {
        let existing = self
            .headers
            .iter_mut()
            .find(|(header, _)| header.eq_ignore_ascii_case(name));
        match existing {
            Some((_, existing)) => *existing = body,
            None => self.headers.push((name.to_owned(), body)),
        }
    }

    pub fn subject(&self) -> Option<&str> {
        match self.get("Subject") {
            Some(Header::Text(subject)) => Some(subject),
            _ => None,
        }
    }

    pub fn set_subject(&mut self, subject: &str) {
        self.set_text_header("Subject", subject);
    }

    /// `getHeaders()->addTextHeader()`; replaces an existing header.
    pub fn set_text_header(&mut self, name: &str, value: &str) {
        self.set(name, Header::Text(value.to_owned()));
    }

    pub fn has_header(&self, name: &str) -> bool {
        self.get(name).is_some()
    }

    /// The addresses of "From", "To", "Cc", "Bcc" or "Reply-To".
    pub fn addresses(&self, header: &str) -> &[Address] {
        match self.get(header) {
            Some(Header::Addresses(addresses)) => addresses,
            _ => &[],
        }
    }

    /// `from()`, `to()`, `cc()`, `bcc()`, `replyTo()`.
    pub fn set_addresses(&mut self, header: &str, addresses: Vec<Address>) {
        self.set(header, Header::Addresses(addresses));
    }

    /// The message a transport sends, for the sender and the recipients of the headers.
    pub(crate) fn to_sent_message(&self, now: i64) -> Result<Message> {
        let content = self.to_message(now)?;
        let recipients = ["To", "Cc", "Bcc"]
            .iter()
            .flat_map(|name| self.addresses(name))
            .cloned()
            .collect();
        Ok(Message {
            sender: self.addresses("From")[0].clone(),
            recipients,
            content,
        })
    }

    /// `toString()` of the message a transport sends: gets an id, the date and its body.
    pub fn to_message(&self, now: i64) -> Result<Vec<u8>> {
        let logic = |message: &str| {
            let class = "Symfony\\Component\\Mime\\Exception\\LogicException";
            Err(Exception::new(class, message, 0))
        };
        if self.text.is_none() && self.html.is_none() {
            return logic("A message must have a text or an HTML part or attachments.");
        }
        if ["To", "Cc", "Bcc"]
            .iter()
            .all(|name| self.addresses(name).is_empty())
        {
            return logic("An email must have a \"To\", \"Cc\", or \"Bcc\" header.");
        }
        let from = self.addresses("From");
        let Some(first) = from.first() else {
            return logic("An email must have a \"From\" or a \"Sender\" header.");
        };
        let mut email = self.clone();
        let raw = |email: &mut Email, name: &str, value: String| {
            if !email.has_header(name) {
                email.set(name, Header::Raw(value));
            }
        };
        let host = first
            .address
            .find('@')
            .map_or("", |at| &first.address[at..]);
        raw(
            &mut email,
            "Message-ID",
            format!("<{}{host}>", random_hex(32)),
        );
        raw(&mut email, "MIME-Version", "1.0".into());
        let date = DateTime::new(now, TimeZone::Utc).format(b"D, d M Y H:i:s O");
        raw(
            &mut email,
            "Date",
            String::from_utf8_lossy(&date).into_owned(),
        );
        if from.len() > 1 {
            raw(&mut email, "Sender", first.encoded("Sender", true));
        }
        Ok(email.write())
    }

    fn write(&self) -> Vec<u8> {
        let mut message = String::new();
        for (name, body) in &self.headers {
            let body = match body {
                _ if name == "Bcc" => continue,
                Header::Text(text) => encode_words(name, text, None, false),
                Header::Addresses(addresses) => {
                    let list: Vec<String> = addresses
                        .iter()
                        .enumerate()
                        .map(|(i, address)| address.encoded(name, i == 0))
                        .collect();
                    list.join(", ")
                }
                Header::Raw(text) => text.clone(),
            };
            if !body.is_empty() {
                message += &fold(name, &body);
                message += "\r\n";
            }
        }
        let mut message = message.into_bytes();
        let text = self.text.as_ref().map(|text| text_part("plain", text));
        let html = self.html.as_ref().map(|html| text_part("html", html));
        match (text, html) {
            (Some(text), Some(html)) => {
                let boundary = base64_encode(&random_bytes(6))
                    .replace('+', "-")
                    .replace('/', "_");
                message.extend(
                    format!("Content-Type: multipart/alternative; boundary={boundary}\r\n\r\n")
                        .bytes(),
                );
                for part in [text, html] {
                    message.extend(format!("--{boundary}\r\n").bytes());
                    message.extend(part);
                    message.extend(b"\r\n");
                }
                message.extend(format!("--{boundary}--\r\n").bytes());
            }
            (text, html) => message.extend(text.or(html).unwrap_or_default()),
        }
        message
    }
}

/// `TextPart::toString()`.
fn text_part(subtype: &str, body: &[u8]) -> Vec<u8> {
    let mut part = format!(
        "Content-Type: text/{subtype}; charset=utf-8\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\n"
    )
    .into_bytes();
    part.extend(encode_body(body));
    part
}
