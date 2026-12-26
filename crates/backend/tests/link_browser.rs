//! Replays the link browser recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/LinkBrowserOracleTest.php`
//! (link fields of FormEngine, links of CKEditor, the link handlers, the page tree, encoding and
//! saving links) through the Rust entry point and requires identical responses (status, headers,
//! body byte for byte) and database contents after every request. Random values are numbered per
//! request by first appearance on both sides; the request id and the clock are taken from the
//! recording. `SCENARIO=<name>`, `STEPS=<count>`, `ONLY=<index>` (compare one step, replay the
//! others) and `COMPARE=<text>` (compare the steps whose URL contains the text) limit the
//! replay, `DUMP=<directory>` writes differing bodies.

mod common;

use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use base64::Engine;
use indexmap::IndexMap;
use regex::Regex;
use serde_json::Value as Json;
use sha1::Digest;
use tempfile::TempDir;
use typo3_backend::http::{IncomingRequest, server_request};
use typo3_backend::snapshot::configurations;
use typo3_backend::{Backend, CoreApplication, RequestGlobals, RequestId};
use typo3_database::{Connection, Row, Value as DatabaseValue};
use typo3_frontend::{Instance, Response};

fn fixture() -> Json {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/link-browser.json"
    );
    let recording = std::fs::read_to_string(path).expect("fixture exists");
    common::restore_recorded_mtimes(
        &recording,
        &[("typo3/sysext/", repository_root().join("typo3/sysext"))],
    );
    let mut fixture = serde_json::from_str(&recording).expect("valid JSON");
    expand(&mut fixture);
    fixture
}

/// Puts the bodies together from the recorded parts and repeats the database and the files of
/// the steps that did not change them.
fn expand(fixture: &mut Json) {
    let parts = fixture["parts"].take();
    for (_, scenario) in fixture["scenarios"].as_object_mut().expect("scenarios") {
        let mut database = Json::Null;
        let mut files = Json::Null;
        for step in scenario["steps"].as_array_mut().expect("steps") {
            let body: String = step["response"]["body"]
                .as_array()
                .expect("parts")
                .iter()
                .map(|part| parts[part.as_u64().unwrap() as usize].as_str().unwrap())
                .collect();
            step["response"]["body"] = Json::from(body);
            for (name, previous) in [("database", &mut database), ("files", &mut files)] {
                match step.get(name) {
                    Some(state) => *previous = state.clone(),
                    None => step[name] = previous.clone(),
                }
            }
        }
    }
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

/// Writes the recorded files of the instance and gives them their recorded modification times.
fn write_files(directory: &Path, files: &Json) {
    for (path, entry) in files.as_object().expect("files") {
        let real = directory.join(path);
        match entry["type"].as_str() {
            Some("dir") => std::fs::create_dir_all(&real).unwrap(),
            _ => {
                std::fs::create_dir_all(real.parent().unwrap()).unwrap();
                let content = base64::engine::general_purpose::STANDARD
                    .decode(
                        entry["content"]
                            .as_str()
                            .expect("content of a recorded file"),
                    )
                    .unwrap();
                std::fs::write(&real, content).unwrap();
            }
        }
    }
    restore_mtimes(directory, files);
}

/// Gives the files and folders that exist the modification times of the recording, folders
/// after their content.
fn restore_mtimes(directory: &Path, files: &Json) {
    let mut entries: Vec<(&String, &Json)> = files.as_object().expect("files").iter().collect();
    entries.sort_by(|a, b| b.0.cmp(a.0));
    for (path, entry) in entries {
        let Some(mtime) = entry["mtime"].as_u64() else {
            continue;
        };
        if let Ok(file) = std::fs::File::open(directory.join(path)) {
            let _ = file.set_modified(UNIX_EPOCH + Duration::from_secs(mtime));
        }
    }
}

/// The files and folders of `fileadmin/` and of the processing folder of the fallback storage
/// as the oracle records them, without modification times.
fn file_system(directory: &Path) -> IndexMap<String, Json> {
    fn walk(directory: &Path, prefix: &str, entries: &mut Vec<(String, Json)>) {
        let Ok(read) = std::fs::read_dir(directory) else {
            return;
        };
        for entry in read.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let relative = format!("{prefix}/{name}");
            let path = entry.path();
            if path.is_dir() {
                entries.push((relative.clone(), serde_json::json!({"type": "dir"})));
                walk(&path, &relative, entries);
            } else {
                let content = std::fs::read(&path).unwrap_or_default();
                let sha1: String = sha1::Sha1::digest(&content)
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect();
                entries.push((
                    relative,
                    serde_json::json!({"type": "file", "size": content.len(), "sha1": sha1}),
                ));
            }
        }
    }
    let mut entries = Vec::new();
    for root in ["fileadmin", "typo3temp/assets/_processed_"] {
        let path = directory.join(root);
        if path.is_dir() {
            entries.push((root.to_string(), serde_json::json!({"type": "dir"})));
            walk(&path, root, &mut entries);
        }
    }
    entries.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    entries.into_iter().collect()
}

/// The recorded entries as [`file_system`] gives them.
fn recorded_file_system(files: &Json) -> IndexMap<String, Json> {
    files
        .as_object()
        .expect("files")
        .iter()
        .map(|(path, entry)| {
            let entry = if entry["type"] == "dir" {
                serde_json::json!({"type": "dir"})
            } else {
                serde_json::json!({"type": "file", "size": entry["size"], "sha1": entry["sha1"]})
            };
            (path.clone(), entry)
        })
        .collect()
}

/// The instance of the oracle's environment with the scenario's database, files and the
/// recorded site configuration.
fn boot(environment: &Json, scenario: &Json, directory: &Path) -> (Instance, Backend) {
    for (identifier, yaml) in environment["sites"].as_object().expect("sites") {
        let site = directory.join("typo3conf/sites").join(identifier);
        std::fs::create_dir_all(&site).unwrap();
        std::fs::write(site.join("config.yaml"), yaml.as_str().unwrap()).unwrap();
    }
    std::fs::create_dir_all(directory.join("typo3temp/var/transient")).unwrap();
    write_files(directory, &scenario["files"]);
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
    // the recording comes from Linux
    backend.case_sensitive_file_system = true;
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
            // the hashes of data with tokens or NEW ids
            (
                "hmac",
                r#"(?:hmac|fieldChangeFuncHash|signature)(?:%5D|[\\":=\]&;quot])*[0-9a-f]{40}"#,
            ),
            // a run of exactly 32 hexadecimal digits
            ("md5", r"[0-9a-f]{32,}"),
            // StringUtility::getUniqueId(): 13 hexadecimal and 9 decimal digits at the end of a
            // run of hexadecimal digits (prefixes like "slug-id" end in hexadecimal letters)
            ("uniqid", r"[0-9a-f]{22,}"),
            ("correlation", r"\$[A-Za-z0-9_-]{32}:"),
        ];
        // the access and inode change times of files (`stat()` in `File::toArray()`) and the
        // times of indexing (`time()` while the request runs)
        let times = Regex::new(
            r#"(\\?"(?:atime|ctime|creation_date|createdAt|tstamp|last_indexed)\\?":)\d+"#,
        )
        .unwrap();
        let mut out = times.replace_all(text, "${1}<time>").into_owned();
        for (kind, pattern) in patterns {
            let regex = Regex::new(pattern).unwrap();
            out = regex
                .replace_all(&out, |captures: &regex::Captures| {
                    let mut value = captures[0].to_string();
                    let mut prefix = String::new();
                    if kind == "md5" && value.len() != 32 {
                        return value;
                    }
                    if kind == "uniqid" {
                        let split = value.len() - 22;
                        if !value[split + 13..].bytes().all(|b| b.is_ascii_digit()) {
                            return value;
                        }
                        prefix = value[..split].to_string();
                        value = value[split..].to_string();
                    }
                    let count = self.seen.len() + 1;
                    let placeholder = self
                        .seen
                        .entry(value)
                        .or_insert_with(|| format!("<{kind}:{count}>"))
                        .clone();
                    format!("{prefix}{placeholder}")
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

/// `htmlspecialchars_decode()`.
fn html_decode(value: &str) -> String {
    value
        .replace("&quot;", "\"")
        .replace("&#039;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// The text of a JSON string without its quotes.
fn json_string(value: &str) -> String {
    serde_json::from_str(&format!("\"{value}\"")).expect("JSON string")
}

type Transform = Box<dyn Fn(&str) -> String>;

/// The placeholders of the oracle from the bodies and redirects of this side:
/// `{requestToken}`, `{token:<path>}`, `{location}`, `{formAction}`, `{popViewId}`,
/// `{linkPopup:<item name>}`, `{rteLink}`, `{tab:<link handler>}`, `{dataUrl}`, `{filterUrl}`.
fn resolve(template: &str, bodies: &[String]) -> String {
    let placeholder = Regex::new(
        r"\{(requestToken|token:[^}]+|location|formAction|popViewId|linkPopup:[^}]+|rteLink|tab:[a-z]+|dataUrl|filterUrl)\}",
    )
    .unwrap();
    placeholder
        .replace_all(template, |captures: &regex::Captures| {
            let name = &captures[1];
            if name == "location" {
                return bodies
                    .iter()
                    .rev()
                    .find_map(|body| {
                        let location = body.rsplit('\n').next().unwrap_or_default();
                        (!location.is_empty()).then(|| location.to_string())
                    })
                    .unwrap_or_default();
            }
            let identity: Transform = Box::new(|value| value.to_string());
            let (pattern, transform): (String, Transform) = if name == "requestToken" {
                (
                    r#"(?:name="__RequestToken" value="|"requestToken":")([^"]*)""#.to_string(),
                    identity,
                )
            } else if name == "formAction" {
                // the edit form, not the search form of an element browser opened since
                (
                    r#"<form\s+action="([^"]*/record/edit[^"]*)"\s+method="post""#.to_string(),
                    Box::new(html_decode),
                )
            } else if name == "popViewId" {
                (r#"name="popViewId" value="([^"]*)""#.to_string(), identity)
            } else if let Some(item_name) = name.strip_prefix("linkPopup:") {
                (
                    format!(
                        r#"href="([^"]*)" data-item-name="{}""#,
                        regex::escape(item_name)
                    ),
                    Box::new(html_decode),
                )
            } else if name == "rteLink" {
                (
                    "&quot;routeUrl&quot;:&quot;(.*?)&quot;".to_string(),
                    Box::new(|value: &str| json_string(&html_decode(value))),
                )
            } else if name == "dataUrl" || name == "filterUrl" {
                (format!(r#""{name}":"([^"]*)""#), Box::new(json_string))
            } else if let Some(handler) = name.strip_prefix("tab:") {
                (
                    format!(r#"<a href="([^"]*act={handler}&amp;[^"]*)"\s+class="nav-link"#),
                    Box::new(html_decode),
                )
            } else {
                (
                    format!(
                        r"{}\?token=([0-9a-f]+)",
                        regex::escape(&name[6..]).replace('/', r"\\?/")
                    ),
                    identity,
                )
            };
            let regex = Regex::new(&pattern).unwrap();
            bodies
                .iter()
                .rev()
                .find_map(|body| regex.captures(body))
                .map(|captures| transform(&captures[1]))
                .unwrap_or_default()
        })
        .into_owned()
}

fn form_body(body: &Json, bodies: &[String]) -> String {
    fn fields(prefix: &str, value: &Json, bodies: &[String], out: &mut Vec<String>) {
        match value {
            Json::Object(object) => {
                for (name, value) in object {
                    let name = resolve(name, bodies);
                    let name = if prefix.is_empty() {
                        name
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
const OBSERVED_TABLES: [(&str, &str, &str); 9] = [
    ("be_sessions", "*", "ses_id"),
    (
        "be_users",
        "uid, username, lastlogin, uc, user_settings",
        "uid",
    ),
    ("sys_log", "*", "uid"),
    ("sys_registry", "*", "uid"),
    ("sys_lockedrecords", "*", "uid"),
    ("sys_history", "*", "uid"),
    ("sys_refindex", "*", "hash"),
    ("tt_content", "*", "uid"),
    ("sys_file", "*", "uid"),
];

/// The markers of the oracle for the file times FAL stores in `sys_file`: the inode change
/// time, the modification time of files written since `start` (on either side); the times of
/// indexing, `time()` while the request runs, become markers as well.
fn mark_file_times(rows: &mut [Json], start: i64) {
    for row in rows {
        if row["creation_date"].as_i64().unwrap_or(0) > 0 {
            row["creation_date"] = Json::from("@ctime");
        }
        if row["modification_date"].as_i64().unwrap_or(0) >= start - 60 {
            row["modification_date"] = Json::from("@mtime");
        }
        for column in ["tstamp", "last_indexed"] {
            if row[column].as_i64().unwrap_or(0) >= start - 60 {
                row[column] = Json::from("@time");
            }
        }
    }
}

/// The observed tables with the markers of [`mark_file_times`].
fn observed_tables(connection: &Connection, start: i64) -> Json {
    Json::Object(
        OBSERVED_TABLES
            .iter()
            .map(|(table, columns, order)| {
                let mut rows = table_rows(connection, table, columns, order);
                if *table == "sys_file" {
                    mark_file_times(&mut rows, start);
                }
                (table.to_string(), Json::Array(rows))
            })
            .collect(),
    )
}

fn real_time() -> i64 {
    std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs() as i64)
}

/// Runs a scenario; the differences found.
fn run_scenario(environment: &Json, name: &str, scenario: &Json, limit: usize) -> Vec<String> {
    let only: Option<usize> = std::env::var("ONLY")
        .ok()
        .and_then(|only| only.parse().ok());
    let filter = std::env::var("COMPARE").ok();
    let directory = TempDir::new().unwrap();
    let replay_start = real_time();
    let recorded_start = scenario["steps"][0]["response"]["globals"]["execTime"]
        .as_i64()
        .unwrap_or(replay_start);
    let start = replay_start.min(recorded_start);
    let (instance, backend) = boot(environment, scenario, directory.path());
    let mut failures = Vec::new();
    let mut jar: IndexMap<String, String> = IndexMap::new();
    let mut bodies: Vec<String> = Vec::new();
    for (index, step) in scenario["steps"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .take(limit)
    {
        let request = &step["request"];
        let template = &request["template"];
        // random values are numbered per request: steps the port does not support yet would
        // shift the numbers of all later requests
        let mut expected_normalizer = Normalizer::default();
        let mut actual_normalizer = Normalizer::default();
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
            Ok(actual) => Some(actual),
            Err(error) => {
                let expected_code = response["exception"]["code"].as_i64();
                if !(expected_code.is_some() && expected_code == Some(error.code())) && selected {
                    failures.push(format!("{name} #{index} {}: {error}", incoming.url));
                }
                bodies.push(String::new());
                None
            }
        };
        if let Some(actual) = actual {
            let actual_header_list = actual_headers(&actual);
            update_jar(&mut jar, &actual_header_list);
            let location = actual.headers.line("location");
            bodies.push(format!("{}\n{location}", actual.body));
            let compare = request["compare"].as_bool().unwrap_or(true) && selected;
            let expected_status = response["status"].as_u64().unwrap() as u16;
            if actual.status != expected_status && selected {
                failures.push(format!(
                    "{name} #{index} {}: status {} instead of {expected_status}",
                    incoming.url, actual.status
                ));
            }
            if compare {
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
                let is_error_page = response.get("exception").is_some();
                let expected =
                    normalize_headers(&recorded_headers(response), &mut expected_normalizer);
                let actual_text = normalize_headers(&actual_header_list, &mut actual_normalizer);
                if expected != actual_text && !is_error_page {
                    failures.push(format!(
                        "{name} #{index} {}: headers\n{actual_text}\ninstead of\n{expected}",
                        incoming.url
                    ));
                }
                let expected_body =
                    expected_normalizer.normalize(response["body"].as_str().unwrap());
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
        }
        // the files: compared, then given the recorded modification times
        let expected_files = recorded_file_system(&step["files"]);
        let actual_files = file_system(directory.path());
        if selected && expected_files != actual_files {
            let differing: Vec<String> = expected_files
                .iter()
                .filter(|(path, entry)| actual_files.get(*path) != Some(entry))
                .map(|(path, entry)| {
                    format!("{path}: {entry} instead of {:?}", actual_files.get(path))
                })
                .chain(
                    actual_files
                        .keys()
                        .filter(|path| !expected_files.contains_key(*path))
                        .map(|path| format!("{path}: not expected")),
                )
                .take(8)
                .collect();
            failures.push(format!(
                "{name} #{index} {}: files\n  {}",
                incoming.url,
                differing.join("\n  ")
            ));
        }
        restore_mtimes(directory.path(), &step["files"]);
        if !selected {
            continue;
        }
        let actual_database = observed_tables(&instance.connection, start);
        for (table, _, _) in OBSERVED_TABLES {
            let mut expected_rows = step["database"][table].clone();
            if table == "sys_file"
                && let Some(rows) = expected_rows.as_array_mut()
            {
                mark_file_times(rows, start);
            }
            let expected_rows = &expected_rows;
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
