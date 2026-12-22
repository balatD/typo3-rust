//! Boots the server on a random port with a snapshot built from the backend oracle's
//! environment (plus a site with one page) and requests a frontend page, the backend login,
//! a public resource and a file outside the public resources.

#[path = "../../extbase/tests/oracle_extension/mod.rs"]
mod oracle_extension;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};

use serde_json::Value as Json;
use typo3_database::{Connection, Row, Value};
use typo3_server::{Config, serve};

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn row(values: &[(&str, Value)]) -> Row {
    values
        .iter()
        .map(|(column, value)| (column.to_string(), value.clone()))
        .collect()
}

/// A snapshot directory: the oracle environment, its database with a root page and
/// TypoScript, and a site.
fn snapshot(directory: &Path) {
    let fixture: Json = serde_json::from_str(
        &std::fs::read_to_string(
            repository().join("crates/backend/tests/fixtures/backend-login.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let environment = &fixture["environment"];
    let mut environment = environment.clone();
    let controller = "TYPO3\\CMS\\RustOracleExtbase\\Controller\\SecondController";
    environment["confVars"]["EXTCONF"]["extbase"] = serde_json::json!({"extensions": {
        "RustOracleExtbase": {"plugins": {"Server": {
            "controllers": {controller: {
                "className": controller,
                "alias": "Second",
                "actions": ["index"],
                "nonCacheableActions": [],
            }},
            "pluginType": "CType",
        }}},
    }});
    std::fs::write(directory.join("instance.json"), environment.to_string()).unwrap();
    let connection =
        Connection::open(&directory.join("database.sqlite").to_string_lossy()).unwrap();
    for statement in environment["schema"].as_array().unwrap() {
        connection
            .execute_batch(statement.as_str().unwrap())
            .unwrap();
    }
    for (table, rows) in fixture["scenarios"]["login page"]["database"]
        .as_object()
        .unwrap()
    {
        for record in rows.as_array().unwrap() {
            let record: Row = record
                .as_object()
                .unwrap()
                .iter()
                .map(|(column, value)| {
                    let value = match value {
                        Json::Number(n) => Value::Int(n.as_i64().unwrap()),
                        Json::String(s) => Value::Text(s.clone()),
                        _ => Value::Null,
                    };
                    (column.clone(), value)
                })
                .collect();
            connection.insert(table, &record).unwrap();
        }
    }
    connection
        .insert(
            "pages",
            &row(&[
                ("uid", Value::Int(1)),
                ("pid", Value::Int(0)),
                ("title", Value::from("Hello from Rust")),
                ("slug", Value::from("/")),
                ("doktype", Value::Int(1)),
                ("is_siteroot", Value::Int(1)),
            ]),
        )
        .unwrap();
    connection
        .insert(
            "sys_template",
            &row(&[
                ("uid", Value::Int(1)),
                ("pid", Value::Int(1)),
                ("root", Value::Int(1)),
                ("clear", Value::Int(3)),
                ("config", Value::from("page = PAGE\npage.10 = TEXT\npage.10.field = title\npage.10.wrap = <h1>|</h1>\npage.20 = EXTBASEPLUGIN\npage.20.extensionName = RustOracleExtbase\npage.20.pluginName = Server")),
            ]),
        )
        .unwrap();
    std::fs::create_dir_all(directory.join("typo3conf/sites/main")).unwrap();
    std::fs::write(
        directory.join("typo3conf/sites/main/config.yaml"),
        "rootPageId: 1\nbase: /\nlanguages:\n  -\n    title: English\n    enabled: true\n    languageId: 0\n    base: /\n    locale: en_US.UTF-8\n    navigationTitle: English\n    flag: us\n",
    )
    .unwrap();
    std::fs::create_dir_all(directory.join("typo3temp")).unwrap();
}

/// A GET request over HTTP/1.1: status line, headers and body.
fn get(port: u16, path: &str) -> (u16, String, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: localhost:{port}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let (head, body) = response.split_once("\r\n\r\n").unwrap_or((&response, ""));
    let status = head
        .split(' ')
        .nth(1)
        .and_then(|status| status.parse().ok())
        .unwrap_or(0);
    (status, head.to_ascii_lowercase(), body.to_string())
}

#[test]
fn serves_frontend_backend_and_resources() {
    let directory = tempfile::TempDir::new().unwrap();
    snapshot(directory.path());
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let listener = runtime
        .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    let config = Config {
        instance: directory.path().to_path_buf(),
        repository: repository(),
        extensions: oracle_extension::extensions,
    };
    runtime.spawn(async move { serve(listener, config).await.expect("server runs") });
    let wait = std::time::Instant::now();
    while TcpStream::connect(("127.0.0.1", port)).is_err() && wait.elapsed().as_secs() < 30 {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }

    let (status, _, body) = get(port, "/");
    assert_eq!(status, 200, "{body}");
    assert!(body.contains("<h1>Hello from Rust</h1>"), "{body}");
    assert!(body.contains("second index"), "{body}");

    let (status, head, body) = get(port, "/typo3/login");
    assert_eq!(status, 200, "{body}");
    assert!(head.contains("set-cookie: typo3nonce_"), "{head}");
    assert!(body.contains("id=\"typo3-login-form\""), "{body}");

    let (status, head, _) = get(
        port,
        "/typo3/sysext/backend/Resources/Public/Css/backend.css?1700000000",
    );
    assert_eq!(status, 200);
    assert!(head.contains("content-type: text/css"), "{head}");

    let (_, _, body) = get(port, "/typo3/sysext/core/Classes/Core/Bootstrap.php");
    assert!(!body.contains("<?php"), "PHP sources are not public");
}
