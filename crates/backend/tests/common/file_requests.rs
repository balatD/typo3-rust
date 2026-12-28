//! The replay of recordings of `FormEngineFilesOracleTest` and `CaminoOracleTest`: requires
//! identical responses (status, headers, body byte for byte), database contents and files of
//! `fileadmin/` after every request. Random values are numbered per request by first appearance
//! on both sides; the request id and the clock are taken from the recording, the modification
//! times of the files are reset to the recorded ones after every request. A step without a table
//! or without files left them unchanged. `SCENARIO=<name>`, `STEPS=<count>`, `ONLY=<index>`
//! (compare one step, replay the others) and `COMPARE=<text>` (compare the steps whose URL
//! contains the text) limit the replay, `DUMP=<directory>` writes differing bodies.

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

#[path = "../../../database/tests/services/recordings.rs"]
mod recordings;
#[path = "../../../database/tests/services/mod.rs"]
mod services;

use services::{Databases, Server, TestDatabase};

/// Sets the instance up further, for example with the Rust code of an extension.
pub type Prepare<'a> = &'a (dyn Fn(&Json, &mut Instance) + Sync);

fn fixture_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn fixture(name: &str) -> Json {
    let recording = std::fs::read_to_string(fixture_path(name)).expect("fixture exists");
    super::common::recording(&recording)
}

fn repository_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repository root")
}

/// The database of a scenario: in memory, or one of the databases of the recording on a
/// server, which goes back to them with the returned value.
fn database(
    environment: &Json,
    scenario: &Json,
    databases: Option<&Databases>,
) -> (Connection, Option<TestDatabase>) {
    let (connection, own) = match databases {
        Some(databases) => {
            let (connection, own) = databases.open();
            (connection, Some(own))
        }
        None => {
            let connection = Connection::open_in_memory().expect("SQLite");
            for statement in environment["schema"].as_array().expect("schema") {
                connection
                    .execute_batch(statement.as_str().expect("statement"))
                    .expect("schema statement");
            }
            (connection, None)
        }
    };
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
    (connection, own)
}

/// Writes the recorded files of the instance and gives them their recorded modification times.
fn write_files(directory: &Path, files: &Json) {
    for (path, entry) in files.as_object().expect("files") {
        let real = directory.join(path);
        match entry["type"].as_str() {
            Some("dir") => std::fs::create_dir_all(&real).unwrap(),
            _ => {
                std::fs::create_dir_all(real.parent().unwrap()).unwrap();
                let content = match entry["source"].as_str() {
                    Some(source) => std::fs::read(repository_root().join(source)).unwrap(),
                    None => base64::engine::general_purpose::STANDARD
                        .decode(
                            entry["content"]
                                .as_str()
                                .expect("content of a recorded file"),
                        )
                        .unwrap(),
                };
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

/// The folders the oracles record; the last one is an extension an instance has a copy of.
const ROOTS: [&str; 3] = [
    "fileadmin",
    "typo3temp/assets/_processed_",
    "typo3conf/ext/form_writable",
];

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
            if !path.exists() {
                // a symbolic link to a deleted file
                continue;
            }
            if path.is_dir() && path.is_symlink() {
                entries.push((relative, serde_json::json!({"type": "dir"})));
            } else if path.is_dir() {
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
    for root in ROOTS {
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
fn boot(
    environment: &Json,
    scenario: &Json,
    directory: &Path,
    prepare: Prepare<'_>,
    databases: Option<&Databases>,
) -> (Option<TestDatabase>, Instance, Backend) {
    let site = directory
        .join("typo3conf/sites")
        .join(environment["site"].as_str().expect("site"));
    std::fs::create_dir_all(&site).unwrap();
    for (file, content) in scenario["site"].as_object().expect("site files") {
        std::fs::write(site.join(file), content.as_str().unwrap()).unwrap();
    }
    std::fs::create_dir_all(directory.join("typo3temp/var/transient")).unwrap();
    write_files(directory, &scenario["files"]);
    // Symbolic links by their path, after the files they lead to
    for (path, target) in environment["links"].as_object().into_iter().flatten() {
        let path = directory.join(path);
        let _ = std::fs::remove_dir(&path).or_else(|_| std::fs::remove_file(&path));
        std::os::unix::fs::symlink(target.as_str().unwrap(), path).unwrap();
    }
    let environment = environment.clone();
    let (connection, own) = database(&environment, scenario, databases);
    let (instance, mut backend) =
        configurations(&environment, &repository_root(), directory, connection, 0);
    // the oracle runs on the command line: flash messages are plain text
    backend.cli = true;
    // the recording comes from Linux
    backend.case_sensitive_file_system = true;
    let mut instance = Instance::boot(instance).expect("instance boots");
    prepare(&environment, &mut instance);
    let backend = Backend::boot(&instance, backend).expect("backend boots");
    (own, instance, backend)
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

type Transform = Box<dyn Fn(&str) -> String>;

/// The placeholders of the oracle from the bodies and redirects of this side:
/// `{requestToken}`, `{token:<path>}`, `{location}`, `{formAction}`, `{popViewId}`,
/// `{slugSignature}`, `{new:<table>}`, `{context:<object group>}`, `{imageManipulation:<key>}`, `{imageProcess}`.
fn resolve(template: &str, bodies: &[String]) -> String {
    let placeholder = Regex::new(
        r"\{(requestToken|token:[^}]+|location|formAction|popViewId|slugSignature|new:[a-z_]+|context:[^}]+|imageManipulation:[a-z]+|imageProcess)\}",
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
            } else if name == "slugSignature" {
                (
                    r#""signature":"([0-9a-f]{40})","command":""#.to_string(),
                    identity,
                )
            } else if let Some(table) = name.strip_prefix("new:") {
                (
                    format!(r"data\[{}\]\[(NEW[0-9a-zA-Z]+)\]", regex::escape(table)),
                    identity,
                )
            } else if let Some(group) = name.strip_prefix("context:") {
                // `JSON.stringify()` of the context in `TYPO3.settings.FormEngineInline`
                (
                    format!(
                        r#""{}":\{{(?:"min"|"top"):.*?"context":(\{{"config":"(?:[^"\\]|\\.)*","hmac":"[0-9a-f]+"\}})"#,
                        regex::escape(group).replace(r"\~", "NEW[0-9a-zA-Z]+")
                    ),
                    Box::new(|value: &str| {
                        serde_json::to_string(&serde_json::from_str::<Json>(value).unwrap())
                            .unwrap()
                    }),
                )
            } else if let Some(key) = name.strip_prefix("imageManipulation:") {
                let key = key.to_string();
                (
                    r#"data-payload="([^"]*)""#.to_string(),
                    Box::new(move |value: &str| {
                        serde_json::from_str::<Json>(&html_decode(value)).unwrap()[key.as_str()]
                            .as_str()
                            .unwrap_or_default()
                            .to_string()
                    }),
                )
            } else if name == "imageProcess" {
                (
                    r"(\\?/typo3\\?/image\\?/process\?token=[0-9a-f]+&(?:amp;)?id=[0-9]+)"
                        .to_string(),
                    Box::new(|value: &str| value.replace("\\/", "/").replace("&amp;", "&")),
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
            for body in bodies.iter().rev() {
                // the HTML of FormEngine's AJAX responses is the `data` of their JSON
                let data =
                    serde_json::from_str::<Json>(body.split('\n').next().unwrap_or_default())
                        .ok()
                        .and_then(|json| json["data"].as_str().map(str::to_string));
                for text in std::iter::once(body.as_str()).chain(data.as_deref()) {
                    if let Some(captures) = regex.captures(text) {
                        return transform(&captures[1]);
                    }
                }
            }
            String::new()
        })
        .into_owned()
}

/// `{formDefinition:<operations>}` of `FormEditorOracleTest`: the definition of the latest response after
/// the operations, a list of [path, value], [path, null, path of the value] or [path].
fn form_definition(placeholder: &str, bodies: &[String]) -> String {
    let operations = placeholder.strip_prefix("{formDefinition:").unwrap();
    let operations = base64::engine::general_purpose::STANDARD
        .decode(operations.strip_suffix('}').unwrap())
        .unwrap();
    let operations: Json = serde_json::from_slice(&operations).unwrap();
    let start = "\"formDefinition\":";
    let mut found = bodies.iter().rev().filter_map(|body| {
        let position = body.find(&format!("{start}{{"))?;
        let text = &body[position + start.len()..];
        serde_json::Deserializer::from_str(text).into_iter().next()
    });
    let Some(mut definition) = found.next().map(Result::<Json, _>::unwrap) else {
        return String::new();
    };
    let key = |segment: &Json| match segment {
        Json::String(name) => name.clone(),
        other => other.to_string(),
    };
    for operation in operations.as_array().unwrap() {
        let path: Vec<String> = operation[0].as_array().unwrap().iter().map(key).collect();
        let source = operation.get(2).and_then(Json::as_array);
        let copy = source.map(|source| {
            let pointer: String = source
                .iter()
                .map(|name| format!("/{}", key(name)))
                .collect();
            definition.pointer(&pointer).unwrap().clone()
        });
        let (last, path) = path.split_last().unwrap();
        let mut pointer = &mut definition;
        for segment in path {
            pointer = match pointer {
                Json::Array(list) => &mut list[segment.parse::<usize>().unwrap()],
                other => &mut other[segment.as_str()],
            };
        }
        match (copy.as_ref().or(operation.get(1)), pointer) {
            (Some(value), Json::Array(list)) => {
                let index: usize = last.parse().unwrap();
                match index < list.len() {
                    true => list[index] = value.clone(),
                    // as PHP does: a list, or an array with the key
                    false if index == list.len() => list.push(value.clone()),
                    false => panic!("{placeholder}: no index {index}"),
                }
            }
            (Some(value), pointer) => pointer[last.as_str()] = value.clone(),
            (None, pointer @ Json::Array(_)) => {
                // PHP keeps the keys of the others, so that only the start of a list stays a list
                let index: usize = last.parse().unwrap();
                let list = pointer.as_array_mut().unwrap();
                list.remove(index);
                if index < list.len() {
                    let keys = (0..=list.len()).filter(|key| *key != index);
                    let entries = keys.map(|key| key.to_string()).zip(std::mem::take(list));
                    *pointer = Json::Object(entries.collect());
                }
            }
            (None, pointer) => {
                pointer.as_object_mut().unwrap().shift_remove(last);
            }
        }
    }
    definition.to_string()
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
                let value = match other.as_str().unwrap_or_default() {
                    text if text.starts_with("{formDefinition:") => form_definition(text, bodies),
                    text => resolve(text, bodies),
                };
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

/// The pages in the page cache.
fn cached_pages(instance: &Instance) -> Json {
    let entries = instance.page_cache.entries();
    let tags = entries.iter().flat_map(|entry| &entry.tags);
    let pages = tags.filter(|tag| tag.starts_with("pageId_"));
    let pages: std::collections::BTreeSet<&String> = pages.collect();
    serde_json::json!(pages)
}

/// The columns and the order the oracle reads a table with.
fn observation(table: &str) -> (&'static str, &'static str) {
    match table {
        "be_sessions" => ("*", "ses_id"),
        "be_users" => ("uid, username, lastlogin, uc, user_settings", "uid"),
        "sys_refindex" => ("*", "hash"),
        _ => ("*", "uid"),
    }
}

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

/// `date('Y-m-d', $timestamp)` in UTC.
fn ymd(timestamp: i64) -> String {
    let days = timestamp.div_euclid(86400);
    // civil_from_days
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

/// Files a request wrote (copies) have the time of the request: in the JSON of the response
/// their modification time (`mtime`, `modification_date`, `date`) becomes a marker on both
/// sides, the recorded one in the expected body, the one on disk in the actual body.
fn mark_new_file_times(
    expected: &str,
    actual: &str,
    previous: &Json,
    files: &Json,
    directory: &Path,
) -> (String, String) {
    let mut expected = expected.to_string();
    let mut actual = actual.to_string();
    for (path, entry) in files.as_object().into_iter().flatten() {
        if entry["type"] != "file" || previous.get(path).is_some() {
            continue;
        }
        let Some(recorded) = entry["mtime"].as_i64() else {
            continue;
        };
        let Some(written) = std::fs::metadata(directory.join(path))
            .ok()
            .and_then(|metadata| metadata.modified().ok())
            .and_then(|modified| modified.duration_since(UNIX_EPOCH).ok())
            .map(|elapsed| elapsed.as_secs() as i64)
        else {
            continue;
        };
        for (text, time) in [(&mut expected, recorded), (&mut actual, written)] {
            for key in ["mtime", "modification_date"] {
                *text = text.replace(
                    &format!("\"{key}\":{time}"),
                    &format!("\"{key}\":\"<new-file-time>\""),
                );
            }
            *text = text.replace(
                &format!("\"date\":\"{}\"", ymd(time)),
                "\"date\":\"<new-file-date>\"",
            );
        }
    }
    (expected, actual)
}

fn real_time() -> i64 {
    std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs() as i64)
}

/// The uploaded files of a step, written like the oracle wrote them.
fn uploaded_files(
    request: &Json,
    directory: &Path,
    mtime: u64,
) -> Vec<(String, typo3_resource::UploadedFile)> {
    request["files"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(field, file)| {
            let path = file["path"].as_str().unwrap().to_string();
            let real = directory.join(path.strip_prefix("/instance/").unwrap_or(&path));
            std::fs::create_dir_all(real.parent().unwrap()).unwrap();
            let content = base64::engine::general_purpose::STANDARD
                .decode(file["content"].as_str().unwrap())
                .unwrap();
            std::fs::write(&real, content).unwrap();
            std::fs::File::open(&real)
                .unwrap()
                .set_modified(UNIX_EPOCH + Duration::from_secs(mtime))
                .unwrap();
            (
                field.clone(),
                typo3_resource::UploadedFile {
                    temporary_path: path,
                    size: file["size"].as_i64().unwrap(),
                    error: 0,
                    client_filename: file["name"].as_str().unwrap().to_string(),
                    client_media_type: file["type"].as_str().unwrap().to_string(),
                    is_array: false,
                },
            )
        })
        .collect()
}

/// Runs a scenario; the differences found.
fn run_scenario(
    environment: &Json,
    name: &str,
    scenario: &Json,
    limit: usize,
    prepare: Prepare<'_>,
    databases: Option<&Databases>,
) -> Vec<String> {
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
    let mtime = environment["mtime"].as_u64().unwrap();
    // declared before the instance, so that the database is dropped after its connection
    let (_database, instance, backend) =
        boot(environment, scenario, directory.path(), prepare, databases);
    let mut failures = Vec::new();
    let mut jar: IndexMap<String, String> = IndexMap::new();
    let mut bodies: Vec<String> = Vec::new();
    let mut previous_files = scenario["files"].clone();
    let mut database = serde_json::Map::new();
    for (index, step) in scenario["steps"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .take(limit)
    {
        let request = &step["request"];
        let files = step.get("files").unwrap_or(&previous_files).clone();
        for (table, rows) in step["database"].as_object().into_iter().flatten() {
            database.insert(table.clone(), rows.clone());
        }
        let template = &request["template"];
        for statement in request["sql"].as_array().into_iter().flatten() {
            instance
                .connection
                .execute_batch(statement.as_str().unwrap())
                .expect("statement of the step");
        }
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
            uploaded_files: uploaded_files(request, directory.path(), mtime),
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
                // The place of a call in PHP
                let expected = response["exception"]["message"].as_str();
                let expected = expected.and_then(|message| message.split(", called in ").next());
                if environment["exactMessages"] == Json::Bool(true)
                    && selected
                    && expected.is_some_and(|expected| !error.to_string().contains(expected))
                {
                    failures.push(format!(
                        "{name} #{index} {}: message {error}\n  expected: {}",
                        incoming.url,
                        expected.unwrap_or_default()
                    ));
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
                let (expected_raw, actual_raw) = mark_new_file_times(
                    response["body"].as_str().unwrap(),
                    &actual.body,
                    &previous_files,
                    &files,
                    directory.path(),
                );
                let expected_body = expected_normalizer.normalize(&expected_raw);
                let actual_body = actual_normalizer.normalize(&actual_raw);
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
        let expected_files = recorded_file_system(&files);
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
        restore_mtimes(directory.path(), &files);
        previous_files = files;
        if !selected {
            continue;
        }
        for (table, expected_rows) in &database {
            if table == "cachedPages" {
                let actual = cached_pages(&instance);
                if *expected_rows != actual {
                    failures.push(format!(
                        "{name} #{index} {}: cached pages {actual} instead of {expected_rows}",
                        incoming.url
                    ));
                }
                continue;
            }
            let (columns, order) = observation(table);
            let mut expected_rows = expected_rows.as_array().unwrap().clone();
            let mut actual_rows = table_rows(&instance.connection, table, columns, order);
            if table == "sys_file" {
                mark_file_times(&mut expected_rows, start);
                mark_file_times(&mut actual_rows, start);
            }
            let expected_rows = &Json::Array(expected_rows);
            let actual_rows = &Json::Array(actual_rows);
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

/// How many scenarios run at the same time.
const THREADS: usize = 4;

#[allow(dead_code)]
pub fn replay(name: &str) {
    replay_with(name, &|_, _| ());
}

#[allow(dead_code)]
pub fn replay_with(name: &str, prepare: Prepare<'_>) {
    let fixture = fixture(name);
    let servers = services::selected();
    let names: Vec<String> = servers.iter().map(|server| server.name()).collect();
    let names = names.iter().map(String::as_str);
    let replay = |recording: &Json| {
        let server = recording["environment"]["server"].as_str();
        let server = server.and_then(|name| servers.iter().find(|server| server.name() == name));
        differences(server.copied(), recording, prepare)
    };
    let failures = recordings::replayed(&fixture_path(name), &fixture, names, replay);
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

/// Replays a recording on SQLite or on a server; what differs, as the message of the failure.
fn differences(
    server: Option<&'static Server>,
    fixture: &Json,
    prepare: Prepare<'_>,
) -> Option<String> {
    let environment = &fixture["environment"];
    let schema = environment["schema"].as_array().into_iter().flatten();
    let schema = schema.map(|statement| statement.as_str().expect("statement").to_string());
    let databases = server.map(|server| server.databases(schema.collect()));
    let databases = databases.as_ref();
    let filter = std::env::var("SCENARIO").ok();
    let limit = std::env::var("STEPS")
        .ok()
        .and_then(|steps| steps.parse().ok())
        .unwrap_or(usize::MAX);
    let scenarios: Vec<(&String, &Json)> = fixture["scenarios"]
        .as_object()
        .unwrap()
        .iter()
        .filter(|(name, _)| filter.as_deref().is_none_or(|filter| *name == filter))
        .collect();
    let steps: usize = scenarios
        .iter()
        .map(|(_, scenario)| scenario["steps"].as_array().unwrap().len().min(limit))
        .sum();
    let next = &std::sync::atomic::AtomicUsize::new(0);
    let failures: Vec<String> = std::thread::scope(|scope| {
        let scenarios = &scenarios;
        let threads: Vec<_> = (0..THREADS.min(scenarios.len()))
            .map(|_| {
                scope.spawn(move || {
                    let mut failures = Vec::new();
                    while let Some((name, scenario)) =
                        scenarios.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                    {
                        failures.extend(run_scenario(
                            environment,
                            name,
                            scenario,
                            limit,
                            prepare,
                            databases,
                        ));
                    }
                    failures
                })
            })
            .collect();
        threads
            .into_iter()
            .flat_map(|thread| thread.join().expect("scenario"))
            .collect()
    });
    if failures.is_empty() {
        return None;
    }
    Some(format!(
        "{}{} differences in {} scenarios ({steps} requests):\n{}",
        server.map_or_else(String::new, |server| format!("on {}: ", server.name())),
        failures.len(),
        scenarios.len(),
        failures.join("\n\n")
    ))
}
