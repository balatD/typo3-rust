//! Compares the conversations with a mail server, the calls of sendmail and the errors with those of
//! symfony/mailer recorded by `Build/Scripts/rustOracle.sh mail smtp`. All servers run on 127.0.0.1.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::thread::JoinHandle;

use rustls::pki_types::PrivatePkcs8KeyDer;
use rustls::{ServerConfig, ServerConnection, StreamOwned};
use serde_json::{Value as Json, json};
use typo3_core::Environment;
use typo3_mail::{Address, Email, Mailer};
use typo3_php::{Array, Key, Value};

const TIME: i64 = 1733400000;

fn fixture() -> Json {
    serde_json::from_str(include_str!("fixtures/smtp.json")).unwrap()
}

fn php(json: &Json) -> Value {
    match json {
        Json::Object(object) => object
            .iter()
            .map(|(key, value)| (Key::from(key.as_str()), php(value)))
            .collect::<Array>()
            .into(),
        Json::Array(list) => list.iter().map(php).collect::<Array>().into(),
        Json::String(text) => text.as_str().into(),
        Json::Bool(value) => (*value).into(),
        Json::Number(number) => number.as_i64().unwrap().into(),
        Json::Null => Value::Null,
    }
}

type Error = typo3_mail::Result<()>;

fn mailer(settings: &Json) -> typo3_mail::Result<Mailer> {
    let environment = Environment {
        project_path: "/".into(),
        public_path: "/".into(),
        mounts: Vec::new(),
        mtimes: Default::default(),
    };
    let variables = json!({"MAIL": settings, "BE": {"fileDenyPattern": "\\.(php)$"}});
    let Value::Array(variables) = php(&variables) else {
        unreachable!()
    };
    Mailer::new(&variables, &environment)
}

fn email(from: &str, to: &str) -> Email {
    let address = |address: &str, name: &str| Address::new(address, name).unwrap();
    let mut email = Email::default();
    let from = vec![address(from, "Jürgen"), address("second@example.com", "")];
    email.set_addresses("From", from);
    email.set_addresses("To", vec![address(to, "To")]);
    email.set_addresses("Cc", vec![address("cc@example.com", "")]);
    email.set_addresses("Bcc", vec![address("bcc@example.com", "")]);
    email.set_text_header("Date", "Thu, 05 Dec 2024 12:00:00 +0000");
    email.set_subject("Subject");
    email.set_text_header("Message-ID", "<id@example.com>");
    email.text = Some(b".\n..\n.dot\nend\n.".to_vec());
    email
}

fn simple() -> Email {
    email("from@example.com", "to@example.com")
}

/// Answers each command with the next reply, null closes the connection.
fn converse(stream: impl Read + Write, replies: &[Json], greet: bool) -> Vec<String> {
    let mut stream = BufReader::new(stream);
    let mut received = Vec::new();
    let mut end = "\n";
    for (i, reply) in replies.iter().enumerate() {
        if i > 0 || !greet {
            let mut command = Vec::new();
            while !command.ends_with(end.as_bytes()) {
                if stream.read_until(b'\n', &mut command).unwrap_or(0) == 0 {
                    break;
                }
            }
            if command.is_empty() {
                break;
            }
            received.push(String::from_utf8(command).unwrap());
        }
        let Some(reply) = reply.as_str() else { break };
        let stream = stream.get_mut();
        // The client ends a failed handshake.
        if stream.write_all(reply.as_bytes()).is_err() || stream.flush().is_err() {
            break;
        }
        end = if reply.starts_with("354") {
            "\r\n.\r\n"
        } else {
            "\n"
        };
    }
    received
}

fn listen<T: Send + 'static>(
    serve: impl FnOnce(TcpStream) -> T + Send + 'static,
) -> (u16, JoinHandle<Option<T>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let thread = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        // The test knocks when nobody else came.
        let mut first = [0];
        stream.set_nonblocking(false).unwrap();
        stream
            .set_read_timeout(Some(std::time::Duration::from_millis(1)))
            .unwrap();
        if matches!(stream.peek(&mut first), Ok(0)) {
            return None;
        }
        stream.set_read_timeout(None).unwrap();
        Some(serve(stream))
    });
    (port, thread)
}

fn finish<T>(port: u16, thread: JoinHandle<Option<T>>) -> Option<T> {
    if !thread.is_finished() {
        let _ = TcpStream::connect(("127.0.0.1", port));
    }
    thread.join().unwrap()
}

fn assert_error(result: Error, expected: &Json, what: &str) {
    match (result, expected) {
        (Ok(()), Json::Null) => {}
        (Err(error), Json::Object(expected)) => {
            // The mailer turns errors of the settings into its own.
            if error.code != 1291068569 {
                assert_eq!(*error.class, *expected["class"].as_str().unwrap(), "{what}");
                assert_eq!(error.code, expected["code"], "{what}");
            }
            assert_eq!(error.message, expected["message"], "{what}");
        }
        (result, _) => panic!("{what}: {result:?} instead of {expected}"),
    }
}

#[test]
fn conversations_like_symfony() {
    for (name, case) in fixture()["conversations"].as_object().unwrap() {
        let replies = case["replies"].as_array().unwrap().clone();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let server = listener.local_addr().unwrap().to_string();
        let has_server = !replies.is_empty();
        let thread = std::thread::spawn(move || match has_server {
            true => converse(listener.accept().unwrap().0, &replies, true),
            false => Vec::new(),
        });
        let mut settings = case["settings"].clone();
        for (_, value) in settings.as_object_mut().unwrap() {
            if let Some(text) = value.as_str() {
                *value = text.replace("SERVER", &server).into();
            }
        }
        let address =
            |i: usize, default: &str| case["addresses"][i].as_str().unwrap_or(default).to_owned();
        let email = email(
            &address(0, "from@example.com"),
            &address(1, "to@example.com"),
        );
        let result = mailer(&settings).and_then(|mailer| mailer.send_message(&email, TIME));
        let result = result.map_err(|mut error| {
            error.message = error.message.replace(&server, "SERVER");
            error
        });
        assert_error(result, &case["error"], name);
        assert_eq!(json!(thread.join().unwrap()), case["received"], "{name}");
    }
}

#[test]
fn calls_sendmail_like_symfony() {
    let fixture = fixture();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().to_str().unwrap().to_owned();
    for (name, script) in fixture["scripts"].as_object().unwrap() {
        std::fs::write(directory.path().join(name), script.as_str().unwrap()).unwrap();
    }
    let out = directory.path().join("out");
    for case in fixture["sendmail"].as_array().unwrap() {
        let _ = std::fs::remove_file(&out);
        let command = format!("sh {}", case["command"].as_str().unwrap())
            .replace("DIRECTORY", &path)
            .replace("OUT", out.to_str().unwrap());
        let settings = json!({"transport": "sendmail", "transport_sendmail_command": command});
        let email = email("from@example.com", case["to"].as_str().unwrap());
        let result = mailer(&settings).and_then(|mailer| mailer.send_message(&email, TIME));
        let result = result.map_err(|mut error| {
            error.message = error.message.replace(&path, "DIRECTORY");
            error
        });
        assert_error(result, &case["error"], &command);
        let received = std::fs::read_to_string(&out).unwrap_or_default();
        let received = received.replace(&path, "DIRECTORY");
        assert_eq!(received, case["received"], "{command}");
    }
}

#[test]
fn settings_like_the_transport_factory() {
    let fixture = fixture();
    for case in fixture["factory"].as_array().unwrap() {
        let expected = match &case["result"] {
            Json::String(_) => &Json::Null,
            error => error,
        };
        let result = mailer(&case["settings"]).map(|_| ());
        assert_error(result, expected, &case["settings"].to_string());
    }
    for case in fixture["targets"].as_array().unwrap() {
        let mut settings = case["settings"].clone();
        let transport = if settings["dsn"].is_null() {
            "smtp"
        } else {
            "dsn"
        };
        settings["transport"] = transport.into();
        let expected = format!(
            "Smtp({}:{}, tls: {})",
            case["host"].as_str().unwrap(),
            case["port"],
            case["tls"]
        );
        assert_eq!(format!("{:?}", mailer(&settings).unwrap()), expected);
    }
}

#[test]
fn names_what_it_does_not_support() {
    let mut cases = Vec::new();
    for dsn in [
        "failover(smtp://a smtp://b)",
        "roundrobin(smtp://a)",
        "ses://user:secret@default",
        "native://default",
        "smtp://user:secret@host?source_ip=127.0.0.1",
        "smtp://user:secret@host?peer_fingerprint=ab",
    ] {
        cases.push(json!({"transport": "dsn", "dsn": dsn}));
    }
    for options in [
        json!({"ssl": {"allow_self_signed": true}}),
        json!({"ssl": {"local_cert": "/file"}}),
        json!({"socket": {"bindto": "0:0"}}),
    ] {
        cases.push(json!({"transport": "smtp", "transport_smtp_server": "host", "transport_smtp_stream_options": options}));
    }
    cases.push(json!({"transport": "Some\\Transport"}));
    cases.push(json!({"transport": "smtp", "transport_spool_type": "file"}));
    for settings in cases {
        let error = mailer(&settings)
            .and_then(|mailer| mailer.send_message(&simple(), TIME))
            .unwrap_err();
        assert!(
            typo3_fluid_typo3::is_unsupported(&error),
            "{settings}: {error:?}"
        );
        assert!(!error.message.contains("secret"), "{}", error.message);
    }
}

#[test]
fn passwords_do_not_get_into_errors() {
    let settings = json!({"transport_smtp_username": "jane", "transport_smtp_password": "secret"});
    for (mode, echo) in [
        ("PLAIN", "amFuZQBqYW5lAHNlY3JldA=="),
        ("LOGIN", "c2VjcmV0"),
        ("PLAIN", "secret"),
    ] {
        let refusal = format!("535 what is {echo}?\r\n");
        let mut replies = vec![
            json!("220 x\r\n"),
            json!(format!("250-x\r\n250 AUTH {mode}\r\n")),
        ];
        if mode == "LOGIN" {
            replies.extend([json!("334 u\r\n"), json!("334 p\r\n")]);
        }
        replies.push(json!(refusal));
        let (port, thread) = listen(move |stream| converse(stream, &replies, true));
        let mut settings = settings.clone();
        settings["transport"] = "smtp".into();
        settings["transport_smtp_server"] = format!("127.0.0.1:{port}").into();
        let mailer = mailer(&settings).unwrap();
        assert!(!format!("{mailer:?}").contains("secret"));
        let error = mailer.send_message(&simple(), TIME).unwrap_err();
        assert!(error.message.contains("535"), "{}", error.message);
        assert!(!error.message.contains(echo), "{}", error.message);
        finish(port, thread).unwrap();
    }
}

struct Certificates {
    /// The authority as PEM file.
    authority: tempfile::NamedTempFile,
    server: Arc<ServerConfig>,
}

/// A certificate for the name, signed by a new authority.
fn certificates(name: &str) -> Certificates {
    let authority_key = rcgen::KeyPair::generate().unwrap();
    let mut parameters = rcgen::CertificateParams::new(Vec::new()).unwrap();
    parameters.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    let authority = parameters.self_signed(&authority_key).unwrap();
    let issuer = rcgen::Issuer::new(parameters, authority_key);
    let key = rcgen::KeyPair::generate().unwrap();
    let certificate = rcgen::CertificateParams::new(vec![name.to_owned()])
        .unwrap()
        .signed_by(&key, &issuer)
        .unwrap();
    let mut file = tempfile::NamedTempFile::new().unwrap();
    file.write_all(authority.pem().as_bytes()).unwrap();
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let server = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![certificate.der().clone()],
            PrivatePkcs8KeyDer::from(key.serialize_der()).into(),
        )
        .unwrap();
    Certificates {
        authority: file,
        server: Arc::new(server),
    }
}

fn encrypt(
    config: Arc<ServerConfig>,
    stream: TcpStream,
) -> StreamOwned<ServerConnection, TcpStream> {
    StreamOwned::new(ServerConnection::new(config).unwrap(), stream)
}

/// The replies after a greeting, for one mail.
fn delivery() -> Vec<Json> {
    let mut replies = vec![json!("250-x\r\n250 AUTH PLAIN\r\n"), json!("235 ok\r\n")];
    replies.extend(vec![json!("250 ok\r\n"); 4]);
    replies.extend([
        json!("354 go\r\n"),
        json!("250 ok\r\n"),
        json!("221 bye\r\n"),
    ]);
    replies
}

/// Sends a mail to a server with TLS from the start or after STARTTLS. What the server got before
/// and after the encryption.
fn send_with_tls(
    certificates: &Certificates,
    starttls: bool,
    host: &str,
    options: Json,
) -> (Error, Vec<String>, Vec<String>) {
    let config = certificates.server.clone();
    let (port, thread) = listen(move |stream| {
        if !starttls {
            let mut replies = delivery();
            replies.insert(0, json!("220 x\r\n"));
            let received = converse(encrypt(config, stream), &replies, true);
            return (Vec::new(), received);
        }
        let start = [
            json!("220 x\r\n"),
            json!("250-x\r\n250-AUTH PLAIN\r\n250 STARTTLS\r\n"),
            json!("220 go\r\n"),
        ];
        let plain = converse(stream.try_clone().unwrap(), &start, true);
        (plain, converse(encrypt(config, stream), &delivery(), false))
    });
    let settings = json!({
        "transport": "smtp",
        "transport_smtp_server": format!("{host}:{port}"),
        "transport_smtp_encrypt": !starttls,
        "transport_smtp_username": "jane",
        "transport_smtp_password": "secret",
        "transport_smtp_stream_options": options,
    });
    let result = mailer(&settings).and_then(|mailer| mailer.send_message(&simple(), TIME));
    let (plain, encrypted) = finish(port, thread).unwrap_or_default();
    (result, plain, encrypted)
}

#[test]
fn sends_only_to_servers_with_a_valid_certificate() {
    let localhost = certificates("localhost");
    let other = certificates("mail.example.com");
    let file = |certificates: &Certificates| {
        let path = certificates.authority.path();
        path.to_str().unwrap().to_owned()
    };
    let trusted = json!({"cafile": file(&localhost)});
    let other_trusted = json!({"cafile": file(&other)});
    let with = |options: &Json, name: &str, value: Json| {
        let mut options = options.clone();
        options[name] = value;
        options
    };
    let cases = [
        (&localhost, trusted.clone(), true),
        // the authorities of the system, which do not know this one
        (&localhost, json!({}), false),
        (&localhost, other_trusted.clone(), false),
        (&other, other_trusted.clone(), false),
        (&other, trusted.clone(), false),
        (
            &other,
            with(&other_trusted, "peer_name", json!("mail.example.com")),
            true,
        ),
        (
            &localhost,
            with(&trusted, "peer_name", json!("mail.example.com")),
            false,
        ),
        (
            &other,
            with(&other_trusted, "verify_peer_name", json!(false)),
            true,
        ),
        (
            &other,
            with(&trusted, "verify_peer_name", json!(false)),
            false,
        ),
        (&localhost, json!({"verify_peer": false}), true),
        (&other, json!({"verify_peer": false}), false),
        (
            &other,
            json!({"verify_peer": false, "verify_peer_name": false}),
            true,
        ),
        (&localhost, json!({"cafile": "/missing"}), false),
    ];
    for starttls in [false, true] {
        for (server, options, accepted) in &cases {
            let what = format!("STARTTLS: {starttls}, {options}");
            let options = json!({"ssl": options});
            let (result, plain, encrypted) = send_with_tls(server, starttls, "localhost", options);
            assert_eq!(result.is_ok(), *accepted, "{what}: {result:?}");
            assert_eq!(!encrypted.is_empty(), *accepted, "{what}: {encrypted:?}");
            if *accepted {
                assert!(encrypted[1].starts_with("AUTH PLAIN "), "{encrypted:?}");
                assert_eq!(encrypted.last().unwrap(), "QUIT\r\n");
            }
            if starttls {
                assert_eq!(plain, ["EHLO [127.0.0.1]\r\n", "STARTTLS\r\n"], "{what}");
            }
        }
    }
}

#[test]
fn a_dsn_checks_certificates_unless_it_says_otherwise() {
    let certificates = certificates("localhost");
    for (options, accepted) in [
        ("", false),
        ("?verify_peer=", false),
        ("?verify_peer=1", false),
        ("?verify_peer=0", true),
    ] {
        let config = certificates.server.clone();
        let (port, thread) = listen(move |stream| {
            let mut replies = delivery();
            replies.insert(0, json!("220 x\r\n"));
            converse(encrypt(config, stream), &replies, true)
        });
        let dsn = format!("smtps://jane:secret@localhost:{port}{options}");
        let mailer = mailer(&json!({"transport": "dsn", "dsn": dsn})).unwrap();
        let result = mailer.send_message(&simple(), TIME);
        assert_eq!(result.is_ok(), accepted, "{options}: {result:?}");
        let received = finish(port, thread).unwrap_or_default();
        assert_eq!(!received.is_empty(), accepted, "{options}: {received:?}");
    }
}

#[test]
fn no_text_starts_a_header_or_a_command() {
    let attacks = [
        "a\r\nBcc: evil@example.com",
        "a\nBcc: evil@example.com",
        "a\rBcc: evil@example.com",
        "ä\r\n\r\nBcc: evil@example.com",
        "a\0\r\n.\r\nMAIL FROM:<evil@example.com>",
        "\u{85}Bcc: evil@example.com\u{2028}Bcc: evil@example.com",
        "\"\r\nBcc: evil@example.com",
    ];
    for text in attacks {
        let mut email = Email::default();
        let address = |address: &str| Address::new(address, text).unwrap();
        for header in ["From", "To", "Cc", "Reply-To"] {
            email.set_addresses(header, vec![address("a@example.com")]);
        }
        email.set_subject(text);
        email.set_text_header("X-Mailer", text);
        email.text = Some(text.into());
        email.html = Some(text.into());
        let message = String::from_utf8(email.to_message(TIME).unwrap()).unwrap();
        let (headers, _) = message.split_once("\r\n\r\n").unwrap();
        let known = [
            "From",
            "To",
            "Cc",
            "Reply-To",
            "Subject",
            "X-Mailer",
            "Message-ID",
            "MIME-Version",
            "Date",
            "Content-Type",
        ];
        for line in headers.split("\r\n") {
            let name = line.split(':').next().unwrap();
            let is_header = known.contains(&name);
            assert!(is_header || line.starts_with(' '), "{text:?}: {line:?}");
            assert!(!line.contains(|c: char| c.is_control()), "{line:?}");
        }
        assert!(!message.replace("\r\n", "").contains(['\r', '\n']));
    }
    for address in [
        "a@example.com\r\nRCPT TO:<evil@example.com>",
        "a\r\n@example.com",
        "a@example.com>\r\nDATA",
        "a@example.com> SIZE=1",
        "a@[127.0.0.1> SIZE=1]",
        "\"a\"<evil@example.com>\"@example.com",
        "\"a\\\"@example.com",
        "<evil@example.com>, a@example.com",
    ] {
        assert!(Address::new(address, "").is_err(), "{address:?}");
    }
    let trimmed = Address::new(" a@example.com\r\n\0", "").unwrap();
    assert_eq!(trimmed.address(), "a@example.com");
    for address in [
        "a@[127.0.0.1]",
        "\"a b\"@example.com",
        "\"a\\\"b\"@example.com",
    ] {
        assert!(Address::new(address, "").is_ok(), "{address:?}");
    }
}
