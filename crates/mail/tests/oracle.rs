//! Compares mails with those of symfony/mime recorded by `Build/Scripts/rustOracle.sh mail`.

use serde_json::Value as Json;
use typo3_mail::{Address, Email};

const TIME: i64 = 1733400000;

fn fixture() -> Json {
    serde_json::from_str(include_str!("fixtures/oracle.json")).unwrap()
}

fn bytes(json: &Json) -> Vec<u8> {
    match &json["hex"] {
        Json::String(hex) => (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect(),
        _ => json.as_str().unwrap().as_bytes().to_vec(),
    }
}

fn address(address: &str, name: &str) -> Address {
    Address::new(address, name).unwrap()
}

/// The mail with the id and boundary of the recording, which sets date and id first.
fn write(email: &Email) -> Vec<u8> {
    let mail = String::from_utf8(email.to_message(TIME).unwrap()).unwrap();
    let line = |name: &str| {
        let line = mail.split("\r\n").find(|line| line.starts_with(name));
        line.unwrap().to_owned()
    };
    let id = line("Message-ID: ");
    let id = id.strip_prefix("Message-ID: <").unwrap();
    let (random, host) = id.split_once('@').unwrap();
    assert!(random.len() == 32 && random.bytes().all(|c| c.is_ascii_hexdigit()));
    let generated = format!("Message-ID: <{id}\r\nMIME-Version: 1.0\r\nDate: ");
    assert!(mail.contains(&generated), "{mail}");
    assert!(host.ends_with('>'));
    let date = line("Date: ");
    let mail = mail.replace(
        &format!("Message-ID: <{id}\r\nMIME-Version: 1.0\r\n{date}\r\n"),
        &format!("{date}\r\nMessage-ID: <id@example.com>\r\nMIME-Version: 1.0\r\n"),
    );
    let boundary = mail
        .split_once("boundary=")
        .map(|(_, rest)| rest.split("\r\n").next().unwrap().to_owned());
    match boundary {
        Some(boundary) => {
            assert_eq!(boundary.len(), 8);
            mail.replace(&boundary, "BOUNDARY").into_bytes()
        }
        None => mail.into_bytes(),
    }
}

fn assert_same(expected: &[u8], actual: &[u8], what: &str) {
    assert!(
        expected == actual,
        "{what}\nexpected:\n{}\nactual:\n{}",
        String::from_utf8_lossy(expected),
        String::from_utf8_lossy(actual)
    );
}

#[test]
fn headers_like_symfony() {
    for case in fixture()["headers"].as_array().unwrap() {
        let text = case["text"].as_str().unwrap();
        assert_eq!(address("to@example.com", text).to_string(), case["string"]);
        let mut email = Email::default();
        email.set_addresses("From", vec![address("from@example.com", text)]);
        let to = vec![
            address("to@example.com", text),
            address("second@example.com", ""),
            address("third@example.com", text),
        ];
        email.set_addresses("To", to);
        email.set_addresses("Reply-To", vec![address("reply@example.com", text)]);
        email.set_subject(text);
        email.set_text_header("X-Mailer", "TYPO3");
        email.text = Some(b"x".to_vec());
        assert_same(&bytes(&case["mail"]), &write(&email), text);
    }
}

fn simple() -> Email {
    let mut email = Email::default();
    email.set_addresses("From", vec![address("from@example.com", "")]);
    email.set_addresses("To", vec![address("to@example.com", "")]);
    email
}

#[test]
fn bodies_like_symfony() {
    for case in fixture()["bodies"].as_array().unwrap() {
        let body = bytes(&case["body"]);
        let mut email = simple();
        email.text = Some(body.clone());
        assert_same(&bytes(&case["text"]), &write(&email), "text");
        email.html = Some([b"<p>", &*body].concat());
        assert_same(&bytes(&case["both"]), &write(&email), "both");
        email.html = Some(body);
        email.text = None;
        assert_same(&bytes(&case["html"]), &write(&email), "html");
    }
}

#[test]
fn several_senders_and_hidden_recipients() {
    let mut email = Email::default();
    let from = vec![address("a@example.com", "Ä"), address("b@example.com", "")];
    email.set_addresses("From", from);
    for (header, to) in [("To", "to"), ("Cc", "cc"), ("Bcc", "bcc")] {
        email.set_addresses(header, vec![address(&format!("{to}@example.com"), "")]);
    }
    email.text = Some(b"x".to_vec());
    assert_same(&bytes(&fixture()["several"]), &write(&email), "several");
}

#[test]
fn addresses_like_symfony() {
    for case in fixture()["addresses"].as_array().unwrap() {
        match Address::new(case[0].as_str().unwrap(), "") {
            Ok(address) => assert_eq!(address.to_string(), case[1]),
            Err(error) => {
                assert_eq!(*error.class, *case[1]["class"].as_str().unwrap());
                assert_eq!(error.message, case[1]["message"]);
            }
        }
    }
}

#[test]
fn mails_need_a_sender_a_recipient_and_a_body() {
    assert!(simple().to_message(TIME).is_err());
    for missing in ["From", "To"] {
        let mut email = simple();
        email.text = Some(Vec::new());
        assert!(email.to_message(TIME).is_ok());
        email.set_addresses(missing, Vec::new());
        assert!(email.to_message(TIME).is_err());
    }
}
