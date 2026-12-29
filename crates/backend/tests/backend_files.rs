//! Replays the requests of the backend parts of FAL recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/BackendFilesOracleTest.php`
//! (file storage tree, Filelist module, file commands, clipboard with files, file context menu,
//! file names outside ASCII, downloads, online media with recorded HTTP responses)
//! through the Rust entry point and requires identical responses (status, headers, body byte
//! for byte), database contents and files of `fileadmin/` after every request. Random values
//! are numbered by first appearance on both sides; the request id and the clock are taken from
//! the recording, the modification times of the files are reset to the recorded ones after
//! every request. `SCENARIO=<name>`, `STEPS=<count>`, `ONLY=<index>` (compare one step, replay
//! the others) and `COMPARE=<text>` (compare the steps whose URL contains the text) limit the
//! replay, `DUMP=<directory>` writes differing bodies.

mod common;

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::rc::Rc;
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
use typo3_php::collator::Collator;
use typo3_resource::online_media::{HttpAnswer, HttpClient};

fn fixture(name: &str) -> Json {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    let recording = std::fs::read_to_string(path).expect("fixture exists");
    common::recording(&recording)
}

/// Answers HTTP requests with the responses of the oracle and records their URLs.
#[derive(Debug)]
struct RecordedHttp {
    responses: HashMap<String, Vec<u8>>,
    requested: RefCell<Vec<String>>,
}

impl RecordedHttp {
    fn new(responses: &Json) -> Self {
        let responses = responses.as_object().expect("HTTP responses");
        Self {
            responses: responses
                .iter()
                .map(|(url, body)| (url.clone(), decode(body)))
                .collect(),
            requested: RefCell::default(),
        }
    }
}

impl HttpClient for RecordedHttp {
    fn get(&self, url: &str) -> Result<Option<Vec<u8>>, typo3_resource::Error> {
        self.requested.borrow_mut().push(url.to_string());
        Ok(self.responses.get(url).cloned())
    }

    fn request(&self, _: &str, _: &[(&str, &str)]) -> Result<HttpAnswer, String> {
        unreachable!("only error pages send headers")
    }
}

fn decode(base64: &Json) -> Vec<u8> {
    base64::engine::general_purpose::STANDARD
        .decode(base64.as_str().expect("base64"))
        .expect("valid base64")
}

/// The entries of a downloaded archive as the oracle records them.
fn archive_entries(archive: &[u8]) -> Json {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(archive)).expect("valid archive");
    (0..archive.len())
        .map(|index| {
            let mut entry = archive.by_index(index).expect("entry");
            let mut content = Vec::new();
            entry.read_to_end(&mut content).expect("content");
            let time = entry.last_modified().expect("modification time");
            let days = days_from_civil(time.year().into(), time.month().into(), time.day().into());
            let seconds = i64::from(time.hour()) * 3600
                + i64::from(time.minute()) * 60
                + i64::from(time.second());
            serde_json::json!({
                "name": entry.name().expect("entry name"),
                "mtime": days * 86400 + seconds,
                "content": base64::engine::general_purpose::STANDARD.encode(content),
            })
        })
        .collect()
}

/// Days since 1970-01-01.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let day_of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    year * 365 + year / 4 - year / 100 + year / 400 + day_of_year - 719_468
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

/// The files and folders of `fileadmin/`, of the processing folder of the fallback storage and
/// the previews of online media as the oracle records them, without modification times.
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
    for root in [
        "fileadmin",
        "typo3temp/assets/_processed_",
        "typo3temp/assets/online_media",
    ] {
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
    http: Rc<RecordedHttp>,
) -> (Instance, Backend) {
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
    backend.http_client = Some(http);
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
            ("download-time", r"typo3_download_\d{4}-\d\d-\d\d-\d{6}"),
            ("hint", r#"live-search-hint hint="[^"]*""#),
            ("module-session", r#"s:40:\\"[0-9a-f]{40}\\""#),
            ("correlation", r"0400\$[A-Za-z0-9_-]{32}"),
        ];
        // the access and inode change times of files (`stat()` in `File::toArray()`) and the
        // times of indexing (`time()` while the request runs)
        let times = Regex::new(
            r#"(\\?"(?:atime|ctime|creation_date|createdAt|tstamp|last_indexed)\\?":)\d+"#,
        )
        .unwrap();
        let mut out = times.replace_all(text, "${1}<time>").into_owned();
        // Files a request has written are younger than those of the scenario
        const SCENARIO_FILES: i64 = 1_767_225_600;
        let written = Regex::new(r#"("(?:mtime|modification_date)":)(\d+)"#).unwrap();
        out = written
            .replace_all(&out, |captures: &regex::Captures| {
                match captures[2].parse::<i64>().unwrap() > SCENARIO_FILES {
                    true => format!("{}<written>", &captures[1]),
                    false => captures[0].to_string(),
                }
            })
            .into_owned();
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

/// `{requestToken}`, `{token:<path>}`, `{createdFile}` and `{imageProcess}` from the bodies and
/// redirects of this side.
fn resolve(template: &str, bodies: &[String]) -> String {
    let placeholder =
        Regex::new(r"\{(requestToken|token:[^}]+|createdFile|imageProcess)\}").unwrap();
    placeholder
        .replace_all(template, |captures: &regex::Captures| {
            let pattern = match &captures[1] {
                "requestToken" => {
                    r#"(?:name="__RequestToken" value="|"requestToken":")([^"]*)""#.to_string()
                }
                "createdFile" => r#"^\{"file":([0-9]+)"#.to_string(),
                "imageProcess" => {
                    r"(/typo3/image/process\?token=[0-9a-f]+&(?:amp;)?id=[0-9]+)".to_string()
                }
                name => format!(
                    r"{}\?token=([0-9a-f]+)",
                    regex::escape(&name[6..]).replace('/', r"\\?/")
                ),
            };
            let regex = Regex::new(&pattern).unwrap();
            bodies
                .iter()
                .rev()
                .find_map(|body| regex.captures(body).map(|c| c[1].replace("&amp;", "&")))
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
const OBSERVED_TABLES: [(&str, &str, &str); 10] = [
    ("be_sessions", "*", "ses_id"),
    (
        "be_users",
        "uid, username, lastlogin, uc, user_settings",
        "uid",
    ),
    ("sys_log", "*", "uid"),
    ("sys_registry", "*", "uid"),
    ("sys_file", "*", "uid"),
    ("sys_file_metadata", "*", "uid"),
    ("sys_file_processedfile", "*", "uid"),
    ("sys_filemounts", "*", "uid"),
    ("sys_history", "*", "uid"),
    ("sys_refindex", "*", "hash"),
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

/// Gives files indexed by a request the recorded modification time, which the checksums of their
/// processed files depend on.
fn restore_indexed_mtimes(connection: &Connection, files: &Json, start: i64) {
    for row in table_rows(
        connection,
        "sys_file",
        "uid, identifier, modification_date",
        "uid",
    ) {
        let path = format!(
            "fileadmin{}",
            row["identifier"].as_str().unwrap_or_default()
        );
        let Some(mtime) = files[path.as_str()]["mtime"].as_i64() else {
            continue;
        };
        if row["modification_date"].as_i64().unwrap_or(0) < start - 60 {
            continue;
        }
        connection
            .update(
                "sys_file",
                &Row::from_iter([("modification_date".to_string(), mtime.into())]),
                &Row::from_iter([("uid".to_string(), row["uid"].as_i64().unwrap().into())]),
            )
            .unwrap();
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
            std::fs::write(&real, file["content"].as_str().unwrap()).unwrap();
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
    http: &Json,
    name: &str,
    scenario: &Json,
    limit: usize,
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
    let http = Rc::new(RecordedHttp::new(http));
    let (instance, backend) = boot(environment, scenario, directory.path(), http.clone());
    let mut failures = Vec::new();
    let mut jar: IndexMap<String, String> = IndexMap::new();
    let mut bodies: Vec<String> = Vec::new();
    let mut previous_files = scenario["files"].clone();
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
                bodies.push(String::new());
                None
            }
        };
        let requested = Json::from(http.requested.take());
        if requested != step["requestedUrls"] && selected {
            failures.push(format!(
                "{name} #{index} {}: requested {requested} instead of {}",
                incoming.url, step["requestedUrls"]
            ));
        }
        if let Some(actual) = actual {
            let archive = actual.binary_body.as_deref().map(archive_entries);
            if archive.as_ref() != response.get("archive") && selected {
                failures.push(format!(
                    "{name} #{index} {}: archive {archive:?} instead of {:?}",
                    incoming.url,
                    response.get("archive")
                ));
            }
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
                    &step["files"],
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
        previous_files = step["files"].clone();
        let mut actual_database = observed_tables(&instance.connection, start);
        if name == "svg files" {
            // The oracle has no checksums there: they hash the time the sanitized file has been written
            let rows = actual_database["sys_file_processedfile"].as_array_mut();
            for row in rows.into_iter().flatten() {
                row["checksum"] = "@checksum".into();
            }
        }
        restore_indexed_mtimes(&instance.connection, &step["files"], start);
        if !selected {
            continue;
        }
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

/// `\Collator` in the languages of the backend.
#[test]
fn collates_like_icu() {
    let fixture = fixture("backend-files.json");
    let mut failures = Vec::new();
    for case in fixture["environment"]["collations"].as_array().unwrap() {
        let locale = case["locale"].as_str().unwrap();
        let numeric = case["numeric"].as_bool().unwrap();
        let collator = Collator::new(locale, numeric);
        let sorted: Vec<&str> = case["sorted"]
            .as_array()
            .unwrap()
            .iter()
            .map(|text| text.as_str().unwrap())
            .collect();
        for (pair, expected) in sorted
            .windows(2)
            .zip(case["comparisons"].as_array().unwrap())
        {
            if pair.iter().any(|text| !collator.supports(text)) {
                continue;
            }
            let actual = collator.compare(pair[0], pair[1]) as i64;
            if actual != expected.as_i64().unwrap() {
                failures.push(format!(
                    "{locale} (numeric: {numeric}): {pair:?} {actual} instead of {expected}"
                ));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} differences:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn replays_recorded_requests() {
    replay("backend-files.json");
}

/// Recorded with `SvgFilesOracleTest.php`.
#[test]
fn replays_svg_files() {
    replay("svg-files.json");
}

fn replay(name: &str) {
    let fixture = fixture(name);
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
        failures.extend(run_scenario(
            environment,
            &fixture["http"],
            name,
            scenario,
            limit,
        ));
    }
    assert!(
        failures.is_empty(),
        "{} differences in {} scenarios ({steps} requests):\n{}",
        failures.len(),
        scenarios.len(),
        failures.join("\n\n")
    );
}

/// TYPO3 can clean SVG files in every encoding of libxml2. Those this port cannot read are refused, and nothing of
/// them stays, not even of a file that is edited.
#[test]
fn svg_files_that_cannot_be_cleaned_are_refused() {
    let mut fixture = fixture("svg-files.json");
    let svg = "<?xml version=\"1.0\" encoding=\"windows-1252\"?><svg xmlns=\"http://www.w3.org/2000/svg\"><script/></svg>";
    let mut scenario = fixture["scenarios"]["svg files"].take();
    let steps = scenario["steps"].as_array_mut().unwrap();
    let edits =
        |step: &&mut Json| !step["request"]["template"]["body"]["data"]["editfile"].is_null();
    let edited = steps.iter_mut().find(edits).unwrap();
    edited["request"]["template"]["body"]["data"]["editfile"][0]["data"] = svg.into();
    let mut edited = edited.take();
    edited["request"]["body"] = Json::Null;
    steps[5]["request"]["files"]["upload_1"]["content"] = svg.into();
    steps[5]["request"]["files"]["upload_1"]["size"] = svg.len().into();
    steps.truncate(6);
    steps.push(edited);
    let environment = &fixture["environment"];
    let differences = run_scenario(environment, &fixture["http"], "svg files", &scenario, 9);
    let has = |step: usize, what: &str| {
        let step = format!("svg files #{step} ");
        differences
            .iter()
            .any(|difference| difference.starts_with(&step) && difference.contains(what))
    };
    assert!(
        has(5, "cannot be sanitized: SVG documents in windows-1252"),
        "{differences:#?}"
    );
    assert!(!has(5, "not supported by the Rust port") && !has(6, "not supported by the Rust port"));
    // The edited file keeps the clean content of its upload
    let clean = "fileadmin/user_upload/clean.svg";
    let clean = &scenario["steps"][5]["files"][clean]["sha1"];
    let kept = format!("\"sha1\": String({clean})");
    assert!(has(6, &kept), "{differences:#?}");
}
