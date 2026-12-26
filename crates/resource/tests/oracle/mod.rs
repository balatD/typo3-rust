//! Replays the upstream FAL tests recorded by `oracle/ResourceOracleTest.php`: every recorded
//! test has a translation into Rust (`tests/oracle/<group>.rs`) that runs on an instance with the
//! recorded database and files; the outcome, the database and the files afterwards must match the
//! recording.

#![allow(dead_code)]

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use base64::Engine;
use serde_json::{Map, Value as Json};
use sha1::Digest;
use typo3_core::{Environment, Tca};
use typo3_database::{Connection, Value as DbValue};
use typo3_resource::{Configuration, Error, Fal, User};

pub mod bridges;
pub mod tests;

const EXCLUDED_TABLES: [&str; 5] = [
    "be_sessions",
    "fe_sessions",
    "sys_http_report",
    "sys_messenger_messages",
    "sys_lockedrecords",
];
const EXCLUDED_PATHS: [&str; 13] = [
    "typo3",
    "typo3conf",
    "index.php",
    "vendor",
    "typo3temp/var/cache",
    "typo3temp/var/log",
    "typo3temp/var/lock",
    "typo3temp/var/session",
    "typo3temp/var/charset",
    "typo3temp/var/labels",
    "typo3temp/var/.htaccess",
    "typo3temp/var/build",
    "typo3temp/var/di",
];

pub fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

pub fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

thread_local! {
    static SHARED: RefCell<HashMap<String, Rc<Json>>> = RefCell::new(HashMap::new());
    static DATASETS: RefCell<Option<Rc<Json>>> = const { RefCell::new(None) };
}

fn read_json(path: &Path) -> Json {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).expect("fixture is JSON")
}

fn shared(hash: &str) -> Rc<Json> {
    SHARED.with(|cache| {
        cache
            .borrow_mut()
            .entry(hash.to_string())
            .or_insert_with(|| {
                Rc::new(read_json(
                    &fixtures().join("shared").join(format!("{hash}.json")),
                ))
            })
            .clone()
    })
}

fn datasets() -> Rc<Json> {
    DATASETS.with(|cache| {
        cache
            .borrow_mut()
            .get_or_insert_with(|| Rc::new(read_json(&fixtures().join("datasets.json"))))
            .clone()
    })
}

/// How a translated test ends other than passing.
#[derive(Debug)]
pub enum Failure {
    /// An exception (or unsupported behaviour) of the port.
    Error(Error),
    /// A failed assertion.
    Assertion(String),
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Failure::Error(error)
    }
}

pub type Outcome = Result<(), Failure>;
pub type TestFn = fn(&Instance, &[Json]) -> Outcome;

/// Fails the test with a message unless the condition holds (`self::assert*()`).
#[macro_export]
macro_rules! check {
    ($condition:expr) => {
        if !$condition {
            return Err($crate::oracle::Failure::Assertion(format!("{} at line {}", stringify!($condition), line!())));
        }
    };
    ($condition:expr, $($message:tt)+) => {
        if !$condition {
            return Err($crate::oracle::Failure::Assertion(format!($($message)+)));
        }
    };
}

/// `assertSame()`.
#[macro_export]
macro_rules! check_eq {
    ($actual:expr, $expected:expr) => {{
        if let (actual, expected) = (&$actual, &$expected)
            && *actual != *expected
        {
            return Err($crate::oracle::Failure::Assertion(format!(
                "{:?} != {:?} ({} at line {})",
                actual,
                expected,
                stringify!($actual),
                line!()
            )));
        }
    }};
}

/// A test instance: the database and the files of the recording before the test method.
pub struct Instance {
    pub root: tempfile::TempDir,
    pub connection: Connection,
    pub tca: Tca,
    pub environment: Environment,
    pub configuration: Configuration,
    pub start: i64,
    pub recorded_configuration: Json,
    /// The TCA of the recording, for tests that change it.
    pub tca_tables: Json,
}

/// The configuration of the recording.
fn configuration(recorded: &Json) -> Configuration {
    let mut configuration = Configuration::default();
    let string = |path: &[&str]| -> Option<String> {
        let mut value = recorded;
        for key in path {
            value = value.get(key)?;
        }
        match value {
            Json::String(s) => Some(s.clone()),
            Json::Number(n) => Some(n.to_string()),
            Json::Bool(b) => Some(if *b { "1".into() } else { String::new() }),
            _ => None,
        }
    };
    let flag = |path: &[&str]| -> Option<bool> {
        string(path).map(|value| !value.is_empty() && value != "0")
    };
    if let Some(value) = string(&["BE", "fileDenyPattern"]) {
        configuration.file_deny_pattern = value;
    }
    if let Some(value) = string(&["BE", "fileadminDir"]) {
        configuration.fileadmin_dir = value;
    }
    if let Some(value) = string(&["SYS", "fileCreateMask"]) {
        configuration.file_create_mask = value;
    }
    if let Some(value) = string(&["SYS", "folderCreateMask"]) {
        configuration.folder_create_mask = value;
    }
    if let Some(value) = string(&["SYS", "createGroup"]) {
        configuration.create_group = value;
    }
    if let Some(value) = flag(&["SYS", "UTF8filesystem"]) {
        configuration.utf8_filesystem = value;
    }
    for (key, target) in [
        ("textfile_ext", &mut configuration.textfile_ext),
        ("mediafile_ext", &mut configuration.mediafile_ext),
        ("miscfile_ext", &mut configuration.miscfile_ext),
        ("encryptionKey", &mut configuration.encryption_key),
    ] {
        if let Some(value) = string(&["SYS", key]) {
            *target = value;
        }
    }
    if let Some(Json::Object(map)) = recorded.pointer("/SYS/FileInfo/fileExtensionToMimeType") {
        configuration.file_extension_to_mime_type = map
            .iter()
            .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string()))
            .collect();
    }
    if let Some(Json::Object(map)) = recorded.pointer("/SYS/FileInfo/mimeTypeCompatibility") {
        configuration.mime_type_compatibility = map
            .iter()
            .map(|(mime, extensions)| {
                let extensions = extensions
                    .as_object()
                    .map(|map| {
                        map.iter()
                            .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string()))
                            .collect()
                    })
                    .unwrap_or_default();
                (mime.clone(), extensions)
            })
            .collect();
    }
    let feature = |name: &str| {
        recorded
            .pointer(&format!("/SYS/features/{}", name.replace('/', "~1")))
            .and_then(Json::as_bool)
    };
    if let Some(value) = feature("security.system.enforceFileExtensionMimeTypeConsistency") {
        configuration.enforce_file_extension_mime_type_consistency = value;
    }
    if let Some(value) = feature("security.system.enforceAllowedFileExtensions") {
        configuration.enforce_allowed_file_extensions = value;
    }
    if let Some(value) = feature("frontend.cache.autoTagging") {
        configuration.auto_tagging = value;
    }
    if let Some(value) = recorded.get("maxUploadFileSize").and_then(Json::as_i64) {
        configuration.max_upload_file_size = value;
    }
    if let Some(gfx) = recorded.get("GFX") {
        fn php(json: &Json) -> typo3_php::Value {
            use typo3_php::Value;
            match json {
                Json::Null => Value::Null,
                Json::Bool(b) => Value::Bool(*b),
                Json::Number(n) => n
                    .as_i64()
                    .map_or_else(|| Value::Float(n.as_f64().unwrap_or(0.0)), Value::Int),
                Json::String(text) => Value::from(text.as_str()),
                Json::Array(items) => Value::Array(items.iter().map(php).collect()),
                Json::Object(map) => Value::Array(
                    map.iter()
                        .map(|(key, value)| (key.as_str(), php(value)))
                        .collect(),
                ),
            }
        }
        if let typo3_php::Value::Array(gfx) = php(gfx) {
            configuration.graphics = typo3_resource::config::Graphics::from_gfx(&gfx);
        }
    }
    configuration
}

fn now() -> i64 {
    typo3_resource::context::system_time()
}

fn db_value(value: &Json, now: i64) -> DbValue {
    match value {
        Json::Null => DbValue::Null,
        Json::Bool(b) => DbValue::Int(i64::from(*b)),
        Json::Number(n) => match n.as_i64() {
            Some(i) => DbValue::Int(i),
            None => DbValue::Float(n.as_f64().unwrap_or(0.0)),
        },
        Json::String(s) if s == "@time" => DbValue::Int(now),
        Json::String(s) => DbValue::Text(s.clone()),
        other => DbValue::Text(other.to_string()),
    }
}

fn insert_rows(connection: &Connection, table: &str, rows: &[Json], now: i64) {
    for row in rows {
        let Some(row) = row.as_object() else { continue };
        let mut data = typo3_database::Row::new();
        for (column, value) in row {
            data.insert(column.clone(), db_value(value, now));
        }
        connection
            .insert(table, &data)
            .unwrap_or_else(|e| panic!("inserting into {table}: {e}"));
    }
}

impl Instance {
    fn new(environment_hash: &str, before_hash: &str, recorded_configuration: &Json) -> Instance {
        let start = now();
        let environment = shared(environment_hash);
        let before = shared(before_hash);
        let root = tempfile::tempdir().expect("temporary instance directory");
        for (path, entry) in before["files"].as_object().into_iter().flatten() {
            let real = root.path().join(path);
            match entry["type"].as_str() {
                Some("dir") => {
                    std::fs::create_dir_all(&real).expect("directory");
                }
                Some("file") => {
                    if let Some(parent) = real.parent() {
                        std::fs::create_dir_all(parent).expect("parent directory");
                    }
                    let content = match entry["text"].as_str() {
                        Some(text) => text.as_bytes().to_vec(),
                        None => base64::engine::general_purpose::STANDARD
                            .decode(entry["content"].as_str().unwrap_or_default())
                            .expect("base64 content"),
                    };
                    std::fs::write(&real, content).expect("file");
                }
                Some("link") => {
                    let _ = std::os::unix::fs::symlink(
                        entry["target"].as_str().unwrap_or_default(),
                        &real,
                    );
                }
                _ => {}
            }
        }
        // Modes after the content, deepest first, so that read-only directories do not block.
        let mut entries: Vec<(&String, &Json)> =
            before["files"].as_object().into_iter().flatten().collect();
        entries.reverse();
        for (path, entry) in entries {
            if let Some(mode) = entry["mode"].as_u64() {
                let _ = std::fs::set_permissions(
                    root.path().join(path),
                    std::fs::Permissions::from_mode(mode as u32),
                );
            }
        }
        let connection = Connection::open_in_memory().expect("database");
        for sql in environment["schema"].as_array().into_iter().flatten() {
            connection
                .execute_batch(sql.as_str().unwrap_or_default())
                .expect("schema");
        }
        for (table, rows) in before["database"].as_object().into_iter().flatten() {
            if table == "sqlite_sequence" {
                continue;
            }
            insert_rows(
                &connection,
                table,
                rows.as_array().map(Vec::as_slice).unwrap_or_default(),
                start,
            );
        }
        // The recorded counters, also where imports reset them (`resetTableSequences()`)
        let _ = connection.execute_batch("DELETE FROM sqlite_sequence");
        if let Some(rows) = before["database"]["sqlite_sequence"].as_array() {
            insert_rows(&connection, "sqlite_sequence", rows, start);
        }
        let tca_tables = environment["tca"].clone();
        let tca = Tca::new(environment["tca"].as_object().cloned().unwrap_or_default());
        let environment = Environment {
            project_path: "/instance".into(),
            public_path: "/instance".into(),
            mounts: vec![
                ("/instance/".into(), root.path().to_path_buf()),
                ("/repository/".into(), repository()),
            ],
            mtimes: Default::default(),
        };
        Instance {
            root,
            connection,
            tca,
            environment,
            configuration: configuration(recorded_configuration),
            start,
            recorded_configuration: recorded_configuration.clone(),
            tca_tables,
        }
    }

    /// A `Fal` on the instance, with the case sensitive file system of the recording.
    pub fn fal(&self) -> Fal<'_> {
        let mut fal = Fal::new(
            &self.connection,
            &self.tca,
            &self.environment,
            self.configuration.clone(),
            self.start,
        );
        fal.case_sensitive_file_system = true;
        fal
    }

    pub fn real(&self, path: &str) -> PathBuf {
        self.environment.real_path(path)
    }

    /// `importCSVDataSet()` of a data set of the repository (path relative to its root).
    pub fn import_csv(&self, path: &str) {
        let key = format!("/repository/{path}");
        let datasets = datasets();
        let dataset = datasets
            .get(&key)
            .unwrap_or_else(|| panic!("no recorded data set {key}"));
        for insert in dataset["inserts"].as_array().into_iter().flatten() {
            let table = insert["table"].as_str().unwrap_or_default();
            insert_rows(
                &self.connection,
                table,
                insert["rows"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_default(),
                self.start,
            );
            // `Testbase::resetTableSequences()` on SQLite
            self.connection
                .execute_statement(
                    "DELETE FROM sqlite_sequence WHERE name = :name",
                    &[(":name".into(), table.into())],
                )
                .expect("sequence");
        }
    }

    /// The backend user of a `setUpBackendUser()` in `setUp()` (part of the recorded state).
    pub fn backend_user(&self, fal: &mut Fal<'_>, uid: i64) {
        fal.user = Some(User {
            uid,
            admin: true,
            export_enabled: true,
            ..User::default()
        });
    }

    /// What `setUpBackendUser($uid)` writes for any user; the FAL user is up to the caller.
    pub fn set_up_backend_user_any(&self, fal: &mut Fal<'_>, uid: i64) {
        let rows = self
            .connection
            .fetch_all(
                "SELECT * FROM be_users WHERE uid = :uid",
                &[(":uid".into(), uid.into())],
            )
            .expect("be_users");
        let row = rows
            .first()
            .unwrap_or_else(|| panic!("no backend user {uid}"));
        self.write_login(row, uid);
        fal.user = None;
    }

    fn write_login(&self, row: &typo3_database::Row, uid: i64) {
        let empty_uc = row.get("uc").is_none_or(|uc| uc.as_string().is_empty());
        let mut data = typo3_database::Row::new();
        if empty_uc {
            data.insert(
                "uc".into(),
                "a:4:{s:10:\"moduleData\";a:0:{}s:14:\"emailMeAtLogin\";i:0;s:8:\"titleLen\";i:50;s:20:\"edit_docModuleUpload\";s:1:\"1\";}".into(),
            );
            data.insert(
                "user_settings".into(),
                "{\"emailMeAtLogin\":0,\"titleLen\":50,\"edit_docModuleUpload\":\"1\"}".into(),
            );
        }
        data.insert("lastlogin".into(), self.start.into());
        let mut identifiers = typo3_database::Row::new();
        identifiers.insert("uid".into(), uid.into());
        self.connection
            .update("be_users", &data, &identifiers)
            .expect("be_users");
    }

    /// `setUpBackendUser($uid)` as far as FAL sees the user.
    pub fn set_up_backend_user(&self, fal: &mut Fal<'_>, uid: i64) {
        let rows = self
            .connection
            .fetch_all(
                "SELECT * FROM be_users WHERE uid = :uid",
                &[(":uid".into(), uid.into())],
            )
            .expect("be_users");
        let row = rows
            .first()
            .unwrap_or_else(|| panic!("no backend user {uid}"));
        let admin = row.get("admin").is_some_and(|value| value.as_int() == 1);
        assert!(admin, "only administrators are set up by the oracle tests");
        // What the session login of the testing framework writes (`backendSetUC()`, `lastlogin`)
        let empty_uc = row.get("uc").is_none_or(|uc| uc.as_string().is_empty());
        let mut data = typo3_database::Row::new();
        if empty_uc {
            data.insert(
                "uc".into(),
                "a:4:{s:10:\"moduleData\";a:0:{}s:14:\"emailMeAtLogin\";i:0;s:8:\"titleLen\";i:50;s:20:\"edit_docModuleUpload\";s:1:\"1\";}".into(),
            );
            data.insert(
                "user_settings".into(),
                "{\"emailMeAtLogin\":0,\"titleLen\":50,\"edit_docModuleUpload\":\"1\"}".into(),
            );
        }
        data.insert("lastlogin".into(), self.start.into());
        let mut identifiers = typo3_database::Row::new();
        identifiers.insert("uid".into(), uid.into());
        self.connection
            .update("be_users", &data, &identifiers)
            .expect("be_users");
        fal.user = Some(User {
            uid,
            admin,
            export_enabled: admin,
            ..User::default()
        });
    }

    pub fn mkdir(&self, path: &str) {
        std::fs::create_dir(self.real(path)).unwrap_or_else(|e| panic!("mkdir {path}: {e}"));
    }

    /// `@mkdir()`.
    pub fn mkdir_quiet(&self, path: &str) {
        let _ = std::fs::create_dir(self.real(path));
    }

    pub fn mkdir_recursive(&self, path: &str) {
        std::fs::create_dir_all(self.real(path)).unwrap_or_else(|e| panic!("mkdir {path}: {e}"));
    }

    pub fn file_put_contents(&self, path: &str, contents: &str) {
        std::fs::write(self.real(path), contents)
            .unwrap_or_else(|e| panic!("file_put_contents {path}: {e}"));
    }

    /// `copy()`: a new file with the content (not the times) of the source.
    pub fn copy(&self, from: &str, to: &str) {
        let content = std::fs::read(self.real(from)).unwrap_or_else(|e| panic!("copy {from}: {e}"));
        std::fs::write(self.real(to), content).unwrap_or_else(|e| panic!("copy to {to}: {e}"));
    }

    pub fn touch(&self, path: &str) {
        if !self.real(path).exists() {
            std::fs::write(self.real(path), b"").unwrap_or_else(|e| panic!("touch {path}: {e}"));
        }
    }

    pub fn file_exists(&self, path: &str) -> bool {
        self.real(path).exists()
    }

    pub fn is_dir(&self, path: &str) -> bool {
        self.real(path).is_dir()
    }

    pub fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.real(path)).unwrap_or_default()
    }

    /// `GeneralUtility::rmdir($path, true)`.
    pub fn rmdir(&self, path: &str) {
        let _ = std::fs::remove_dir_all(self.real(path));
    }

    fn snapshot_database(&self, end: i64) -> Map<String, Json> {
        let tables: Vec<String> = self
            .connection
            .fetch_all("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY rowid", &[])
            .expect("tables")
            .iter()
            .map(|row| row["name"].as_string())
            .filter(|name| !name.starts_with("cache_") && !EXCLUDED_TABLES.contains(&name.as_str()))
            .collect();
        let mut snapshot = Map::new();
        for table in tables {
            let rows = self
                .connection
                .fetch_all(&format!("SELECT * FROM \"{table}\" ORDER BY rowid"), &[])
                .expect("rows");
            if rows.is_empty() {
                continue;
            }
            let rows: Vec<Json> = rows
                .iter()
                .map(|row| {
                    Json::Object(
                        row.iter()
                            .map(|(column, value)| {
                                (column.clone(), self.normalize_value(value, end))
                            })
                            .collect(),
                    )
                })
                .collect();
            snapshot.insert(table, Json::Array(rows));
        }
        let sequence: Vec<Json> = self
            .connection
            .fetch_all("SELECT name, seq FROM sqlite_sequence ORDER BY name", &[])
            .unwrap_or_default()
            .iter()
            .filter(|row| !row["name"].as_string().starts_with("cache_"))
            .map(|row| {
                Json::Object(
                    row.iter()
                        .map(|(column, value)| (column.clone(), self.normalize_value(value, end)))
                        .collect(),
                )
            })
            .collect();
        if !sequence.is_empty() {
            snapshot.insert("sqlite_sequence".into(), Json::Array(sequence));
        }
        snapshot
    }

    fn normalize_value(&self, value: &DbValue, end: i64) -> Json {
        let window = |i: i64| i >= self.start - 120 && i <= end + 120;
        match value {
            DbValue::Null => Json::Null,
            DbValue::Int(i) if window(*i) => Json::String("@time".into()),
            DbValue::Int(i) => Json::from(*i),
            DbValue::Float(f) => Json::from(*f),
            DbValue::Bool(b) => Json::Bool(*b),
            DbValue::Text(s) => {
                if s.len() == 10
                    && s.bytes().all(|b| b.is_ascii_digit())
                    && s.parse::<i64>().is_ok_and(window)
                {
                    Json::String("@time".into())
                } else {
                    Json::String(normalize_string(s))
                }
            }
            DbValue::Blob(b) => Json::String(normalize_string(&String::from_utf8_lossy(b))),
        }
    }

    fn snapshot_files(&self) -> Map<String, Json> {
        let mut files = std::collections::BTreeMap::new();
        fn walk(
            directory: &Path,
            prefix: &str,
            files: &mut std::collections::BTreeMap<String, Json>,
        ) {
            let Ok(entries) = std::fs::read_dir(directory) else {
                return;
            };
            let mut names: Vec<String> = entries
                .filter_map(|e| e.ok()?.file_name().into_string().ok())
                .collect();
            names.sort();
            for name in names {
                let relative = format!("{prefix}{name}");
                if EXCLUDED_PATHS.contains(&relative.as_str()) {
                    continue;
                }
                let path = directory.join(&name);
                let metadata = std::fs::symlink_metadata(&path).expect("metadata");
                let entry = if metadata.file_type().is_symlink() {
                    serde_json::json!({"type": "link", "target": std::fs::read_link(&path).map(|t| t.display().to_string()).unwrap_or_default()})
                } else if metadata.is_dir() {
                    walk(&path, &format!("{relative}/"), files);
                    serde_json::json!({"type": "dir", "mode": metadata.permissions().mode() & 0o777})
                } else {
                    let content = std::fs::read(&path).unwrap_or_default();
                    let mut entry = serde_json::json!({
                        "type": "file",
                        "mode": metadata.permissions().mode() & 0o777,
                        "size": content.len(),
                    });
                    match std::str::from_utf8(&content) {
                        Ok(text) if content.len() <= 262144 => {
                            entry["text"] = Json::String(normalize_string(text))
                        }
                        _ => {
                            entry["sha1"] = Json::String(
                                sha1::Sha1::digest(&content)
                                    .iter()
                                    .map(|b| format!("{b:02x}"))
                                    .collect(),
                            );
                            if content.len() <= 262144 {
                                entry["content"] = Json::String(
                                    base64::engine::general_purpose::STANDARD.encode(&content),
                                );
                            }
                        }
                    }
                    entry
                };
                files.insert(normalize_string(&relative), entry);
            }
        }
        walk(self.root.path(), "", &mut files);
        files.into_iter().collect()
    }
}

/// Unique ids and temporary file numbers, like the recording.
pub fn normalize_string(value: &str) -> String {
    thread_local! {
        static TEMPORARY: regex::Regex = regex::Regex::new("(fal-tempfile-|transient/[A-Za-z_-]*?)[0-9]{5,}").expect("regex");
    }
    let value = replace_unique_ids(value);
    TEMPORARY.with(|regex| regex.replace_all(&value, "${1}@n").into_owned())
}

/// `/(?<![0-9a-f])[0-9a-f]{13}[0-9]{9}(?![0-9a-f])/` → `@uniqid`.
fn replace_unique_ids(value: &str) -> String {
    let bytes = value.as_bytes();
    let hex = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let matches = i + 22 <= bytes.len()
            && (i == 0 || !hex(bytes[i - 1]))
            && bytes[i..i + 13].iter().all(|&b| hex(b))
            && bytes[i + 13..i + 22].iter().all(u8::is_ascii_digit)
            && (i + 22 == bytes.len() || !hex(bytes[i + 22]));
        if matches {
            out.extend_from_slice(b"@uniqid");
            i += 22;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap_or_default()
}

fn diff(from: &Json, to: &Map<String, Json>) -> Map<String, Json> {
    let from = from.as_object().cloned().unwrap_or_default();
    let mut diff = Map::new();
    for (key, value) in to {
        if from.get(key) != Some(value) {
            diff.insert(key.clone(), value.clone());
        }
    }
    for key in from.keys() {
        if !to.contains_key(key) {
            diff.insert(key.clone(), Json::Null);
        }
    }
    diff
}

fn describe_difference(expected: &Map<String, Json>, actual: &Map<String, Json>) -> String {
    let mut text = String::new();
    for key in expected.keys().chain(actual.keys()) {
        let (a, b) = (expected.get(key), actual.get(key));
        if a != b && !text.contains(&format!("[{key}]")) {
            let _ = writeln!(
                text,
                "[{key}]\n  expected: {}\n  actual:   {}",
                a.map(Json::to_string).unwrap_or_default(),
                b.map(Json::to_string).unwrap_or_default()
            );
        }
    }
    text.chars().take(4000).collect()
}

/// Runs a recorded test; `Err` describes the first difference.
pub fn replay(test: &Json, function: TestFn) -> Result<(), String> {
    let outcome = test["outcome"].as_str().unwrap_or_default();
    if outcome.starts_with("skipped") {
        return Ok(());
    }
    let arguments: Vec<Json> = test["arguments"].as_array().cloned().unwrap_or_default();
    let Some(environment) = test["environment"].as_str() else {
        // Unit tests: only the outcome counts
        let instance = Instance::unit();
        return compare_outcome(test, outcome, function(&instance, &arguments));
    };
    let instance = Instance::new(
        environment,
        test["before"].as_str().unwrap_or_default(),
        &test["configuration"],
    );
    let result = function(&instance, &arguments);
    compare_outcome(test, outcome, result)?;
    let end = now();
    let before = shared(test["before"].as_str().unwrap_or_default());
    let database = diff(&before["database"], &instance.snapshot_database(end));
    let expected_database = test["after"]["database"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    if database != expected_database {
        return Err(format!(
            "database differs:\n{}",
            describe_difference(&expected_database, &database)
        ));
    }
    let files = diff(&before["files"], &instance.snapshot_files());
    let expected_files = test["after"]["files"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    if files != expected_files {
        return Err(format!(
            "files differ:\n{}",
            describe_difference(&expected_files, &files)
        ));
    }
    Ok(())
}

impl Instance {
    fn unit() -> Instance {
        let root = tempfile::tempdir().expect("temporary directory");
        let environment = Environment {
            project_path: "/instance".into(),
            public_path: "/instance".into(),
            mounts: vec![
                ("/instance/".into(), root.path().to_path_buf()),
                ("/repository/".into(), repository()),
            ],
            mtimes: Default::default(),
        };
        Instance {
            root,
            connection: Connection::open_in_memory().expect("database"),
            tca: Tca::new(Map::new()),
            environment,
            configuration: Configuration::default(),
            start: now(),
            recorded_configuration: Json::Null,
            tca_tables: Json::Null,
        }
    }
}

fn compare_outcome(test: &Json, outcome: &str, result: Outcome) -> Result<(), String> {
    match (outcome, result) {
        ("passed", Ok(())) => Ok(()),
        ("exception", Err(Failure::Error(error))) => {
            let expected = &test["exception"];
            let (class, code, message) = match &error {
                Error::Exception {
                    class,
                    code,
                    message,
                } => (class.clone(), *code, normalize_string(message)),
                Error::Result { code, message, .. } => (
                    typo3_resource::class::RESULT.to_string(),
                    *code,
                    message.clone(),
                ),
                other => return Err(format!("expected exception {expected}, got {other}")),
            };
            if expected["class"].as_str() != Some(class.as_str())
                || expected["code"].as_i64() != Some(code)
                || expected["message"].as_str() != Some(message.as_str())
            {
                return Err(format!(
                    "expected exception {expected}, got {class} ({code}): {message}"
                ));
            }
            Ok(())
        }
        (outcome, Err(Failure::Assertion(message))) if outcome.starts_with("failed") => {
            let _ = message;
            Ok(())
        }
        (outcome, Ok(())) => Err(format!("expected {outcome}, the port passed")),
        (outcome, Err(Failure::Error(error))) => Err(format!("expected {outcome}: {}", error)),
        (outcome, Err(Failure::Assertion(message))) => {
            Err(format!("expected {outcome}, assertion failed: {message}"))
        }
    }
}

pub fn known_failures() -> HashMap<String, String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/known_failures.txt");
    let text = std::fs::read_to_string(path).unwrap_or_default();
    text.lines()
        .filter(|line| !line.starts_with('#') && !line.trim().is_empty())
        .map(|line| match line.split_once(" # ") {
            Some((id, reason)) => (id.trim().to_string(), reason.trim().to_string()),
            None => (line.trim().to_string(), String::new()),
        })
        .collect()
}

/// The recorded groups.
pub fn groups() -> Vec<String> {
    let mut groups: Vec<String> = std::fs::read_dir(fixtures())
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter_map(|name| name.strip_suffix(".json").map(str::to_string))
        .filter(|name| name != "datasets")
        .collect();
    groups.sort();
    groups
}

/// The results of all tests of a group: id → error.
pub fn run_group(group: &str) -> Vec<(String, Result<(), String>)> {
    let recording = read_json(&fixtures().join(format!("{group}.json")));
    let translations = tests::translations(group);
    let mut results = Vec::new();
    for test in recording["tests"].as_array().into_iter().flatten() {
        let name = test["name"].as_str().unwrap_or_default();
        let method = name.split(" with ").next().unwrap_or(name);
        let id = format!("{group}::{name}");
        let result = match translations
            .iter()
            .find(|(translated, _)| *translated == method)
        {
            Some((_, function)) => {
                let function = *function;
                let test = test.clone();
                match std::panic::catch_unwind(move || replay(&test, function)) {
                    Ok(result) => result,
                    Err(panic) => Err(format!(
                        "panic: {}",
                        panic
                            .downcast_ref::<String>()
                            .cloned()
                            .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                            .unwrap_or_default()
                    )),
                }
            }
            None => Err("not translated".into()),
        };
        results.push((id, result));
    }
    results
}

/// A database and TCA with the schema of the first recorded test of a group, for tests of the
/// seams of the port that upstream has no counterpart of.
pub fn schema_of(group: &str) -> (Connection, Tca) {
    let recording = read_json(&fixtures().join(format!("{group}.json")));
    let environment = shared(
        recording["tests"][0]["environment"]
            .as_str()
            .unwrap_or_default(),
    );
    let connection = Connection::open_in_memory().expect("database");
    for sql in environment["schema"].as_array().into_iter().flatten() {
        connection
            .execute_batch(sql.as_str().unwrap_or_default())
            .expect("schema");
    }
    (
        connection,
        Tca::new(environment["tca"].as_object().cloned().unwrap_or_default()),
    )
}

/// Replays the first test of a group that changes the database, with one recorded value of the
/// result changed; `Some` is the difference the replay found.
pub fn replay_with_tampered_result(group: &str) -> Option<String> {
    fn tamper(value: &mut Json) -> bool {
        match value {
            Json::String(text) => {
                text.push_str(" (tampered)");
                true
            }
            Json::Array(items) => items.iter_mut().any(tamper),
            Json::Object(map) => map.values_mut().any(tamper),
            _ => false,
        }
    }
    let recording = read_json(&fixtures().join(format!("{group}.json")));
    let translations = tests::translations(group);
    let mut test = recording["tests"]
        .as_array()?
        .iter()
        .find(|test| {
            test["after"]["database"]
                .as_object()
                .is_some_and(|database| !database.is_empty())
        })?
        .clone();
    if !tamper(&mut test["after"]["database"]) {
        return None;
    }
    let name = test["name"].as_str().unwrap_or_default().to_string();
    let (_, function) = translations
        .iter()
        .find(|(translated, _)| *translated == name.split(" with ").next().unwrap_or(&name))?;
    replay(&test, *function).err()
}

/// Replays a group and fails if a test outside `tests/known_failures.txt` fails or a listed one
/// passes.
pub fn check_group(group: &str) {
    let known = known_failures();
    let mut problems = Vec::new();
    for (id, result) in run_group(group) {
        match (result, known.contains_key(&id)) {
            (Ok(()), true) => {
                problems.push(format!("{id}: passes, remove it from known_failures.txt"))
            }
            (Err(error), false) => problems.push(format!("{id}: {error}")),
            _ => {}
        }
    }
    assert!(
        problems.is_empty(),
        "{} problems:\n{}",
        problems.len(),
        problems.join("\n\n")
    );
}

/// Prints the pass rate per group; rewrites `tests/known_failures.txt` with `FAL_ORACLE_BLESS=1`.
pub fn summary() {
    let mut total = 0;
    let mut passed = 0;
    let mut failures = Vec::new();
    let only = std::env::var("FAL_ORACLE_GROUP").ok();
    for group in groups() {
        if only.as_ref().is_some_and(|only| *only != group) {
            continue;
        }
        let results = run_group(&group);
        let group_passed = results.iter().filter(|(_, result)| result.is_ok()).count();
        println!("{group}: {group_passed}/{}", results.len());
        total += results.len();
        passed += group_passed;
        for (id, result) in results {
            if let Err(error) = &result
                && std::env::var("FAL_ORACLE_SHOW").is_ok_and(|filter| id.contains(&filter))
            {
                println!("=== {id}\n{error}\n");
            }
            if let Err(error) = result {
                let first = error
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .chars()
                    .take(160)
                    .collect::<String>();
                failures.push(format!("{id} # {first}"));
            }
        }
    }
    println!("total: {passed}/{total}");
    if std::env::var("FAL_ORACLE_BLESS").is_ok() {
        let known = known_failures();
        let lines: Vec<String> = failures
            .iter()
            .map(|line| {
                let id = line.split(" # ").next().unwrap_or_default();
                match known.get(id).filter(|reason| !reason.is_empty()) {
                    Some(reason) => format!("{id} # {reason}"),
                    None => line.clone(),
                }
            })
            .collect();
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/known_failures.txt");
        std::fs::write(
            path,
            format!(
                "# Recorded upstream tests the port does not reproduce, with the reason.\n# Regenerate: FAL_ORACLE_BLESS=1 cargo test -p typo3-resource --test fal_oracle -- --ignored summary\n{}\n",
                lines.join("\n")
            ),
        )
        .expect("known failures");
    } else {
        for line in failures {
            println!("  {line}");
        }
    }
}
