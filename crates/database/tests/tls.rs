//! TLS as `sslmode` asks for it. Needs the server of `Build/Scripts/rustDatabaseTls.sh up` and
//! its line `TYPO3_RUST_TEST_POSTGRES_TLS`; the part about MySQL runs with
//! `TYPO3_RUST_TEST_DATABASES=mysql`. Without them nothing is tested.

mod common;

use typo3_database::{Connection, ConnectionParameters, ErrorKind, TlsMode, Value};

fn postgres(
    host: &str,
    mode: &str,
    authority: Option<&str>,
) -> Result<Connection, typo3_database::Error> {
    let directory = std::env::var("TYPO3_RUST_TEST_POSTGRES_TLS").unwrap();
    let mut url = format!("postgres://typo3rust:typo3rust@{host}:13340/postgres?sslmode={mode}");
    if let Some(authority) = authority {
        url += &format!("&sslrootcert={directory}/{authority}");
    }
    Connection::connect(&ConnectionParameters::from_url(&url).unwrap())
}

/// Whether the server sees this connection encrypted.
fn encrypted(connection: &Connection) -> bool {
    let sql = "SELECT ssl FROM pg_stat_ssl WHERE pid = pg_backend_pid()";
    connection.fetch_all(sql, &[]).unwrap()[0]["ssl"] == Value::Bool(true)
}

#[test]
fn postgres_modes() {
    if std::env::var("TYPO3_RUST_TEST_POSTGRES_TLS").is_err() {
        return;
    }
    assert!(!encrypted(&postgres("127.0.0.1", "disable", None).unwrap()));
    assert!(encrypted(&postgres("127.0.0.1", "prefer", None).unwrap()));
    assert!(encrypted(&postgres("127.0.0.1", "require", None).unwrap()));
    // `verify-ca` checks the authority and not the name; so does `require` with a root.
    assert!(encrypted(
        &postgres("127.0.0.1", "verify-ca", Some("ca.pem")).unwrap()
    ));
    assert!(encrypted(
        &postgres("127.0.0.1", "require", Some("ca.pem")).unwrap()
    ));
    assert!(encrypted(
        &postgres("localhost", "verify-full", Some("ca.pem")).unwrap()
    ));

    let refused = |host: &str, mode: &str, authority: Option<&str>| {
        let error = match postgres(host, mode, authority) {
            Ok(_) => panic!("{host} {mode} {authority:?} connected"),
            Err(error) => error,
        };
        assert_eq!(error.kind, ErrorKind::Connection, "{error:?}");
        assert!(!error.message.contains("typo3rust:"), "{error:?}");
    };
    // The certificate names "localhost" only.
    refused("127.0.0.1", "verify-full", Some("ca.pem"));
    // Another authority, and the ones of the system, did not sign it.
    refused("localhost", "verify-full", Some("other-ca.pem"));
    refused("localhost", "verify-ca", Some("other-ca.pem"));
    refused("localhost", "require", Some("other-ca.pem"));
    refused("localhost", "verify-full", None);
    refused("localhost", "verify-full", Some("missing.pem"));
}

#[test]
fn postgres_without_tls() {
    if !common::server_names().contains(&"postgres-18") {
        return;
    }
    let url = |mode: &str| {
        format!("postgres://typo3rust:typo3rust@127.0.0.1:13331/postgres?sslmode={mode}")
    };
    let connect =
        |mode: &str| Connection::connect(&ConnectionParameters::from_url(&url(mode)).unwrap());
    // `prefer` goes on without TLS when the server has none, `require` does not.
    assert!(!encrypted(&connect("prefer").unwrap()));
    let error = connect("require").err().unwrap();
    assert_eq!(error.kind, ErrorKind::Connection);
    assert!(error.message.contains("does not support SSL"), "{error:?}");
}

#[test]
fn mysql_modes() {
    if !common::server_names().contains(&"mysql-8.4") {
        return;
    }
    let url = "mysql://root:typo3rust@127.0.0.1:13321/?charset=utf8mb4";
    let mut parameters = ConnectionParameters::from_url(url).unwrap();
    let cipher = |connection: &Connection| {
        let rows = connection
            .fetch_all("SHOW SESSION STATUS LIKE 'Ssl_cipher'", &[])
            .unwrap();
        rows[0]["Value"].as_string()
    };
    assert_eq!(cipher(&Connection::connect(&parameters).unwrap()), "");
    parameters.tls.mode = TlsMode::Require;
    assert_ne!(cipher(&Connection::connect(&parameters).unwrap()), "");
    // The server made its certificate itself: no authority knows it.
    parameters.tls.mode = TlsMode::VerifyFull;
    let error = Connection::connect(&parameters).err().unwrap();
    assert_eq!(error.kind, ErrorKind::Connection, "{error:?}");
    assert!(!error.message.contains("typo3rust"), "{error:?}");
}
