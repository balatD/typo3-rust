//! Replays the backend requests recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/BackendLoginOracleTest.php`
//! through the Rust entry point and requires identical responses (status, headers, body byte
//! for byte) and database changes. Random values (JWTs, nonce cookie names, session and form
//! tokens, new password hashes) are numbered by first appearance on both sides; the request
//! id and the clock are taken from the recording.

mod common;
#[path = "../../database/tests/services/recordings.rs"]
mod recordings;
#[path = "../../database/tests/services/mod.rs"]
mod services;

use std::path::{Path, PathBuf};

use indexmap::IndexMap;
use regex::Regex;
use serde_json::Value as Json;
use tempfile::TempDir;
use typo3_backend::http::{IncomingRequest, server_request};
use typo3_backend::password_hashing::PasswordHashFactory;
use typo3_backend::snapshot::{configurations, php_value, replace_recursive};
use typo3_backend::{Backend, CoreApplication, RequestGlobals, RequestId};
use typo3_database::{Connection, Row, Value as DatabaseValue};
use typo3_frontend::{Instance, Response};

fn fixture() -> Json {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/backend-login.json"
    );
    let recording = std::fs::read_to_string(path).expect("fixture exists");
    common::recording(&recording)
}

fn repository_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repository root")
}

fn database(environment: &Json, scenario: &Json) -> Connection {
    let statements = environment["schema"].as_array().expect("schema").iter();
    let statements: Vec<&str> = statements
        .map(|statement| statement.as_str().expect("statement"))
        .collect();
    let connection = services::connection(environment["server"].as_str(), &statements);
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
    let tables = scenario["database"].as_object().expect("tables").iter();
    let with_uid = tables.filter(|(_, rows)| rows[0]["uid"].is_number());
    services::advance_sequences(&connection, with_uid.map(|(table, _)| table.as_str()));
    connection
}

/// The instance of the oracle's environment with the scenario's configuration and database;
/// the instance directory gets the German labels of the oracle.
fn boot(environment: &Json, scenario: &Json, directory: &Path) -> (Instance, Backend) {
    copy_directory(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("oracle/L10n"),
        &directory.join("typo3conf/l10n"),
    );
    let mut environment = environment.clone();
    replace_recursive(&mut environment["confVars"], &scenario["configuration"]);
    let (instance, backend) = configurations(
        &environment,
        &repository_root(),
        directory,
        database(&environment, scenario),
        0,
    );
    let instance = Instance::boot(instance).expect("instance boots");
    let backend = Backend::boot(&instance, backend).expect("backend boots");
    (instance, backend)
}

fn copy_directory(source: &Path, target: &Path) {
    std::fs::create_dir_all(target).unwrap();
    for entry in std::fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        let destination = target.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_directory(&entry.path(), &destination);
        } else {
            std::fs::copy(entry.path(), destination).unwrap();
        }
    }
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
                format!(r"{}\?token=([0-9a-f]+)", regex::escape(&captures[1][6..]))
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
    let mut fields = Vec::new();
    for (name, value) in body.as_object().into_iter().flatten() {
        let value = resolve(value.as_str().unwrap_or_default(), bodies);
        fields.push(format!(
            "{}={}",
            typo3_routing::php::rawurlencode(name.as_bytes()),
            typo3_routing::php::rawurlencode(value.as_bytes())
        ));
    }
    fields.join("&")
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

fn observed_tables(connection: &Connection) -> Json {
    serde_json::json!({
        "be_sessions": table_rows(connection, "be_sessions", "*", "ses_id"),
        "sys_log": table_rows(connection, "sys_log", "*", "uid"),
        "be_users": table_rows(connection, "be_users", "uid, username, password, lastlogin, uc, user_settings", "uid"),
        "sys_registry": table_rows(connection, "sys_registry", "*", "uid"),
    })
}

/// Runs a scenario; the differences found, or an error.
fn run_scenario(environment: &Json, name: &str, scenario: &Json) -> Vec<String> {
    let directory = TempDir::new().unwrap();
    let (instance, backend) = boot(environment, scenario, directory.path());
    let mut failures = Vec::new();
    let mut jar: IndexMap<String, String> = IndexMap::new();
    let mut bodies: Vec<String> = Vec::new();
    let mut expected_normalizer = Normalizer::default();
    let mut actual_normalizer = Normalizer::default();
    for (index, step) in scenario["steps"].as_array().unwrap().iter().enumerate() {
        let request = &step["request"];
        let template = &request["template"];
        let age = request["ageSessions"].as_i64().unwrap_or(0);
        if age != 0 {
            instance
                .connection
                .execute_batch(&format!(
                    "UPDATE be_sessions SET ses_tstamp = ses_tstamp - {age}"
                ))
                .unwrap();
        }
        let cookies = match template["cookies"].as_object() {
            _ if template["cookies"].as_array().is_some_and(Vec::is_empty) => IndexMap::new(),
            Some(explicit) => {
                let mut cookies: IndexMap<String, String> = explicit
                    .iter()
                    .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string()))
                    .collect();
                for (name, value) in &jar {
                    cookies.entry(name.clone()).or_insert_with(|| value.clone());
                }
                cookies
            }
            None => jar.clone(),
        };
        let headers: Vec<(String, String)> = request["headers"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_string()))
            .collect();
        let server: IndexMap<String, String> = request["server"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_string()))
            .collect();
        let incoming = IncomingRequest {
            method: request["method"].as_str().unwrap().to_string(),
            url: resolve(template["url"].as_str().unwrap(), &bodies),
            headers,
            cookies,
            body: template["body"]
                .is_object()
                .then(|| form_body(&template["body"], &bodies)),
            remote_address: server
                .get("REMOTE_ADDR")
                .cloned()
                .unwrap_or_else(|| "127.0.0.1".into()),
            server,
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
        let application = CoreApplication::new(&instance, &backend);
        let actual = match application.handle(server_request, request_globals, |_| {
            panic!("frontend request")
        }) {
            Ok(actual) => actual,
            Err(error) => {
                failures.push(format!("{name} #{index}: {error}"));
                return failures;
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
                "{name} #{index}: status {} instead of {expected_status}",
                actual.status
            ));
        }
        let is_error_page = response.get("exception").is_some();
        if compare {
            let expected = normalize_headers(&expected_headers, &mut expected_normalizer);
            let actual_text = normalize_headers(&actual_header_list, &mut actual_normalizer);
            if expected != actual_text && !is_error_page {
                failures.push(format!(
                    "{name} #{index}: headers\n{actual_text}\ninstead of\n{expected}"
                ));
            }
            let expected_body = expected_normalizer.normalize(response["body"].as_str().unwrap());
            let actual_body = actual_normalizer.normalize(&actual.body);
            if expected_body != actual_body {
                failures.push(format!(
                    "{name} #{index}: body differs at {}",
                    first_difference(&expected_body, &actual_body)
                ));
            }
        }
        let expected_tables = expected_normalizer.normalize(&step["database"].to_string());
        let actual_tables =
            actual_normalizer.normalize(&observed_tables(&instance.connection).to_string());
        if expected_tables != actual_tables {
            failures.push(format!(
                "{name} #{index}: database\n{actual_tables}\ninstead of\n{expected_tables}"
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
fn middleware_stacks_match_upstream_order() {
    let fixture = fixture();
    let environment = &fixture["environment"];
    let scenario = &fixture["scenarios"]["login page"];
    let directory = TempDir::new().unwrap();
    let (instance, backend) = boot(environment, scenario, directory.path());
    let recorded = |stack: &str| -> Vec<String> {
        let mut list: Vec<String> = environment["middlewares"][stack]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        list.reverse();
        list
    };
    assert_eq!(
        typo3_backend::Application::new(&instance, &backend).middlewares(),
        recorded("backend")
    );
    assert_eq!(
        CoreApplication::new(&instance, &backend).middlewares(),
        recorded("core")
    );
}

#[test]
fn route_table_matches_router() {
    let fixture = fixture();
    let environment = &fixture["environment"];
    let directory = TempDir::new().unwrap();
    let (_instance, backend) = boot(
        environment,
        &fixture["scenarios"]["login page"],
        directory.path(),
    );
    let recorded = environment["routes"].as_object().unwrap();
    let actual: Vec<&typo3_backend::routing::Route> = backend.router.routes().collect();
    let recorded_identifiers: Vec<&String> = recorded.keys().collect();
    let actual_identifiers: Vec<&String> = actual.iter().map(|route| &route.identifier).collect();
    assert_eq!(actual_identifiers, recorded_identifiers);
    for route in actual {
        let expected = &recorded[&route.identifier];
        assert_eq!(
            route.path,
            expected["path"].as_str().unwrap(),
            "path of {}",
            route.identifier
        );
        let methods: Vec<String> = expected["methods"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m.as_str().unwrap().to_string())
            .collect();
        assert_eq!(route.methods, methods, "methods of {}", route.identifier);
        let options = &expected["options"];
        assert_eq!(
            route.target,
            options["target"].as_str().unwrap(),
            "target of {}",
            route.identifier
        );
        assert_eq!(
            route.access.as_deref(),
            options["access"].as_str(),
            "access of {}",
            route.identifier
        );
        assert_eq!(
            route.ajax,
            options["ajax"].as_bool().unwrap_or(false),
            "ajax of {}",
            route.identifier
        );
        assert_eq!(
            route.referrer.as_deref(),
            options["referrer"].as_str(),
            "referrer of {}",
            route.identifier
        );
    }
}

#[test]
fn verifies_recorded_password_hashes() {
    let fixture = fixture();
    let conf = &fixture["environment"]["confVars"];
    let available = php_value(&conf["SYS"]["availablePasswordHashAlgorithms"]);
    let backend = php_value(&conf["BE"]["passwordHashing"]);
    let factory = PasswordHashFactory {
        available: &available,
        frontend: None,
        backend: Some(&backend),
    };
    let mut failures = Vec::new();
    let cases = fixture["hashes"].as_array().unwrap();
    for case in cases {
        let hash = case["hash"].as_str().unwrap();
        let passwords: Vec<&str> = case["passwords"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p.as_str().unwrap())
            .collect();
        match factory.get(hash, "BE") {
            Ok(instance) => {
                if Some(instance.algorithm().class_name()) != case["class"].as_str() {
                    failures.push(format!(
                        "{hash}: class {} instead of {}",
                        instance.algorithm().class_name(),
                        case["class"]
                    ));
                    continue;
                }
                for (password, expected) in passwords.iter().zip(case["checks"].as_array().unwrap())
                {
                    let actual = instance.check_password(password.as_bytes(), hash).unwrap();
                    if Some(actual) != expected.as_bool() {
                        failures.push(format!("{hash}: checkPassword({password:?}) is {actual}"));
                    }
                }
                let update = instance.is_hash_update_needed(hash).unwrap();
                if Some(update) != case["updateNeeded"].as_bool() {
                    failures.push(format!("{hash}: isHashUpdateNeeded() is {update}"));
                }
            }
            Err(error) => {
                if !case["class"].is_null() {
                    failures.push(format!("{hash}: {error}"));
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} hash cases differ:\n{}",
        failures.len(),
        cases.len(),
        failures.join("\n")
    );
}

#[test]
fn replays_recorded_requests() {
    let fixture = fixture();
    let servers = services::selected();
    let names: Vec<String> = servers.iter().map(|server| server.name()).collect();
    let names = names.iter().map(String::as_str);
    let failures = recordings::replayed(
        Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/backend-login.json"
        )),
        &fixture,
        names,
        differences,
    );
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

/// Recorded with `LoginLogoOracleTest.php`.
#[test]
fn the_logo_has_no_links() {
    let recording = include_str!("fixtures/login-logo.json");
    assert_eq!(differences(&common::recording(recording)), None);
}

/// What differs in the replay of a recording, as the message of the failure.
fn differences(fixture: &Json) -> Option<String> {
    let environment = &fixture["environment"];
    let filter = std::env::var("SCENARIO").ok();
    let mut failures = Vec::new();
    let mut steps = 0;
    let scenarios = fixture["scenarios"].as_object().unwrap();
    for (name, scenario) in scenarios {
        if filter
            .as_deref()
            .is_some_and(|filter| !name.contains(filter))
        {
            continue;
        }
        steps += scenario["steps"].as_array().unwrap().len();
        failures.extend(run_scenario(environment, name, scenario));
    }
    if failures.is_empty() {
        return None;
    }
    let server = environment["server"].as_str();
    Some(format!(
        "{}{} differences in {} scenarios ({steps} requests):\n{}",
        server.map_or_else(String::new, |server| format!("on {server}: ")),
        failures.len(),
        scenarios.len(),
        failures.join("\n\n")
    ))
}
