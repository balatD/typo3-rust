//! An instance for the tests of the server and its tools.
#![allow(dead_code)]

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};

use serde_json::Value as Json;
use typo3_database::{Connection, Row, Value};
use typo3_server::{Config, serve};

/// A port nobody listens on, from a range of this process: test programs that run at the same
/// time do not take each other's, as they do with ports the system hands out. The port after it
/// stays unused: looking for the next free one takes it for a moment.
pub fn free_port() -> u16 {
    use std::sync::atomic::{AtomicU16, Ordering};
    static NEXT: AtomicU16 = AtomicU16::new(0);
    let first = 16000 + (std::process::id() % 250) as u16 * 128;
    loop {
        let port = first + NEXT.fetch_add(2, Ordering::Relaxed) % 128;
        // Not by listening: a program another test starts meanwhile can inherit the socket on macOS
        if TcpStream::connect(("127.0.0.1", port)).is_err() {
            return port;
        }
    }
}

pub fn repository() -> PathBuf {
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
pub fn snapshot(directory: &Path) {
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
                ("config", Value::from("page = PAGE\npage.10 = TEXT\npage.10.field = title\npage.10.wrap = <h1>|</h1>\npage.20 = EXTBASEPLUGIN\npage.20.extensionName = RustOracleExtbase\npage.20.pluginName = Server\npage.30 = USER\npage.30.userFunc = Vendor\\Demo->hello")),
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

/// Serves `config` on a random port until the runtime is dropped.
pub fn start(config: Config) -> (tokio::runtime::Runtime, u16) {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let listener = runtime
        .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    runtime.spawn(async move { serve(listener, config).await.expect("server runs") });
    (runtime, port)
}

/// A GET request over HTTP/1.1: status line, headers and body.
pub fn get(port: u16, path: &str) -> (u16, String, String) {
    try_get(port, path).unwrap()
}

/// Like `get`, for a server that may end during the request.
pub fn try_get(port: u16, path: &str) -> std::io::Result<(u16, String, String)> {
    let mut stream = TcpStream::connect(("127.0.0.1", port))?;
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: localhost:{port}\r\nConnection: close\r\n\r\n"
    )?;
    let mut response = String::new();
    stream.read_to_string(&mut response)?;
    let (head, body) = response.split_once("\r\n\r\n").unwrap_or((&response, ""));
    let status = head
        .split(' ')
        .nth(1)
        .and_then(|status| status.parse().ok())
        .unwrap_or(0);
    Ok((status, head.to_ascii_lowercase(), body.to_string()))
}
