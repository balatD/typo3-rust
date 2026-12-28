//! The replay of recordings of `BackendModulesOracleTest`: requires identical responses (status,
//! headers, body byte for byte) and database changes. Random values are numbered by first
//! appearance on both sides; the request id and the clock are taken from the recording.
//! `SCENARIO=<name>`, `STEPS=<count>` and `ONLY=<index>` (compare one step, replay the others)
//! and `COMPARE=<text>` (compare the steps whose URL contains the text) limit the replay,
//! `DUMP=<directory>` writes differing bodies.

use std::path::{Path, PathBuf};

use crate::uploads;
use indexmap::IndexMap;
use regex::Regex;
use serde_json::Value as Json;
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

pub type Prepare<'a> = &'a (dyn Fn(&Json, &mut Instance) + Sync);

fn fixture_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

pub fn fixture(name: &str) -> Json {
    let path = fixture_path(name);
    let recording = std::fs::read_to_string(path).expect("fixture exists");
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
        // PostgreSQL reads a text with a backslash as another value
        let info = connection.table_info(table).expect("table");
        let is_postgres = connection.platform() == typo3_database::Platform::PostgreSql;
        let is_binary = |column: &str| {
            is_postgres && info.column_type(column) == Some(typo3_database::ColumnType::Blob)
        };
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
                        Json::String(s) if is_binary(column) => {
                            DatabaseValue::Blob(s.clone().into_bytes())
                        }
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

/// The instance of the oracle's environment with the scenario's database and the recorded
/// site configuration.
fn boot(
    environment: &Json,
    name: &str,
    scenario: &Json,
    directory: &Path,
    prepare: Prepare<'_>,
    databases: Option<&Databases>,
) -> (Option<TestDatabase>, Instance, Backend) {
    for (identifier, yaml) in environment["sites"].as_object().expect("sites") {
        let site = directory.join("typo3conf/sites").join(identifier);
        std::fs::create_dir_all(&site).unwrap();
        std::fs::write(site.join("config.yaml"), yaml.as_str().unwrap()).unwrap();
    }
    write_site_files(environment, name, scenario, &directory.join(SITES));
    std::fs::create_dir_all(directory.join("typo3temp")).unwrap();
    for (file, content) in environment["files"].as_object().into_iter().flatten() {
        let path = directory.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let content = content.as_str().unwrap();
        match content.strip_prefix('@') {
            Some(source) => std::fs::write(
                &path,
                std::fs::read(repository_root().join(source)).unwrap(),
            ),
            None => std::fs::write(&path, content),
        }
        .unwrap();
        let own_time = environment["fileTimes"][file].as_u64();
        if let Some(mtime) = own_time.or(environment["mtime"].as_u64()) {
            let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(mtime);
            let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
            file.set_modified(time).unwrap();
        }
    }
    for (link, target) in environment["links"].as_object().into_iter().flatten() {
        let link = directory.join(link);
        std::os::unix::fs::symlink(target.as_str().unwrap(), link).unwrap();
    }
    // Folders last: every file in them has changed their time
    for (folder, time) in environment["folderTimes"].as_object().into_iter().flatten() {
        let time = std::time::Duration::from_secs(time.as_u64().unwrap());
        let folder = std::fs::File::open(directory.join(folder)).unwrap();
        folder.set_modified(std::time::UNIX_EPOCH + time).unwrap();
    }
    let mut environment = environment.clone();
    if scenario["configuration"].is_object() {
        typo3_backend::snapshot::replace_recursive(
            &mut environment["confVars"],
            &scenario["configuration"],
        );
    }
    let (connection, own) = database(&environment, scenario, databases);
    let (mut instance, mut backend) =
        configurations(&environment, &repository_root(), directory, connection, 0);
    instance.env = environment["env"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, value)| (name.clone(), value.as_str().unwrap().to_string()))
        .collect();
    // the oracle runs on the command line: flash messages are plain text
    backend.cli = environment["cli"].as_bool().unwrap_or(true);
    let mut instance = Instance::boot(instance).expect("instance boots");
    prepare(&environment, &mut instance);
    let backend = Backend::boot(&instance, backend).expect("backend boots");
    (own, instance, backend)
}

const SITES: &str = "typo3conf/sites";

/// The mails since the last request, as the transport "mbox" writes them.
fn received_mails(environment: &Json, directory: &Path) -> String {
    let file = environment["confVars"]["MAIL"]["transport_mbox_file"].as_str();
    let Some(file) = file.and_then(|file| file.strip_prefix("/instance/")) else {
        return String::new();
    };
    let file = directory.join(file);
    let mails = std::fs::read_to_string(&file).unwrap_or_default();
    let _ = std::fs::remove_file(file);
    mails
}

/// `quoted_printable_decode()`.
fn decode_mails(mails: &str) -> String {
    let text = mails.replace("=\r\n", "");
    let escape = regex::bytes::Regex::new("=([0-9A-F]{2})").unwrap();
    let decoded = escape.replace_all(text.as_bytes(), |found: &regex::bytes::Captures| {
        let digits = std::str::from_utf8(&found[1]).unwrap();
        vec![u8::from_str_radix(digits, 16).unwrap()]
    });
    // The boundary of a mail may look like an escape
    String::from_utf8_lossy(&decoded).into_owned()
}

/// Mails without their random parts and the time, but with the positions of the soft line breaks.
fn comparable_mails(mails: &str) -> String {
    let boundaries = Regex::new(r"boundary=([A-Za-z0-9_-]{8})\r\n").unwrap();
    let boundaries: Vec<String> = boundaries
        .captures_iter(mails)
        .map(|found| found[1].to_string())
        .collect();
    let mut text = mails.to_string();
    for boundary in boundaries {
        text = text.replace(&boundary, "boundary");
    }
    let breaks: Vec<usize> = text.match_indices("=\r\n").map(|(at, _)| at).collect();
    let text = decode_mails(&text);
    let random = Regex::new(r"(?m)^(Message-ID: <)[0-9a-f]{32}|^(Date: ).*").unwrap();
    let text = random.replace_all(&text, "$1$2…");
    // The version of the logos in the checkout is its modification time.
    let logo = Regex::new(r"(/Images/typo3_[a-z]+\.svg\?)[0-9]+").unwrap();
    format!("{}{breaks:?}", logo.replace_all(&text, "$1…"))
}

/// The files below `typo3conf/sites` a recording with `siteFiles` starts with: those after its
/// first request, the login form.
fn write_site_files(environment: &Json, name: &str, scenario: &Json, sites: &Path) {
    let files = &scenario["steps"][0]["database"]["siteFiles"];
    for (path, content) in files.as_object().into_iter().flatten() {
        let file = sites.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, content.as_str().unwrap()).unwrap();
    }
    for path in environment["readOnlySiteFiles"][name]
        .as_array()
        .into_iter()
        .flatten()
    {
        let file = sites.join(path.as_str().unwrap());
        let mut permissions = std::fs::metadata(&file).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(file, permissions).unwrap();
    }
}

/// The content of the files below `typo3conf/sites` by their path.
fn site_files(sites: &Path) -> Json {
    fn walk(directory: &Path, prefix: &str, files: &mut std::collections::BTreeMap<String, Json>) {
        for entry in std::fs::read_dir(directory).unwrap().flatten() {
            let path = entry.path();
            let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
            if path.is_dir() {
                walk(&path, &format!("{name}/"), files);
            } else {
                files.insert(name, std::fs::read_to_string(&path).unwrap().into());
            }
        }
    }
    let mut files = std::collections::BTreeMap::new();
    walk(sites, "", &mut files);
    Json::Object(files.into_iter().collect())
}

/// Numbers random values by first appearance.
#[derive(Default)]
struct Normalizer {
    seen: IndexMap<String, String>,
    /// Whether `NEW…` ids, and the signatures of data with ids or tokens, are random values too.
    unique_ids: bool,
}

impl Normalizer {
    fn normalize(&mut self, text: &str) -> String {
        let patterns = [
            ("reset-token", r"\bt=[0-9a-f]{96}"),
            ("mfa-secret", r"\b[A-Z2-7]{32}\b"),
            ("recovery-codes", r"\b\d{8}(?:(?:\s|\\n)\d{8}){7}\b"),
            // QR codes with a secret
            (
                "qr-code",
                r#"fill-rule=\\?"evenodd\\?" d=\\?"[MLZ0-9 ]{2000,}"#,
            ),
            ("jwt", r"eyJ[A-Za-z0-9_-]*\.[A-Za-z0-9_-]*\.[A-Za-z0-9_-]*"),
            ("nonce", r"(?:__Secure-)?typo3nonce_[A-Za-z0-9_-]{22}"),
            (
                "argon2",
                r"\$argon2id?\$v=19\$m=\d+,t=\d+,p=\d+\$(?:\\*[A-Za-z0-9+/])+\$(?:\\*[A-Za-z0-9+/])+",
            ),
            ("bcrypt", r"\$2[abxy]\$\d\d\$[./A-Za-z0-9]{53}"),
            ("hex", r"[0-9a-f]{64}"),
            ("correlation", r"\d{4}\$[A-Za-z0-9_-]{32}:"),
            ("request-hash", r"requestHash=[0-9a-f]{40}"),
            ("request-time", r"requestTime=\d+"),
            ("hint", r#"live-search-hint hint="[^"]*""#),
            ("module-session", r#"(?:s:40:\\|":)"[0-9a-f]{40}\\?""#),
            ("claim", r"claim=[0-9a-f]{40}"),
            ("claim-id", r#"[0-9a-f]{40}\\""#),
            (
                "uuid",
                r"[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}",
            ),
            (
                "password",
                r#"^\{"success":true,"password":"(?:[^"\\]|\\.)*""#,
            ),
            // the ctime of a file, which nobody can set
            ("created", r#""createdAt":\d+"#),
        ];
        // The serialized arguments of Extbase forms hold the token of the route.
        let arguments = Regex::new(r#"value="(YT[A-Za-z0-9+/=]+)([0-9a-f]{64}")"#).unwrap();
        let mut out = arguments
            .replace_all(text, |captures: &regex::Captures| {
                let decoded = typo3_php::base64::base64_decode(captures[1].as_bytes());
                format!(
                    "value=\"{}{}",
                    String::from_utf8_lossy(&decoded),
                    &captures[2]
                )
            })
            .into_owned();
        // StringUtility::getUniqueId(): 13 hexadecimal and 9 decimal digits at the end of a run
        // of hexadecimal digits (prefixes like "slug-id" end in hexadecimal letters)
        let unique = Regex::new(r"\b[0-9a-f]*?([0-9a-f]{13}[0-9]{9})\b").unwrap();
        out = unique
            .replace_all(&out, |captures: &regex::Captures| {
                let whole = &captures[0];
                if whole.len() >= 32 {
                    return whole.to_string();
                }
                let count = self.seen.len() + 1;
                let placeholder = self
                    .seen
                    .entry(captures[1].to_string())
                    .or_insert_with(|| format!("<uniqid:{count}>"));
                format!("{}{placeholder}", &whole[..whole.len() - 22])
            })
            .into_owned();
        let unique_ids = [
            (
                "hmac",
                r#"(?:hmac|fieldChangeFuncHash|signature)(?:%5D|[\\":=\]&;quot])*[0-9a-f]{40}"#,
            ),
            // before "uniqid": a hash may begin like a unique id
            (
                "md5",
                r"(?:DTM-|hash-|tree_|tree_record_|t3editor_)[0-9a-f]{32}",
            ),
            ("uniqid", r"(?:NEW|slug-id|[a-z]-)[0-9a-f]{13}[0-9]{9}"),
            // The day a file was written: today in a replay
            ("day", r#"nameplate-activity">\d{4}-\d\d-\d\d<"#),
            // the name of the popup window of "new"
            ("popup", r"true,&amp;quot;[0-9a-f]{32}"),
        ];
        let unique_ids = unique_ids.into_iter().filter(|_| self.unique_ids);
        for (kind, pattern) in patterns.into_iter().chain(unique_ids) {
            let regex = Regex::new(pattern).unwrap();
            out = regex
                .replace_all(&out, |captures: &regex::Captures| {
                    // slashes of a password hash are escaped in JSON
                    let value = captures[0].replace("\\", "");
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

/// A text with its random values numbered, as a replay with unique ids compares it.
#[allow(dead_code)]
pub fn with_numbered_unique_ids(text: &str) -> String {
    let mut normalizer = Normalizer {
        unique_ids: true,
        ..Normalizer::default()
    };
    normalizer.normalize(text)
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

/// The codes of `MfaOracleTest`: `{totp:<secret>:<periods>}`, `{recoveryCode:<number>}` and
/// `{recoveryCodes}`.
fn resolve_mfa(template: &str, bodies: &[String], now: i64) -> String {
    let totp = Regex::new(r"\{totp:([^:}]+):(-?\d+)\}").unwrap();
    let template = totp.replace_all(template, |found: &regex::Captures| {
        let secret = match &found[1] {
            "form" => resolve("{field:secret}", bodies, now),
            secret => secret.to_string(),
        };
        let periods: i64 = found[2].parse().unwrap();
        let totp = typo3_authentication::mfa::Totp::new(&secret);
        totp.code(now / 30 + periods).unwrap()
    });
    let recovery = Regex::new(r"\{recoveryCode(?:s|:(\d+))\}").unwrap();
    let shown = Regex::new(r"\d{8}(?:\s\d{8}){7}").unwrap();
    let template = recovery.replace_all(&template, |found: &regex::Captures| {
        let codes = bodies.iter().rev().find_map(|body| shown.find(body));
        let codes: Vec<&str> = codes
            .map_or("", |codes| codes.as_str())
            .split_whitespace()
            .collect();
        match found.get(1) {
            Some(number) => codes[number.as_str().parse::<usize>().unwrap()].to_string(),
            None => codes.join("\n"),
        }
    });
    template.into_owned()
}

/// `{correlation:<aspect>}` of `SlugsOracleTest`: the latest id with the aspect in a page, "page" for
/// the one without any.
fn resolve_correlation(template: &str, bodies: &[String]) -> String {
    let placeholder = Regex::new(r"\{correlation:(\w+)\}").unwrap();
    let id = Regex::new(r"0400\$[A-Za-z0-9_-]+:[0-9a-f]{32}(?:/5d8e6e70/(\w+))?").unwrap();
    let resolved = placeholder.replace_all(template, |found: &regex::Captures| {
        let latest = bodies.iter().rev().find_map(|body| {
            let body = body.replace("\\/", "/");
            let ids = id.captures_iter(&body);
            let ids =
                ids.filter(|id| id.get(1).map_or("page", |aspect| aspect.as_str()) == &found[1]);
            ids.last().map(|id| id[0].to_string())
        });
        latest.unwrap_or_default()
    });
    resolved.into_owned()
}

/// `{requestToken}` and `{token:<path>}` from the bodies and redirects of this side.
fn resolve(template: &str, bodies: &[String], now: i64) -> String {
    let template = &resolve_correlation(&resolve_mfa(template, bodies, now), bodies);
    let placeholder = Regex::new(
        r"\{(requestToken|formToken|token:[^}]+|field:[^}]+|url:[^}]+|query:[^}]+|(?:context|wrongContext|tamperedContext):[^}]+)\}",
    )
    .unwrap();
    placeholder
        .replace_all(template, |captures: &regex::Captures| {
            if let Some(name) = captures[1].strip_prefix("field:") {
                let field = format!(r#"name="{}" value="([^"]*)""#, regex::escape(name));
                let field = Regex::new(&field).unwrap();
                let value = bodies.iter().rev().find_map(|body| field.captures(body));
                return value.map_or_else(String::new, |found| {
                    found[1]
                        .replace("&quot;", "\"")
                        .replace("&#039;", "'")
                        .replace("&lt;", "<")
                        .replace("&gt;", ">")
                        .replace("&amp;", "&")
                });
            }
            if let Some((kind, group)) = captures[1].split_once("ontext:") {
                return inline_context(kind, group, bodies);
            }
            let unescaped = |body: &String| {
                body.replace("\\/", "/")
                    .replace("&amp;", "&")
                    .replace("\\u0026", "&")
            };
            if let Some(path) = captures[1].strip_prefix("url:") {
                let link = Regex::new(&format!(r#"{}\?[^"'\s<]*"#, regex::escape(path))).unwrap();
                return bodies
                    .iter()
                    .rev()
                    .find_map(|body| {
                        let body = unescaped(body);
                        Some(link.find_iter(&body).last()?.as_str().to_string())
                    })
                    .unwrap_or_default();
            }
            if let Some(query) = captures[1].strip_prefix("query:") {
                let (names, path) = query.split_once(':').expect("names and path");
                let link = Regex::new(&format!(r#"{}\?([^"'\s<]*)"#, regex::escape(path))).unwrap();
                let query = bodies
                    .iter()
                    .rev()
                    .find_map(|body| link.captures(&unescaped(body)).map(|c| c[1].to_string()));
                return query
                    .unwrap_or_default()
                    .split('&')
                    .filter(|part| names.split(',').any(|n| part.split('=').next() == Some(n)))
                    .collect::<Vec<_>>()
                    .join("&");
            }
            let pattern = if &captures[1] == "formToken" {
                "&quot;formToken&quot;:&quot;([0-9a-f]+)".to_string()
            } else if &captures[1] == "requestToken" {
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

/// The signed configuration of an inline field (`JSON.stringify()` of the context in
/// `TYPO3.settings.FormEngineInline`), with another signature or with another configuration.
fn inline_context(kind: &str, object_group: &str, bodies: &[String]) -> String {
    let pattern = format!(
        r#""{}":\{{(?:"min"|"top"):.*?"context":(\{{"config":"(?:[^"\\]|\\.)*","hmac":"[0-9a-f]+"\}})"#,
        regex::escape(object_group)
    );
    let regex = Regex::new(&pattern).unwrap();
    let Some(context) = bodies.iter().rev().find_map(|body| regex.captures(body)) else {
        return String::new();
    };
    let mut context: Json = serde_json::from_str(&context[1]).unwrap();
    match kind {
        "wrongC" => context["hmac"] = "0".repeat(40).into(),
        "tamperedC" => {
            let config = context["config"].as_str().unwrap();
            context["config"] = format!("{{\"tampered\":true,{}", &config[1..]).into();
        }
        _ => {}
    }
    context.to_string()
}

/// `{json:<path>}`: a value of the latest response.
fn latest_json(placeholder: &str, bodies: &[String]) -> Json {
    let body = bodies.last().and_then(|body| body.lines().next());
    let mut json: Json = serde_json::from_str(body.unwrap_or_default()).unwrap_or_default();
    let path = placeholder
        .trim_start_matches("{json:")
        .trim_end_matches('}');
    for key in path.split('.') {
        json = match key.parse::<usize>() {
            Ok(index) => json[index].take(),
            Err(_) => json[key].take(),
        };
    }
    match json {
        Json::Null => "".into(),
        json => json,
    }
}

/// `{reportUri}`: the reporting address of the latest policy.
fn with_report_uri(url: &str, bodies: &[String]) -> String {
    if !url.contains("{reportUri}") {
        return url.to_string();
    }
    let pattern = Regex::new(r" report-uri ([^ ;]+)").unwrap();
    let uri = bodies.iter().rev().find_map(|body| pattern.captures(body));
    url.replace("{reportUri}", uri.as_ref().map_or("", |found| &found[1]))
}

fn form_body(body: &Json, bodies: &[String], now: i64) -> String {
    fn fields(prefix: &str, value: &Json, bodies: &[String], now: i64, out: &mut Vec<String>) {
        match value {
            Json::Object(object) => {
                for (name, value) in object {
                    let name = if prefix.is_empty() {
                        name.clone()
                    } else {
                        format!("{prefix}[{name}]")
                    };
                    fields(&name, value, bodies, now, out);
                }
            }
            Json::Array(items) => {
                for (index, value) in items.iter().enumerate() {
                    fields(&format!("{prefix}[{index}]"), value, bodies, now, out);
                }
            }
            Json::String(text) if text.starts_with("{json:") => {
                fields(prefix, &latest_json(text, bodies), bodies, now, out);
            }
            other => {
                let value = match other {
                    Json::Number(number) => number.to_string(),
                    other => resolve(other.as_str().unwrap_or_default(), bodies, now),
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
    fields("", body, bodies, now, &mut out);
    out.join("&")
}

fn table_rows(connection: &Connection, table: &str, columns: &str, order: &str) -> Vec<Json> {
    query_rows(
        connection,
        &format!("SELECT {columns} FROM {table} ORDER BY {order}"),
    )
}

fn query_rows(connection: &Connection, query: &str) -> Vec<Json> {
    connection
        .fetch_all(query, &[])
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

/// Claims of step-up authentication as the oracle keeps them: without the server parameters.
fn normalize_session(row: &mut Json) {
    use typo3_php::{Key, Value};
    const CLAIMS: &str = "backend.sudo-mode.claim";
    let data = row["ses_data"].as_str().unwrap_or_default();
    let Some(Value::Array(mut data)) = typo3_php::serialize::unserialize(data.as_bytes()) else {
        return;
    };
    let Some(Value::String(claims)) = data.get(&Key::from(CLAIMS)) else {
        return;
    };
    let mut claims: Json = serde_json::from_slice(claims).expect("claims");
    for (_, claim) in claims.as_object_mut().into_iter().flatten() {
        claim["instruction"]
            .as_object_mut()
            .expect("instruction")
            .retain(|name, _| matches!(name.as_str(), "method" | "parsedBody"));
    }
    data.insert(CLAIMS, typo3_backend::snapshot::php_value(&claims));
    let json = typo3_php::format::json_encode(&Value::Array(data), 0).expect("session data");
    row["ses_data"] = Json::from(String::from_utf8(json).unwrap());
}

/// The tables of a recorded step: those every suite records, the columns of `be_users` and
/// further tables as far as the suite records them.
fn observed_tables(instance: &Instance, recorded: &Json) -> Json {
    let connection = &instance.connection;
    // Only SQLite keeps the order in which sessions were created
    let sessions = match connection.platform() {
        typo3_database::Platform::Sqlite => "rowid",
        _ => "ses_id",
    };
    let mut tables = serde_json::json!({
        "be_sessions": table_rows(connection, "be_sessions", "*", sessions),
        "sys_log": table_rows(connection, "sys_log", "*", "uid"),
        "be_users": table_rows(connection, "be_users", "uid, username, lastlogin, uc, user_settings", "uid"),
        "sys_registry": table_rows(connection, "sys_registry", "*", "uid"),
    });
    for row in tables["be_sessions"].as_array_mut().unwrap() {
        normalize_session(row);
    }
    let columns = |table: &str| {
        let row = recorded[table].as_array()?.first()?.as_object()?;
        let columns: Vec<String> = row
            .keys()
            .map(|name| connection.quote_identifier(name))
            .collect();
        Some(columns.join(", "))
    };
    if let Some(columns) = columns("be_users") {
        tables["be_users"] = table_rows(connection, "be_users", &columns, "uid").into();
    }
    if instance.packages.is_active("extbase_upload") {
        for (name, rows) in uploads::observed(connection, &instance.environment) {
            tables[name] = rows;
        }
        return tables;
    }
    for table in recorded.as_object().expect("tables").keys() {
        if !["siteFiles", "delay", "fileTree"].contains(&table.as_str())
            && tables.get(table).is_none()
        {
            // An empty table has no columns in the recording
            let (columns, order) = columns(table).map_or_else(
                || ("*".into(), "1".into()),
                |columns| (columns, "1".to_string()),
            );
            tables[table] = table_rows(connection, table, &columns, &order).into();
        }
    }
    tables
}

/// Runs a scenario; the differences found.
fn run_scenario(
    environment: &Json,
    name: &str,
    scenario: &Json,
    limit: usize,
    prepare: Prepare<'_>,
    databases: Option<&Databases>,
    observe: &mut dyn FnMut(&Response),
) -> Vec<String> {
    let only: Option<usize> = std::env::var("ONLY")
        .ok()
        .and_then(|only| only.parse().ok());
    let filter = std::env::var("COMPARE").ok();
    let directory = TempDir::new().unwrap();
    // declared before the instance, so that the database is dropped after its connection
    let (_database, instance, backend) = boot(
        environment,
        name,
        scenario,
        directory.path(),
        prepare,
        databases,
    );
    let mut failures = Vec::new();
    let mut jars: IndexMap<String, IndexMap<String, String>> = IndexMap::new();
    let mut pages: IndexMap<String, Vec<String>> = IndexMap::new();
    let unique_ids = scenario["steps"][0]["database"]["siteFiles"].is_object()
        || environment["uniqueIds"] == Json::Bool(true);
    let normalizer = || Normalizer {
        unique_ids,
        ..Normalizer::default()
    };
    let mut expected_normalizer = normalizer();
    let mut actual_normalizer = normalizer();
    for (index, step) in scenario["steps"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .take(limit)
    {
        let request = &step["request"];
        let template = &request["template"];
        let session = request["session"].as_str().unwrap_or_default().to_string();
        let links = request["links"].as_str().unwrap_or(&session);
        let links = pages.get(links).cloned().unwrap_or_default();
        let jar = jars.entry(session.clone()).or_default();
        let bodies = pages.entry(session).or_default();
        for statement in request["sql"].as_array().into_iter().flatten() {
            instance
                .connection
                .execute_batch(statement.as_str().unwrap())
                .expect("statement of the step");
        }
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
        let now = step["response"]["globals"]["execTime"].as_i64().unwrap();
        if request["method"] == "COMMAND" {
            let mut lists = TASKS_OF_THE_SAME_GROUP.iter();
            let has_free_order = databases.is_some()
                && lists.any(|(scenario, steps)| *scenario == name && steps.contains(&index));
            if let Some(failure) = command_difference(&instance, &backend, step, has_free_order) {
                failures.push(format!("{name} #{index} {}: {failure}", template["url"]));
            }
            let mails = received_mails(environment, directory.path());
            let expected = step["mails"].as_str().unwrap_or_default();
            let texts = [
                expected_normalizer.normalize(&comparable_mails(expected)),
                actual_normalizer.normalize(&comparable_mails(&mails)),
            ];
            if texts[0] != texts[1] {
                let difference = first_difference(&texts[0], &texts[1]);
                failures.push(format!("{name} #{index}: mails differ at {difference}"));
            }
            if let Some(failure) = databases_difference(
                &instance,
                directory.path(),
                step,
                databases.is_some(),
                (&mut expected_normalizer, &mut actual_normalizer),
            ) {
                failures.push(format!("{name} #{index} {}: {failure}", template["url"]));
            }
            bodies.push(decode_mails(&mails));
            continue;
        }
        let incoming = IncomingRequest {
            method: request["method"].as_str().unwrap().to_string(),
            url: resolve(
                &with_report_uri(template["url"].as_str().unwrap(), &links).replace(
                    "{languageDomainCacheBust}",
                    environment["javaScriptLanguageDomainCacheIdentifier"]
                        .as_str()
                        .unwrap_or_default(),
                ),
                &links,
                now,
            ),
            headers,
            cookies: jar.clone(),
            body: match request["rawBody"].as_str() {
                Some(body) => Some(body.to_string()),
                None => template["body"]
                    .is_object()
                    .then(|| form_body(&template["body"], &links, now)),
            },
            remote_address: request["server"]["REMOTE_ADDR"]
                .as_str()
                .unwrap_or("127.0.0.1")
                .into(),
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
            uploaded_files: uploads::files(
                &request["uploadedFiles"],
                &instance.environment,
                directory.path(),
            ),
        };
        let frontend_globals = typo3_frontend::RequestGlobals {
            microtime: request_globals.request_id.microtime as f64 / 1_000_000.0,
            now: request_globals.now,
            ..typo3_frontend::RequestGlobals::at(
                request_globals.exec_time,
                typo3_frontend::RequestId {
                    short: request_globals.request_id.short.clone(),
                    nonce: request_globals.request_id.nonce.clone(),
                },
            )
        };
        let application = CoreApplication::new(&instance, &backend);
        let result = application.handle(server_request, request_globals, |request| {
            typo3_frontend::Application::new(&instance)
                .handle(request, frontend_globals)
                .map_err(|error| match error {
                    typo3_frontend::Error::Unsupported(what) => {
                        typo3_backend::Error::Unsupported(what)
                    }
                    typo3_frontend::Error::Exception { code, message } => {
                        typo3_backend::Error::exception("", code as i64, message)
                    }
                    other => typo3_backend::Error::Engine(other.to_string()),
                })
        });
        if request["ported"] == Json::Bool(false) {
            // the module itself answers 501 or with a note, but the checks before it pass
            let passed = match &result {
                Ok(response) => response.body.contains("is not ported to Rust yet"),
                Err(error) => matches!(error, typo3_backend::Error::Unsupported(_)),
            };
            if !passed {
                failures.push(format!("{name} #{index} {}: refused", incoming.url));
            }
            bodies.push(String::new());
            continue;
        }
        let mails = received_mails(environment, directory.path());
        let expected_mails = step["mails"].as_str().unwrap_or_default();
        if selected {
            let expected = expected_normalizer.normalize(&comparable_mails(expected_mails));
            let actual = actual_normalizer.normalize(&comparable_mails(&mails));
            if expected != actual {
                failures.push(format!(
                    "{name} #{index} {}: mails differ at {}",
                    incoming.url,
                    first_difference(&expected, &actual)
                ));
            }
        }
        let actual = match result {
            Ok(mut actual) => {
                if let Some(file) = &actual.file {
                    actual.body = std::fs::read_to_string(file).unwrap();
                }
                actual
            }
            Err(error) => {
                let expected = &response["exception"];
                // Without a code only the class tells which exception it is.
                let class = expected["class"].as_str().unwrap_or_default();
                let is_expected_class = match &error {
                    typo3_backend::Error::Exception { class: actual, .. } => class == actual,
                    typo3_backend::Error::Engine(_) => {
                        matches!(class, "Error" | "TypeError" | "ValueError")
                    }
                    _ => false,
                };
                let is_expected = expected["code"].as_i64() == Some(error.code())
                    && (error.code() != 0 || is_expected_class);
                if is_expected {
                    bodies.push(String::new());
                    let expected = &step["database"]["siteFiles"];
                    let actual = site_files(&directory.path().join(SITES));
                    if expected.is_object()
                        && expected_normalizer.normalize(&expected.to_string())
                            != actual_normalizer.normalize(&actual.to_string())
                    {
                        failures.push(format!("{name} #{index} {}: site files", incoming.url));
                    }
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
        observe(&actual);
        let actual_header_list = actual_headers(&actual);
        update_jar(jar, &actual_header_list);
        let location = actual.headers.line("location");
        let policy = [
            "Content-Security-Policy",
            "Content-Security-Policy-Report-Only",
        ]
        .map(|name| actual.headers.line(name));
        let policy = policy.iter().find(|policy| !policy.is_empty());
        let policy = policy.map_or("", String::as_str);
        bodies.push(format!("{}\n{location}\n{policy}", actual.body));
        if !mails.is_empty() {
            bodies.push(decode_mails(&mails));
        }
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
        let storage_order = databases.and_then(|databases| {
            let server = databases.server().name();
            let mut requests = ROWS_IN_STORAGE_ORDER.iter();
            let request = requests.find(|(prefix, scenario, step, _)| {
                server.starts_with(prefix) && *scenario == name && *step == index
            });
            let mut lists = REDIRECTS_OF_THE_SAME_HOST.iter();
            let is_list =
                lists.any(|(scenario, steps)| *scenario == name && steps.contains(&index));
            let rows = is_list.then_some(&Unordered::Rows);
            request.map(|request| &request.3).or(rows)
        });
        if compare {
            let expected = normalize_headers(&expected_headers, &mut expected_normalizer);
            let actual_text = normalize_headers(&actual_header_list, &mut actual_normalizer);
            if expected != actual_text && !is_error_page {
                failures.push(format!(
                    "{name} #{index} {}: headers\n{actual_text}\ninstead of\n{expected}",
                    incoming.url
                ));
            }
            let has_free_tasks = databases.is_some_and(|databases| {
                let mut lists = TASKS_IN_STORAGE_ORDER.iter();
                databases.server().name().starts_with("postgres")
                    && lists.any(|(scenario, steps)| *scenario == name && steps.contains(&index))
            });
            let comparable = |body: &str| match incoming.url.contains("/system/reports/status") {
                true => kept_checks(body),
                false if has_free_tasks => without_order_of_tasks(body),
                false => match storage_order {
                    Some(Unordered::Lines) => without_order_of_lines(body),
                    Some(Unordered::Sessions) => without_order_of_sessions(body),
                    Some(Unordered::Messages) => without_order_of_messages(body),
                    Some(Unordered::Rows) => without_order_of_rows(body),
                    None => body.to_string(),
                },
            };
            let expected_body = comparable(response["body"].as_str().unwrap());
            let expected_body = expected_normalizer.normalize(&expected_body);
            let actual_body = actual_normalizer.normalize(&comparable(&actual.body));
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
        let mut expected_tables = step["database"].clone();
        let mut actual_tables = observed_tables(&instance, &step["database"]);
        add_file_trees(&mut actual_tables, &step["database"], directory.path());
        if databases.is_some() {
            sort_rows(&mut expected_tables);
            sort_rows(&mut actual_tables);
        }
        let comparable = |tables: String| match storage_order {
            Some(Unordered::Messages) => without_order_of_messages(&tables),
            _ => tables,
        };
        let expected_tables = comparable(expected_tables.to_string());
        let expected_tables = expected_normalizer.normalize(&expected_tables);
        if step["database"]["siteFiles"].is_object() {
            actual_tables["siteFiles"] = site_files(&directory.path().join(SITES));
        }
        if step["database"]["delay"].is_array() {
            let delayed = i64::from((200..=3000).contains(&actual.delay));
            actual_tables["delay"] = serde_json::json!([{ "delayed": delayed }]);
        }
        let actual_tables = actual_normalizer.normalize(&comparable(actual_tables.to_string()));
        if expected_tables != actual_tables {
            let start = expected_tables
                .chars()
                .zip(actual_tables.chars())
                .take_while(|(e, a)| e == a)
                .count()
                .saturating_sub(80);
            let excerpt = |s: &str| s.chars().skip(start).take(300).collect::<String>();
            failures.push(format!(
                "{name} #{index} {}: database\n  expected: {}\n  actual:   {}",
                incoming.url,
                excerpt(&expected_tables),
                excerpt(&actual_tables)
            ));
        }
    }
    failures
}

/// The directories whose paths the recording has.
fn add_file_trees(actual: &mut Json, expected: &Json, directory: &Path) {
    if let Some(roots) = expected["fileTree"].as_object() {
        let trees = roots.keys();
        let trees = trees.map(|root| (root.clone(), file_tree(directory, root)));
        actual["fileTree"] = Json::Object(trees.collect());
    }
}

/// The paths below a directory of the instance, links with their target.
fn file_tree(directory: &Path, root: &str) -> Json {
    let mut paths = Vec::new();
    let mut open = vec![directory.join(root)];
    while let Some(folder) = open.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = entry.path();
            let name = path.strip_prefix(directory).unwrap().to_string_lossy();
            let kind = entry.file_type().unwrap();
            paths.push(if kind.is_symlink() {
                format!("{name} -> {}", std::fs::read_link(&path).unwrap().display())
            } else if kind.is_dir() {
                format!("{name}/")
            } else {
                name.to_string()
            });
            if kind.is_dir() {
                open.push(path);
            }
        }
    }
    paths.sort();
    paths.into()
}

/// The calls of `scheduler:list` with several tasks in a group, by scenario and steps of `scheduler.json`:
/// `getGroupedTasks()` sorts by the group only, so a server returns the tasks of a group as its plan for the
/// query wants it.
const TASKS_OF_THE_SAME_GROUP: [(&str, &[usize]); 3] = [
    ("due tasks", &[2]),
    ("due tasks in Berlin", &[1]),
    ("errors", &[2]),
];

/// The table of `scheduler:list` with the tasks of each group sorted. A task stays one piece with the lines
/// its cells are wrapped into, and in its group.
fn with_sorted_rows(table: &str) -> String {
    let is_uid = |cell: &str| cell.trim().parse::<i64>().is_ok();
    let mut text = String::new();
    let mut rows: Vec<String> = Vec::new();
    for line in table.lines().chain([""]) {
        let first = line
            .strip_prefix('|')
            .and_then(|line| line.split('|').next());
        match first {
            Some(cell) if is_uid(cell) => rows.push(format!("{line}\n")),
            Some(cell) if cell.trim().is_empty() && !rows.is_empty() => {
                let row = rows.last_mut().unwrap();
                row.push_str(&format!("{line}\n"));
            }
            _ => {
                rows.sort();
                text.extend(rows.drain(..));
                text.push_str(&format!("{line}\n"));
            }
        }
    }
    text
}

/// The globals of a recorded step.
fn command_globals(globals: &Json) -> RequestGlobals {
    let id = &globals["requestId"];
    RequestGlobals {
        exec_time: globals["execTime"].as_i64().unwrap(),
        now: globals["timeAfter"].as_i64().unwrap(),
        request_id: RequestId {
            short: id["short"].as_str().unwrap().to_string(),
            microtime: id["microtime"].as_i64().unwrap(),
            nonce: id["nonce"].as_str().unwrap().to_string(),
        },
        collect_garbage: false,
        uploaded_files: Default::default(),
    }
}

/// Runs a console command of a step; how its outputs, exit code or exception differ.
fn command_difference(
    instance: &Instance,
    backend: &typo3_backend::Backend,
    step: &Json,
    has_free_order: bool,
) -> Option<String> {
    let response = &step["response"];
    let tokens = step["request"]["tokens"].as_array().unwrap().iter();
    let tokens: Vec<String> = tokens.map(|token| token.as_str().unwrap().into()).collect();
    let registry = instance.extbase().registry.clone();
    let command = &registry.commands()[&tokens[0]];
    let options = typo3_backend::console::Options::of(&tokens);
    let is_decorated = options.is_decorated.unwrap_or(false);
    let output = typo3_backend::console::Output::buffers(options.verbosity, is_decorated);
    let definition = command.definition.for_application();
    let input = typo3_backend::console::Input::from_tokens(&tokens, definition);
    let result = match input {
        Err(error) => Err((error.class().to_string(), 0, error.message)),
        Ok(mut input) => {
            input.is_interactive = options.is_interactive;
            let globals = command_globals(&response["globals"]);
            typo3_backend::run_command(instance, backend, globals, command, &mut input, &output)
                .map_err(|error| match error {
                    typo3_backend::Error::Exception {
                        class,
                        code,
                        message,
                    } => (class, code, message),
                    error => (String::new(), 0, error.to_string()),
                })
        }
    };
    let expected = match &response["exception"] {
        Json::Null => Ok(response["status"].as_i64().unwrap()),
        exception => Err((
            exception["class"].as_str().unwrap().to_string(),
            exception["code"].as_i64().unwrap(),
            exception["message"].as_str().unwrap().to_string(),
        )),
    };
    let mut differences = Vec::new();
    if result != expected {
        differences.push(format!("{result:?} instead of {expected:?}"));
    }
    let outputs = [("body", output.fetch()), ("errors", output.error().fetch())];
    for (name, actual) in outputs {
        let mut expected = response[name].as_str().unwrap().to_string();
        let mut actual = actual;
        if has_free_order {
            expected = with_sorted_rows(&expected);
            actual = with_sorted_rows(&actual);
        }
        if expected != actual {
            let difference = first_difference(&expected, &actual);
            differences.push(format!("{name} differs at {difference}"));
        }
    }
    (!differences.is_empty()).then(|| differences.join("\n"))
}

/// How the observed tables differ after a console command.
fn databases_difference(
    instance: &Instance,
    directory: &Path,
    step: &Json,
    is_server: bool,
    (expected_normalizer, actual_normalizer): (&mut Normalizer, &mut Normalizer),
) -> Option<String> {
    let mut expected = step["database"].clone();
    let mut actual = observed_tables(instance, &expected);
    add_file_trees(&mut actual, &expected, directory);
    if is_server {
        sort_rows(&mut expected);
        sort_rows(&mut actual);
    }
    let expected = expected_normalizer.normalize(&expected.to_string());
    let actual = actual_normalizer.normalize(&actual.to_string());
    let same = expected.chars().zip(actual.chars());
    let start = same.take_while(|(e, a)| e == a).count().saturating_sub(80);
    let excerpt = |s: &str| s.chars().skip(start).take(300).collect::<String>();
    (expected != actual).then(|| {
        format!(
            "database\n  expected: {}\n  actual:   {}",
            excerpt(&expected),
            excerpt(&actual)
        )
    })
}

/// Requests that list rows in the order of the storage, by server, scenario and step: the
/// original has no order for them, and PostgreSQL returned them in the order its storage had
/// after the updates of the recording, which the database of a replay has not seen. These
/// answers are compared without the order of those rows; a missing, additional or changed
/// row still differs.
/// - The list of content of a page orders by `sorting` alone, and the records 40, 43 and 45
///   of page 4 have the same.
/// - The users to compare are read by `uid IN (...)` without an order
///   (`BackendUserRepository::findByUidList()`).
/// - The sessions are read without an order and sorted by a timestamp that several have
///   (`BackendUserSessionRepository::findAllActive()`); sessions of a user that follow each
///   other share his cells, so the grouping follows the order, too.
/// - `printLogErrorMessages()` reads the errors of a second without an order. Which one comes first
///   changes between two recordings of the same server.
const ROWS_IN_STORAGE_ORDER: [(&str, &str, usize, Unordered); 16] = [
    ("", "redirects", 4, Unordered::Messages),
    ("", "redirects", 5, Unordered::Messages),
    ("", "reader", 4, Unordered::Messages),
    ("", "reader", 5, Unordered::Messages),
    ("", "language", 4, Unordered::Messages),
    ("", "language", 5, Unordered::Messages),
    ("", "pages", 4, Unordered::Messages),
    ("", "pages", 5, Unordered::Messages),
    ("", "undo editor", 4, Unordered::Messages),
    ("", "undo editor", 5, Unordered::Messages),
    (
        "postgres-10",
        "editor without translations",
        5,
        Unordered::Lines,
    ),
    ("postgres", "admin compares", 14, Unordered::Lines),
    ("postgres", "admin sessions", 3, Unordered::Sessions),
    ("postgres", "admin sessions", 4, Unordered::Sessions),
    ("postgres", "admin sessions", 10, Unordered::Sessions),
    ("postgres", "admin sessions", 13, Unordered::Sessions),
];

/// The requests whose list has several redirects of the same host, by scenario and steps of
/// `modules.json`: `RedirectRepository` sorts by the host only, so a server returns these as its plan for
/// the query wants it. All other lists of redirects are compared with their order.
const REDIRECTS_OF_THE_SAME_HOST: [(&str, &[usize]); 9] = [
    ("user admin", &[4]),
    ("user redirects", &[4]),
    ("user reader", &[4]),
    ("user below", &[4]),
    ("user language", &[4]),
    (
        "filter admin",
        &[
            4, 6, 11, 12, 16, 17, 18, 19, 20, 22, 23, 26, 27, 28, 30, 31, 33, 34, 36, 37, 38, 42,
        ],
    ),
    (
        "filter redirects",
        &[
            4, 6, 11, 16, 17, 18, 19, 20, 22, 23, 26, 27, 28, 30, 34, 36, 37, 38,
        ],
    ),
    ("without counting", &[4]),
    ("type of the module", &[7]),
];

/// The lists of the scheduler module on PostgreSQL, by scenario and step, whose tasks have another order: they are
/// ordered by their group alone (`SchedulerTaskRepository::getGroupedTasks()`). They are compared with the
/// tasks of each group sorted by uid.
const TASKS_IN_STORAGE_ORDER: [(&str, &[usize]); 4] = [
    ("list", &[3, 5, 6, 7, 8, 9]),
    ("list in Berlin", &[3]),
    ("run", &[5, 6, 7, 8, 9, 10, 12, 13, 14, 15, 16]),
    ("run on the next cron", &[3, 4]),
];

enum Unordered {
    /// Rows whose lines are the same wherever the row stands.
    Lines,
    /// The sessions of the backend users, grouped by user.
    Sessions,
    /// The errors of the DataHandler as flash messages.
    Messages,
    /// The rows of a table.
    Rows,
}

/// The rows of tables sorted, each as a whole, in the places where rows are.
#[allow(dead_code)]
pub fn without_order_of_rows(body: &str) -> String {
    let row = Regex::new(r"(?s)<tr\b.*?</tr>").unwrap();
    let mut rows: Vec<&str> = row.find_iter(body).map(|found| found.as_str()).collect();
    rows.sort_unstable();
    let mut rows = rows.into_iter();
    let sorted = row.replace_all(body, |_: &regex::Captures| rows.next().unwrap().to_string());
    sorted.into_owned()
}

/// The texts of the error messages sorted, in the places where messages are; the length of a stored
/// message goes with its text.
fn without_order_of_messages(text: &str) -> String {
    let message = Regex::new(r#"Technical details: .*?(?:</p>|\\+",)"#).unwrap();
    let mut messages: Vec<&str> = message
        .find_iter(text)
        .map(|found| found.as_str())
        .collect();
    messages.sort_unstable();
    let mut messages = messages.into_iter();
    let text = message.replace_all(text, |_: &regex::Captures| {
        messages.next().unwrap().to_string()
    });
    let length = Regex::new(r#"s:\d+:(\\+"\{\\+"severity)"#).unwrap();
    length.replace_all(&text, "s:<length>:$1").into_owned()
}

/// The list of sessions with every session beside its user, in an order that does not
/// depend on the order of the sessions or on random values; the rest of the body as it is.
/// The written time and the id of a session are left out: in a row that stands elsewhere
/// the recording of the server has the time of its own clock and an id of its own, which
/// cannot be told from wrong ones. Both are compared with the table `be_sessions` after
/// the same request; here every session has to be there with its user and its address.
fn without_order_of_sessions(body: &str) -> String {
    let groups = Regex::new(r"(?s)<tbody>.*?</tbody>").unwrap();
    let rows = Regex::new(r"(?s)<tr[ >].*?</tr>").unwrap();
    let cells_of_user =
        Regex::new(r#"(?s)<td[^>]*class="col-(?:avatar|min)[^"]*"[^>]*>.*?</td>"#).unwrap();
    let grouping = Regex::new(r#" rowspan="\d+"| align-top| border-end"#).unwrap();
    let uid = Regex::new(r#"data-contextmenu-uid="(\d+)""#).unwrap();
    let space = Regex::new(r"\s+").unwrap();
    let random = Regex::new(r"[0-9a-f]{8,}").unwrap();
    let written = Regex::new(r#"(class="col-datetime">\s*)\d{4}-\d\d-\d\d \d\d:\d\d"#).unwrap();
    let id = Regex::new(r#"(name="sessionId" value=")[0-9a-f]+"#).unwrap();
    let mut entries = Vec::new();
    for group in groups.find_iter(body) {
        let group = group.as_str();
        let user = uid
            .captures(group)
            .map_or("", |found| found.get(1).unwrap().as_str());
        for cells in cells_of_user.find_iter(group) {
            let cells = grouping.replace_all(cells.as_str(), "");
            entries.push(format!("user {user}: {}", space.replace_all(&cells, " ")));
        }
        for row in rows.find_iter(group) {
            let session = cells_of_user.replace_all(row.as_str(), "");
            let session = written.replace_all(&session, "$1");
            let session = id.replace_all(&session, "$1");
            entries.push(format!(
                "session of {user}: {}",
                space.replace_all(&session, " ")
            ));
        }
    }
    entries.sort_by_cached_key(|entry| random.replace_all(entry, "").into_owned());
    entries.dedup();
    format!("{}\n{}", groups.replace_all(body, ""), entries.join("\n"))
}

/// The page of the scheduler with the forms and rows of the tasks of each group sorted by uid.
fn without_order_of_tasks(body: &str) -> String {
    let form = r#"<form name="tx_scheduler_form_task_(?:stop|delete)_(\d+)".*?</form>"#;
    let row = r#"<tr\s+data-task-id="(\d+)".*?</tr>"#;
    let invalid = r#"<tr>\s*<td class="align-top">(\d+)</td>.*?</tr>"#;
    let mut body = body.to_string();
    for entry in [form, row, invalid] {
        let list = Regex::new(&format!(r"(?s)(?:\s*{entry})+")).unwrap();
        let entry = Regex::new(&format!("(?s){entry}")).unwrap();
        let sorted = list.replace_all(&body, |found: &regex::Captures| {
            let entries = entry.captures_iter(&found[0]);
            let mut entries: Vec<(u32, String)> = entries
                .map(|entry| (entry[1].parse().unwrap(), entry[0].to_string()))
                .collect();
            entries.sort();
            let entries = entries.into_iter().map(|(_, entry)| format!("\n{entry}"));
            entries.collect::<String>()
        });
        body = sorted.into_owned();
    }
    body
}

/// The lines of a body in an order that does not depend on the order of its rows or on
/// random values.
fn without_order_of_lines(body: &str) -> String {
    let random = Regex::new(r"[0-9a-f]{8,}").unwrap();
    let mut lines: Vec<&str> = body.lines().collect();
    lines.sort_by_cached_key(|line| random.replace_all(line, "").into_owned());
    lines.join("\n")
}

/// Orders the rows of every table alike: by `uid`, else by their values without random ones.
/// Only SQLite returns rows in the order of their creation; a recording of another system has
/// them in an order of that server, which says nothing about TYPO3.
fn sort_rows(tables: &mut Json) {
    let random = Regex::new(r"[0-9]{9,}|[0-9a-f]{32,}").unwrap();
    for rows in tables.as_object_mut().into_iter().flatten() {
        let Some(rows) = rows.1.as_array_mut() else {
            continue;
        };
        rows.sort_by_cached_key(|row| match row["uid"].as_i64() {
            Some(uid) => (uid, String::new()),
            None => (
                i64::MAX,
                random.replace_all(&row.to_string(), "").into_owned(),
            ),
        });
    }
}

/// Checks of the status report that only PHP has.
const PHP_CHECKS: [&str; 8] = [
    "Server Response",
    "XCLASS used",
    "PHP Modules",
    ".htaccess Upload Protection",
    "Exception Handler / Error Reporting",
    "Remaining updates",
    "Environment check",
    "Install Tool",
];

/// Checks of the status report that only the Rust server has, or that mean something else there.
const OWN_CHECKS: [&str; 7] = [
    "TYPO3",
    "File System",
    "Registrations of extensions",
    "Server",
    "Image library",
    "Database schema",
    "Checks of extensions",
];

/// The status report without the checks that differ on purpose. The image formats depend on the
/// binary of the host as long as images are processed.
fn kept_checks(body: &str) -> String {
    let check = Regex::new(
        r#"(?s)\n {16}<div class="statusreport" .*?<div class="statusreport-title">\s*(.*?)\s*</div>.*?\n {16}</div>\n {12}"#,
    )
    .unwrap();
    check
        .replace_all(body, |captures: &regex::Captures| {
            let title = &captures[1];
            let is_format = title.ends_with("support and availability")
                && !captures[0].contains("GraphicsMagick is disabled");
            if PHP_CHECKS.contains(&title)
                || OWN_CHECKS.contains(&title)
                || title == "Well-known password"
                || is_format
            {
                String::new()
            } else {
                captures[0].to_string()
            }
        })
        .into_owned()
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

/// Replays the scenarios of a recording; `prepare` completes the instance.
#[allow(dead_code)]
pub fn replay(name: &str, prepare: Prepare<'_>) {
    let fixture = fixture(name);
    replay_recording(&fixture, prepare);
    replay_on_servers(name, &fixture, &|_| {}, prepare);
}

/// Replays the recording on the servers `TYPO3_RUST_TEST_DATABASES` selects, as each of them
/// recorded it, `select` choosing the scenarios. Says so where a server has no recording;
/// `Build/Scripts/rustTest.sh` counts it.
fn replay_on_servers(name: &str, sqlite: &Json, select: &dyn Fn(&mut Json), prepare: Prepare<'_>) {
    use std::io::Write;
    let mut recordings = Vec::new();
    for server in services::selected() {
        match recordings::of_server(&fixture_path(name), sqlite, &server.name()) {
            Some(mut recording) => {
                select(&mut recording);
                recordings.push((server, recording));
            }
            // not through the capture of the test, which hides the output of a passing test
            None => std::io::stderr()
                .write_all(format!("{name}: not recorded on {}\n", server.name()).as_bytes())
                .unwrap(),
        }
    }
    // the servers side by side
    let failures: Vec<String> = std::thread::scope(|scope| {
        let threads: Vec<_> = recordings
            .iter()
            .map(|(server, recording)| {
                scope.spawn(|| differences(Some(server), recording, prepare))
            })
            .collect();
        let results = threads
            .into_iter()
            .map(|thread| thread.join().expect("replay"));
        results.flatten().collect()
    });
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

/// Replays every n-th scenario of a recording, for tests that share a long one.
#[allow(dead_code)]
pub fn replay_part(name: &str, part: usize, parts: usize, prepare: Prepare<'_>) {
    let select = |recording: &mut Json| {
        let mut index = 0;
        recording["scenarios"]
            .as_object_mut()
            .unwrap()
            .retain(|_, _| {
                index += 1;
                index % parts == part
            });
    };
    let fixture = fixture(name);
    let mut selected = fixture.clone();
    select(&mut selected);
    replay_recording(&selected, prepare);
    replay_on_servers(name, &fixture, &select, prepare);
}

/// Runs a console command in the instance of a recorded scenario: exit code or error, both outputs.
#[allow(dead_code)]
pub fn run_command(
    instance: &Instance,
    backend: &Backend,
    globals: &Json,
    tokens: &[&str],
) -> (Result<i64, String>, String, String) {
    let tokens: Vec<String> = tokens.iter().map(|token| token.to_string()).collect();
    let registry = instance.extbase().registry.clone();
    let command = &registry.commands()[&tokens[0]];
    let options = typo3_backend::console::Options::of(&tokens);
    let output = typo3_backend::console::Output::buffers(options.verbosity, false);
    let definition = command.definition.for_application();
    let mut input = typo3_backend::console::Input::from_tokens(&tokens, definition).unwrap();
    let globals = command_globals(globals);
    let result =
        typo3_backend::run_command(instance, backend, globals, command, &mut input, &output);
    let result = result.map_err(|error| error.to_string());
    (result, output.fetch(), output.error().fetch())
}

/// The instance of a scenario before its first step, for tests of their own.
#[allow(dead_code)]
pub fn instance_of(
    fixture: &Json,
    name: &str,
    directory: &Path,
    prepare: Prepare<'_>,
) -> (Instance, Backend) {
    let scenario = &fixture["scenarios"][name];
    let environment = &fixture["environment"];
    let (_, instance, backend) = boot(environment, name, scenario, directory, prepare, None);
    (instance, backend)
}

/// The last response of a scenario a test has changed.
#[allow(dead_code)]
pub fn last_response(fixture: &Json, name: &str) -> Response {
    let (last, _) = last_answer(fixture, name, &|_, _| {});
    last.expect("the scenario has a request")
}

/// The last response of a scenario, whatever the recording says, and the differences found.
#[allow(dead_code)]
pub fn last_answer(
    fixture: &Json,
    name: &str,
    prepare: Prepare<'_>,
) -> (Option<Response>, Vec<String>) {
    let mut last = None;
    let differences = run_scenario(
        &fixture["environment"],
        name,
        &fixture["scenarios"][name],
        usize::MAX,
        prepare,
        None,
        &mut |response: &Response| last = Some(response.clone()),
    );
    (last, differences)
}

/// Replays the scenarios of a recording a test may have changed.
pub fn replay_recording(fixture: &Json, prepare: Prepare<'_>) {
    if let Some(failure) = differences(None, fixture, prepare) {
        panic!("{failure}");
    }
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
    let scenarios = fixture["scenarios"].as_object().unwrap();
    let selected: Vec<(&String, &Json)> = scenarios
        .iter()
        .filter(|(name, _)| filter.as_deref().is_none_or(|filter| *name == filter))
        .collect();
    let steps: usize = selected
        .iter()
        .map(|(_, scenario)| scenario["steps"].as_array().unwrap().len().min(limit))
        .sum();
    // Scenarios are independent of each other: each has its own instance and database.
    let next = std::sync::atomic::AtomicUsize::new(0);
    let results = std::sync::Mutex::new(Vec::new());
    let workers = std::thread::available_parallelism().map_or(1, usize::from);
    std::thread::scope(|scope| {
        for _ in 0..workers.min(selected.len()) {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some((name, scenario)) = selected.get(index) else {
                        break;
                    };
                    let observe = &mut |_: &Response| {};
                    let failures = run_scenario(
                        environment,
                        name,
                        scenario,
                        limit,
                        prepare,
                        databases,
                        observe,
                    );
                    results.lock().unwrap().push((index, failures));
                }
            });
        }
    });
    let mut results = results.into_inner().unwrap();
    results.sort_by_key(|(index, _)| *index);
    let failures: Vec<String> = results
        .into_iter()
        .flat_map(|(_, failures)| failures)
        .collect();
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
