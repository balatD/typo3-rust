//! Replays the requests that change data in the backend, recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/BackendActionsOracleTest.php`
//! (`tce_db`, `record_process`, the visibility toggle, the page tree's commands, the clipboard)
//! through the Rust entry point and requires identical responses (status, headers, body byte
//! for byte) and database contents (`sys_log`, `sys_history`, `sys_refindex` and the touched
//! tables) after every request. Random values are numbered by first appearance on both sides; the request id
//! and the clock are taken from the recording. `SCENARIO=<name>`, `STEPS=<count>` and
//! `ONLY=<index>` (compare one step, replay the others) and `COMPARE=<text>` (compare the
//! steps whose URL contains the text) limit the replay, `DUMP=<directory>` writes differing
//! bodies.

mod common;

use std::path::{Path, PathBuf};

use indexmap::IndexMap;
use regex::Regex;
use serde_json::Value as Json;
use tempfile::TempDir;
use typo3_backend::http::{IncomingRequest, server_request};
use typo3_backend::snapshot::configurations;
use typo3_backend::{Backend, CoreApplication, RequestGlobals, RequestId};
use typo3_database::{Connection, Row, Value as DatabaseValue};
use typo3_frontend::{Instance, Response};

fn fixture() -> Json {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/backend-actions.json"
    );
    let recording = std::fs::read_to_string(path).expect("fixture exists");
    common::restore_recorded_mtimes(
        &recording,
        &[("typo3/sysext/", repository_root().join("typo3/sysext"))],
    );
    serde_json::from_str(&recording).expect("valid JSON")
}

fn repository_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repository root")
}

fn database(environment: &Json, scenario: &Json) -> Connection {
    let connection = Connection::open_in_memory().expect("SQLite");
    for statement in environment["schema"].as_array().expect("schema") {
        connection
            .execute_batch(statement.as_str().expect("statement"))
            .expect("schema statement");
    }
    for (table, rows) in scenario["database"].as_object().expect("tables") {
        for row in rows.as_array().expect("rows") {
            let row: Row = row
                .as_object()
                .expect("row")
                .iter()
                .map(|(column, value)| {
                    let value = match value {
                        Json::Null => DatabaseValue::Null,
                        Json::Number(n) if n.is_i64() => DatabaseValue::Int(n.as_i64().unwrap()),
                        Json::Number(n) => DatabaseValue::Float(n.as_f64().unwrap()),
                        Json::String(s) => DatabaseValue::Text(s.clone()),
                        other => panic!("unexpected column value {other}"),
                    };
                    (column.clone(), value)
                })
                .collect();
            connection.insert(table, &row).expect("row");
        }
    }
    connection
}

/// The instance of the oracle's environment with the scenario's database and the recorded
/// site configuration.
fn boot(environment: &Json, scenario: &Json, directory: &Path) -> (Instance, Backend) {
    for (identifier, yaml) in environment["sites"].as_object().expect("sites") {
        let site = directory.join("typo3conf/sites").join(identifier);
        std::fs::create_dir_all(&site).unwrap();
        std::fs::write(site.join("config.yaml"), yaml.as_str().unwrap()).unwrap();
    }
    std::fs::create_dir_all(directory.join("typo3temp")).unwrap();
    for (file, content) in environment["files"].as_object().into_iter().flatten() {
        let path = directory.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content.as_str().unwrap()).unwrap();
    }
    let environment = environment.clone();
    let (instance, mut backend) = configurations(
        &environment,
        &repository_root(),
        directory,
        database(&environment, scenario),
        0,
    );
    // the oracle runs on the command line: flash messages are plain text
    backend.cli = true;
    let instance = Instance::boot(instance).expect("instance boots");
    let backend = Backend::boot(&instance, backend).expect("backend boots");
    (instance, backend)
}

/// Numbers random values by first appearance.
#[derive(Default)]
struct Normalizer {
    seen: IndexMap<String, String>,
}

impl Normalizer {
    fn normalize(&mut self, text: &str) -> String {
        let patterns = [
            ("jwt", r"eyJ[A-Za-z0-9_-]*\.[A-Za-z0-9_-]*\.[A-Za-z0-9_-]*"),
            ("nonce", r"(?:__Secure-)?typo3nonce_[A-Za-z0-9_-]{22}"),
            (
                "argon2",
                r"\$argon2id?\$v=19\$m=\d+,t=\d+,p=\d+\$[A-Za-z0-9+/]+\$[A-Za-z0-9+/]+",
            ),
            ("bcrypt", r"\$2[abxy]\$\d\d\$[./A-Za-z0-9]{53}"),
            ("hex", r"[0-9a-f]{64}"),
            ("request-hash", r"requestHash=[0-9a-f]{40}"),
            ("request-time", r"requestTime=\d+"),
            ("hint", r#"live-search-hint hint="[^"]*""#),
            ("module-session", r#"s:40:\\"[0-9a-f]{40}\\""#),
            ("correlation", r"0400\$[A-Za-z0-9_-]{32}"),
            ("unique-id", r"NEW[0-9a-f]{13}[0-9]{9}"),
        ];
        let mut out = text.to_string();
        for (kind, pattern) in patterns {
            let regex = Regex::new(pattern).unwrap();
            out = regex
                .replace_all(&out, |captures: &regex::Captures| {
                    let value = captures[0].to_string();
                    let count = self.seen.len() + 1;
                    self.seen
                        .entry(value)
                        .or_insert_with(|| format!("<{kind}:{count}>"))
                        .clone()
                })
                .into_owned();
        }
        out
    }
}

fn recorded_headers(response: &Json) -> Vec<(String, Vec<String>)> {
    response["headers"]
        .as_object()
        .map(|headers| {
            headers
                .iter()
                .map(|(name, values)| {
                    (
                        name.clone(),
                        values
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|v| v.as_str().unwrap().to_string())
                            .collect(),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

fn actual_headers(response: &Response) -> Vec<(String, Vec<String>)> {
    response
        .headers
        .all()
        .iter()
        .map(|(name, values)| (name.clone(), values.clone()))
        .collect()
}

/// Applies `Set-Cookie` headers to the cookies a browser sends next.
fn update_jar(jar: &mut IndexMap<String, String>, headers: &[(String, Vec<String>)]) {
    for (name, values) in headers {
        if !name.eq_ignore_ascii_case("Set-Cookie") {
            continue;
        }
        for set_cookie in values {
            let mut parts = set_cookie.split(';');
            let (name, value) = parts.next().unwrap().split_once('=').unwrap_or(("", ""));
            let expired = value == "deleted"
                || parts.any(|part| part.trim().eq_ignore_ascii_case("Max-Age=0"));
            if expired {
                jar.shift_remove(name);
            } else {
                jar.insert(
                    name.to_string(),
                    String::from_utf8_lossy(&typo3_routing::php::urldecode(value.as_bytes()))
                        .into_owned(),
                );
            }
        }
    }
}

/// `{requestToken}` and `{token:<path>}` from the bodies and redirects of this side.
fn resolve(template: &str, bodies: &[String]) -> String {
    let placeholder = Regex::new(r"\{(requestToken|token:[^}]+)\}").unwrap();
    placeholder
        .replace_all(template, |captures: &regex::Captures| {
            let pattern = if &captures[1] == "requestToken" {
                r#"(?:name="__RequestToken" value="|"requestToken":")([^"]*)""#.to_string()
            } else {
                format!(
                    r"{}\?token=([0-9a-f]+)",
                    regex::escape(&captures[1][6..]).replace('/', r"\\?/")
                )
            };
            let regex = Regex::new(&pattern).unwrap();
            bodies
                .iter()
                .rev()
                .find_map(|body| regex.captures(body).map(|c| c[1].to_string()))
                .unwrap_or_default()
        })
        .into_owned()
}

fn form_body(body: &Json, bodies: &[String]) -> String {
    fn fields(prefix: &str, value: &Json, bodies: &[String], out: &mut Vec<String>) {
        match value {
            Json::Object(object) => {
                for (name, value) in object {
                    let name = if prefix.is_empty() {
                        name.clone()
                    } else {
                        format!("{prefix}[{name}]")
                    };
                    fields(&name, value, bodies, out);
                }
            }
            Json::Array(items) => {
                for (index, value) in items.iter().enumerate() {
                    fields(&format!("{prefix}[{index}]"), value, bodies, out);
                }
            }
            other => {
                let value = resolve(other.as_str().unwrap_or_default(), bodies);
                out.push(format!(
                    "{}={}",
                    typo3_routing::php::rawurlencode(prefix.as_bytes()),
                    typo3_routing::php::rawurlencode(value.as_bytes())
                ));
            }
        }
    }
    let mut out = Vec::new();
    fields("", body, bodies, &mut out);
    out.join("&")
}

fn table_rows(connection: &Connection, table: &str, columns: &str, order: &str) -> Vec<Json> {
    connection
        .fetch_all(
            &format!("SELECT {columns} FROM {table} ORDER BY {order}"),
            &[],
        )
        .unwrap()
        .into_iter()
        .map(|row| {
            Json::Object(
                row.into_iter()
                    .map(|(column, value)| {
                        let value = match value {
                            DatabaseValue::Null => Json::Null,
                            DatabaseValue::Int(i) => Json::from(i),
                            DatabaseValue::Float(f) if f.fract() == 0.0 => Json::from(f as i64),
                            DatabaseValue::Float(f) => Json::from(f),
                            DatabaseValue::Text(s) => Json::from(s),
                            DatabaseValue::Bool(b) => Json::Bool(b),
                            DatabaseValue::Blob(b) => {
                                Json::from(String::from_utf8_lossy(&b).into_owned())
                            }
                        };
                        (column, value)
                    })
                    .collect(),
            )
        })
        .collect()
}

/// The tables the oracle writes after every request: name, columns and order.
const OBSERVED_TABLES: [(&str, &str, &str); 8] = [
    ("be_sessions", "*", "ses_id"),
    (
        "be_users",
        "uid, username, lastlogin, uc, user_settings",
        "uid",
    ),
    ("sys_log", "*", "uid"),
    ("sys_history", "*", "uid"),
    ("sys_refindex", "*", "hash"),
    ("pages", "*", "uid"),
    ("tt_content", "*", "uid"),
    ("sys_category", "*", "uid"),
];

fn observed_tables(connection: &Connection) -> Json {
    Json::Object(
        OBSERVED_TABLES
            .iter()
            .map(|(table, columns, order)| {
                (
                    table.to_string(),
                    Json::Array(table_rows(connection, table, columns, order)),
                )
            })
            .collect(),
    )
}

/// Runs a scenario; the differences found.
fn run_scenario(environment: &Json, name: &str, scenario: &Json, limit: usize) -> Vec<String> {
    let only: Option<usize> = std::env::var("ONLY")
        .ok()
        .and_then(|only| only.parse().ok());
    let filter = std::env::var("COMPARE").ok();
    let directory = TempDir::new().unwrap();
    let (instance, backend) = boot(environment, scenario, directory.path());
    let mut failures = Vec::new();
    let mut jar: IndexMap<String, String> = IndexMap::new();
    let mut bodies: Vec<String> = Vec::new();
    let mut expected_normalizer = Normalizer::default();
    let mut actual_normalizer = Normalizer::default();
    for (index, step) in scenario["steps"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .take(limit)
    {
        let request = &step["request"];
        let template = &request["template"];
        let selected = only.is_none_or(|only| only == index)
            && filter
                .as_deref()
                .is_none_or(|filter| template["url"].as_str().unwrap().contains(filter));
        let headers: Vec<(String, String)> = request["headers"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_string()))
            .collect();
        let incoming = IncomingRequest {
            method: request["method"].as_str().unwrap().to_string(),
            url: resolve(
                &template["url"].as_str().unwrap().replace(
                    "{languageDomainCacheBust}",
                    environment["javaScriptLanguageDomainCacheIdentifier"]
                        .as_str()
                        .unwrap_or_default(),
                ),
                &bodies,
            ),
            headers,
            cookies: jar.clone(),
            body: template["body"]
                .is_object()
                .then(|| form_body(&template["body"], &bodies)),
            remote_address: "127.0.0.1".into(),
            server: IndexMap::new(),
        };
        let server_request =
            server_request(&incoming, &instance.environment.public_path).expect("valid request");
        let response = &step["response"];
        let globals = &response["globals"];
        let request_globals = RequestGlobals {
            exec_time: globals["execTime"].as_i64().unwrap(),
            now: globals["timeAfter"].as_i64().unwrap(),
            request_id: RequestId {
                short: globals["requestId"]["short"].as_str().unwrap().to_string(),
                microtime: globals["requestId"]["microtime"].as_i64().unwrap(),
                nonce: globals["requestId"]["nonce"].as_str().unwrap().to_string(),
            },
            collect_garbage: false,
            uploaded_files: Vec::new(),
        };
        let frontend_globals = typo3_frontend::RequestGlobals::at(
            request_globals.exec_time,
            typo3_frontend::RequestId {
                short: request_globals.request_id.short.clone(),
                nonce: request_globals.request_id.nonce.clone(),
            },
        );
        let application = CoreApplication::new(&instance, &backend);
        let result = application.handle(server_request, request_globals, |request| {
            typo3_frontend::Application::new(&instance)
                .handle(request, frontend_globals)
                .map_err(|error| match error {
                    typo3_frontend::Error::Unsupported(what) => {
                        typo3_backend::Error::Unsupported(what)
                    }
                    other => typo3_backend::Error::Engine(other.to_string()),
                })
        });
        let actual = match result {
            Ok(actual) => actual,
            Err(error) => {
                let expected_code = response["exception"]["code"].as_i64();
                if expected_code.is_some() && expected_code == Some(error.code()) {
                    bodies.push(String::new());
                    continue;
                }
                if !selected {
                    bodies.push(String::new());
                    continue;
                }
                failures.push(format!("{name} #{index} {}: {error}", incoming.url));
                bodies.push(String::new());
                continue;
            }
        };
        let actual_header_list = actual_headers(&actual);
        update_jar(&mut jar, &actual_header_list);
        let location = actual.headers.line("location");
        bodies.push(format!("{}\n{location}", actual.body));
        let compare = request["compare"].as_bool().unwrap_or(true);
        let expected_headers = recorded_headers(response);
        let normalize_headers =
            |headers: &[(String, Vec<String>)], normalizer: &mut Normalizer| -> String {
                headers
                    .iter()
                    .map(|(name, values)| {
                        format!("{name}: {}", normalizer.normalize(&values.join("\n")))
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            };
        let expected_status = response["status"].as_u64().unwrap() as u16;
        if actual.status != expected_status {
            failures.push(format!(
                "{name} #{index} {}: status {} instead of {expected_status}",
                incoming.url, actual.status
            ));
        }
        let is_error_page = response.get("exception").is_some();
        let compare = compare && selected;
        if compare {
            let expected = normalize_headers(&expected_headers, &mut expected_normalizer);
            let actual_text = normalize_headers(&actual_header_list, &mut actual_normalizer);
            if expected != actual_text && !is_error_page {
                failures.push(format!(
                    "{name} #{index} {}: headers\n{actual_text}\ninstead of\n{expected}",
                    incoming.url
                ));
            }
            let expected_body = expected_normalizer.normalize(response["body"].as_str().unwrap());
            let actual_body = actual_normalizer.normalize(&actual.body);
            if expected_body != actual_body {
                if let Ok(directory) = std::env::var("DUMP") {
                    let base = format!("{directory}/{}-{index}", name.replace(' ', "-"));
                    std::fs::write(format!("{base}.expected"), &expected_body).unwrap();
                    std::fs::write(format!("{base}.actual"), &actual_body).unwrap();
                }
                failures.push(format!(
                    "{name} #{index} {}: body differs at {}",
                    incoming.url,
                    first_difference(&expected_body, &actual_body)
                ));
            }
        }
        if !selected {
            continue;
        }
        let actual_database = observed_tables(&instance.connection);
        for (table, _, _) in OBSERVED_TABLES {
            let expected_rows = &step["database"][table];
            let actual_rows = &actual_database[table];
            let expected_text = expected_normalizer.normalize(&expected_rows.to_string());
            let actual_text = actual_normalizer.normalize(&actual_rows.to_string());
            if expected_text == actual_text {
                continue;
            }
            let expected_list = expected_rows.as_array().cloned().unwrap_or_default();
            let actual_list = actual_rows.as_array().cloned().unwrap_or_default();
            let mut detail = format!(
                "{} rows expected, {} actual",
                expected_list.len(),
                actual_list.len()
            );
            for (position, expected_row) in expected_list.iter().enumerate() {
                let actual_row = actual_list.get(position).cloned().unwrap_or(Json::Null);
                let expected_row_text = expected_normalizer.normalize(&expected_row.to_string());
                let actual_row_text = actual_normalizer.normalize(&actual_row.to_string());
                if expected_row_text != actual_row_text {
                    let differing: Vec<String> = expected_row
                        .as_object()
                        .into_iter()
                        .flatten()
                        .filter(|(column, value)| actual_row.get(column.as_str()) != Some(value))
                        .map(|(column, value)| {
                            format!(
                                "{column}: {value} instead of {}",
                                actual_row[column.as_str()]
                            )
                        })
                        .collect();
                    detail = format!(
                        "{detail}; row {position}: {}",
                        if differing.is_empty() {
                            format!("{expected_row_text}\n  actual: {actual_row_text}")
                        } else {
                            differing.join(", ")
                        }
                    );
                    break;
                }
            }
            failures.push(format!(
                "{name} #{index} {}: table {table}: {detail}",
                incoming.url
            ));
        }
    }
    failures
}

/// The first line where two bodies differ, for the failure report.
fn first_difference(expected: &str, actual: &str) -> String {
    for (number, (e, a)) in expected.lines().zip(actual.lines()).enumerate() {
        if e != a {
            let column = e.chars().zip(a.chars()).take_while(|(x, y)| x == y).count();
            let start = column.saturating_sub(60);
            let excerpt = |s: &str| s.chars().skip(start).take(160).collect::<String>();
            return format!(
                "line {} column {column}:\n  expected: {:?}\n  actual:   {:?}",
                number + 1,
                excerpt(e),
                excerpt(a)
            );
        }
    }
    format!(
        "{} expected lines, {} actual lines",
        expected.lines().count(),
        actual.lines().count()
    )
}

#[test]
fn replays_recorded_requests() {
    let fixture = fixture();
    let environment = &fixture["environment"];
    let filter = std::env::var("SCENARIO").ok();
    let limit = std::env::var("STEPS")
        .ok()
        .and_then(|steps| steps.parse().ok())
        .unwrap_or(usize::MAX);
    let mut failures = Vec::new();
    let mut steps = 0;
    let scenarios = fixture["scenarios"].as_object().unwrap();
    for (name, scenario) in scenarios {
        if filter.as_deref().is_some_and(|filter| name != filter) {
            continue;
        }
        steps += scenario["steps"].as_array().unwrap().len().min(limit);
        failures.extend(run_scenario(environment, name, scenario, limit));
    }
    assert!(
        failures.is_empty(),
        "{} differences in {} scenarios ({steps} requests):\n{}",
        failures.len(),
        scenarios.len(),
        failures.join("\n\n")
    );
}
