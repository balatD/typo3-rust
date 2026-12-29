//! Replays `oracle/ImageProcessingOracleTest.php` (`tests/fixtures/imaging/image-processing.json`):
//! the direct calls of `GraphicalFunctions` and the processing of files with GraphicsMagick and
//! ImageMagick must execute the recorded command lines and yield the recorded results, rows of
//! `sys_file_processedfile` and files.
//!
//! GraphicsMagick and ImageMagick need not be installed: fake binaries log their arguments and
//! write the output file (and print the output) the real binary produced in the recording.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use base64::Engine;
use serde_json::{Map, Value as Json, json};
use sha1::Digest;
use typo3_core::{Environment, Tca};
use typo3_database::{Connection, Value as DbValue};
use typo3_php::{Array, Value};
use typo3_resource::factory::{self, FileOrFolder};
use typo3_resource::file::File;
use typo3_resource::imaging::{Area, CropVariantCollection, GraphicalFunctions};
use typo3_resource::{
    AnyFile, ApplicationType, Configuration, Error, Fal, Request, User, config, processing,
};

const DIRECT_PATH: &str = "/tmp/typo3-image-oracle/";
const BINARIES: [&str; 4] = ["gm", "convert", "identify", "composite"];
const FAKE: &str = r#"#!/bin/sh
dir=$(dirname "$0")
name=$(basename "$0")
n=$(cat "$dir/counter")
echo $((n + 1)) > "$dir/counter"
for argument in "$name" "$@"; do printf '%s\0' "$argument"; done > "$dir/calls/$n.argv"
eval "last=\${$#}"
if [ -f "$dir/recorded/$n.out" ]; then cp "$dir/recorded/$n.out" "$last"; fi
if [ -f "$dir/recorded/$n.stdout" ]; then cat "$dir/recorded/$n.stdout"; fi
exit $(cat "$dir/recorded/$n.status" 2>/dev/null || echo 127)
"#;

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn recording() -> Json {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/imaging/image-processing.json");
    serde_json::from_str(&std::fs::read_to_string(path).expect("recording")).expect("JSON")
}

/// The instance of the replay: the directories behind `/instance` and the direct fixtures, the
/// fake binaries, the database.
struct Replay {
    instance: tempfile::TempDir,
    direct: tempfile::TempDir,
    fake: tempfile::TempDir,
    environment: Environment,
    connection: Connection,
    tca: Tca,
    configuration: Configuration,
}

fn php(json: &Json) -> Value {
    match json {
        Json::Null => Value::Null,
        Json::Bool(b) => Value::Bool(*b),
        Json::Number(n) => match n.as_i64() {
            Some(i) if !n.to_string().contains('.') => Value::Int(i),
            _ => Value::Float(n.as_f64().unwrap_or(0.0)),
        },
        Json::String(text) => Value::from(text.as_str()),
        Json::Array(items) => Value::Array(items.iter().map(php).collect()),
        Json::Object(map) => Value::Array(
            map.iter()
                .map(|(key, value)| (key.as_str(), php(value)))
                .collect(),
        ),
    }
}

/// A PHP value as `json_encode()` writes it.
fn to_json(value: &Value) -> Json {
    match value {
        Value::Null => Json::Null,
        Value::Bool(b) => Json::Bool(*b),
        Value::Int(i) => json!(i),
        Value::Float(f) => json!(f),
        Value::String(bytes) => Json::String(String::from_utf8_lossy(bytes).into_owned()),
        Value::Array(array) => {
            if typo3_php::standard::array_is_list(array) {
                Json::Array(array.values().map(to_json).collect())
            } else {
                Json::Object(
                    array
                        .iter()
                        .map(|(key, value)| {
                            (typo3_resource::values::key_string(key), to_json(value))
                        })
                        .collect(),
                )
            }
        }
        Value::Object(_) => Json::Object(Map::new()),
    }
}

fn configuration(recorded: &Json) -> Configuration {
    let mut configuration = Configuration::default();
    let string = |pointer: &str| {
        recorded
            .pointer(pointer)
            .and_then(Json::as_str)
            .map(str::to_string)
    };
    if let Some(value) = string("/BE/fileDenyPattern") {
        configuration.file_deny_pattern = value;
    }
    if let Some(value) = string("/BE/fileadminDir") {
        configuration.fileadmin_dir = value;
    }
    for (pointer, target) in [
        ("/SYS/fileCreateMask", &mut configuration.file_create_mask),
        (
            "/SYS/folderCreateMask",
            &mut configuration.folder_create_mask,
        ),
        ("/SYS/createGroup", &mut configuration.create_group),
        ("/SYS/textfile_ext", &mut configuration.textfile_ext),
        ("/SYS/mediafile_ext", &mut configuration.mediafile_ext),
        ("/SYS/miscfile_ext", &mut configuration.miscfile_ext),
        ("/SYS/encryptionKey", &mut configuration.encryption_key),
    ] {
        if let Some(value) = string(pointer) {
            *target = value;
        }
    }
    if let Some(value) = recorded
        .pointer("/SYS/UTF8filesystem")
        .and_then(Json::as_bool)
    {
        configuration.utf8_filesystem = value;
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
    if let Value::Array(gfx) = php(&recorded["GFX"]) {
        configuration.graphics = config::Graphics::from_gfx(&gfx);
    }
    configuration
}

impl Replay {
    fn new(recording: &Json) -> Replay {
        let instance = tempfile::tempdir().expect("instance");
        let direct = tempfile::tempdir().expect("direct fixtures");
        let fake = tempfile::tempdir().expect("fake binaries");
        for binary in BINARIES {
            let path = fake.path().join(binary);
            std::fs::write(&path, FAKE).expect("fake binary");
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
                .expect("executable");
        }
        let environment = Environment {
            project_path: "/instance".into(),
            public_path: "/instance".into(),
            mounts: vec![
                ("/instance/".into(), instance.path().to_path_buf()),
                (DIRECT_PATH.into(), direct.path().to_path_buf()),
                ("/repository/".into(), repository()),
            ],
            mtimes: Default::default(),
        };
        let connection = Connection::open_in_memory().expect("database");
        for sql in recording["environment"]["schema"]
            .as_array()
            .into_iter()
            .flatten()
        {
            connection
                .execute_batch(sql.as_str().unwrap_or_default())
                .expect("schema");
        }
        let tca = Tca::new(
            recording["environment"]["tca"]
                .as_object()
                .cloned()
                .unwrap_or_default(),
        );
        let mut configuration = configuration(&recording["configuration"]);
        configuration.graphics.host_binary_path = Some(format!("{}/", fake.path().display()));
        let replay = Replay {
            instance,
            direct,
            fake,
            environment,
            connection,
            tca,
            configuration,
        };
        replay.mkdir("/instance/fileadmin");
        let mtime = recording["mtime"].as_i64().unwrap_or(0);
        for (name, source) in recording["fixtures"].as_object().into_iter().flatten() {
            let target = replay.direct.path().join(name);
            std::fs::copy(
                repository().join(source.as_str().unwrap_or_default()),
                &target,
            )
            .expect("fixture");
            set_mtime(&target, mtime);
        }
        replay
    }

    fn mkdir(&self, path: &str) {
        std::fs::create_dir_all(self.environment.real_path(path)).expect("directory");
    }

    fn fal(&self, processor: &str) -> Fal<'_> {
        let mut fal = Fal::new(
            &self.connection,
            &self.tca,
            &self.environment,
            self.configuration.clone(),
            typo3_resource::context::system_time(),
        );
        fal.case_sensitive_file_system = true;
        fal.configuration.graphics.processor = processor.to_string();
        fal.user = Some(User {
            uid: 1,
            admin: true,
            export_enabled: true,
            ..User::default()
        });
        fal
    }

    /// Prepares the fake binaries for the recorded executions of the next call.
    fn expect_executions(&self, executions: &[Json]) {
        let directory = self.fake.path();
        let _ = std::fs::remove_dir_all(directory.join("calls"));
        let _ = std::fs::remove_dir_all(directory.join("recorded"));
        std::fs::create_dir_all(directory.join("calls")).expect("calls");
        std::fs::create_dir_all(directory.join("recorded")).expect("recorded");
        std::fs::write(directory.join("counter"), "0").expect("counter");
        for (n, execution) in executions.iter().enumerate() {
            let recorded = directory.join("recorded");
            std::fs::write(
                recorded.join(format!("{n}.status")),
                execution["status"].to_string(),
            )
            .expect("status");
            std::fs::write(
                recorded.join(format!("{n}.stdout")),
                execution["stdout"].as_str().unwrap_or_default(),
            )
            .expect("stdout");
            if let Some(output) = execution["output"].as_str() {
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(output)
                    .expect("base64");
                std::fs::write(recorded.join(format!("{n}.out")), bytes).expect("output");
            }
        }
    }

    /// The arguments the fake binaries got, with the paths of the mounts.
    fn executions(&self) -> Vec<Json> {
        let directory = self.fake.path();
        let count: usize = std::fs::read_to_string(directory.join("counter"))
            .ok()
            .and_then(|n| n.trim().parse().ok())
            .unwrap_or(0);
        (0..count)
            .map(|n| {
                let argv =
                    std::fs::read(directory.join(format!("calls/{n}.argv"))).unwrap_or_default();
                let mut arguments: Vec<&[u8]> = argv.split(|b| *b == 0).collect();
                if arguments.last().is_some_and(|last| last.is_empty()) {
                    arguments.pop();
                }
                Json::Array(
                    arguments
                        .iter()
                        .map(|argument| {
                            Json::String(self.virtual_path(&String::from_utf8_lossy(argument)))
                        })
                        .collect(),
                )
            })
            .collect()
    }

    /// Real paths of the mounted directories as TYPO3 sees them.
    fn virtual_path(&self, value: &str) -> String {
        let mut value = value.to_string();
        for (prefix, directory) in [
            ("/instance/", self.instance.path()),
            (DIRECT_PATH, self.direct.path()),
        ] {
            value = value.replace(&format!("{}/", directory.display()), prefix);
        }
        value
    }
}

fn set_mtime(path: &Path, mtime: i64) {
    let file = std::fs::File::options()
        .write(true)
        .open(path)
        .expect("file");
    file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(mtime as u64))
        .expect("mtime");
}

/// `normalizeString()` of the oracle (without the paths, which the replay uses as they are).
fn normalize_string(value: &str, hashes: bool) -> String {
    thread_local! {
        static TEMPORARY_OUTPUT: regex::Regex = regex::Regex::new(r"[0-9a-f]{13}[0-9]\.[0-9]{8}\.tmp").expect("regex");
        static RANDOM: regex::Regex = regex::Regex::new(r"transient/[0-9a-f]{32}").expect("regex");
        static TEMPNAM: regex::Regex = regex::Regex::new(r"(fal-tempfile-|transient/[A-Za-z_-]*?)[0-9]{5,}").expect("regex");
        static HASH: regex::Regex = regex::Regex::new(r"/instance/typo3temp/assets/images/[0-9a-f]{32}").expect("regex");
        static HASH_KEY: regex::Regex = regex::Regex::new(r"^typo3temp/assets/images/[0-9a-f]{32}").expect("regex");
        static TOKEN: regex::Regex = regex::Regex::new(r"token=[0-9a-f]+").expect("regex");
    }
    let mut value =
        TEMPORARY_OUTPUT.with(|regex| regex.replace_all(value, "@uniqid.tmp").into_owned());
    value = RANDOM.with(|regex| regex.replace_all(&value, "transient/@random").into_owned());
    value = TEMPNAM.with(|regex| regex.replace_all(&value, "${1}@n").into_owned());
    if hashes {
        value = HASH.with(|regex| {
            regex
                .replace_all(&value, "/instance/typo3temp/assets/images/@hash")
                .into_owned()
        });
        value = HASH_KEY.with(|regex| {
            regex
                .replace_all(&value, "typo3temp/assets/images/@hash")
                .into_owned()
        });
    }
    TOKEN.with(|regex| regex.replace_all(&value, "token=@token").into_owned())
}

fn normalize(value: &Json, hashes: bool) -> Json {
    match value {
        Json::String(text) => Json::String(normalize_string(text, hashes)),
        Json::Array(items) => {
            Json::Array(items.iter().map(|item| normalize(item, hashes)).collect())
        }
        Json::Object(map) => Json::Object(
            map.iter()
                .map(|(key, value)| (normalize_string(key, hashes), normalize(value, hashes)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// An area, a file or a crop variant in a recorded configuration.
fn options(fal: &Fal, json: &Json, folder: &str) -> Result<Array, Error> {
    let mut result = Array::new();
    for (key, value) in json.as_object().into_iter().flatten() {
        let value = if let Some(area) = value.get("@area").and_then(Json::as_array) {
            let at = |index: usize| area.get(index).and_then(Json::as_f64).unwrap_or(0.0);
            Area::new(at(0), at(1), at(2), at(3)).to_value()
        } else if let Some(name) = value.get("@file").and_then(Json::as_str) {
            processing::file_value(fal_file(fal, folder, name)?)
        } else if value.get("@cropVariant").is_some() {
            php(value)
        } else if value.is_object() {
            Value::Array(options(fal, value, folder)?)
        } else {
            php(value)
        };
        result.insert(key.as_str(), value);
    }
    Ok(result)
}

fn fal_file(fal: &Fal, folder: &str, name: &str) -> Result<Rc<File>, Error> {
    match factory::retrieve_file_or_folder_object(fal, &format!("fileadmin/{folder}/{name}"))? {
        Some(FileOrFolder::File(AnyFile::File(file))) => Ok(file),
        _ => Err(Error::unsupported(format!(
            "no file fileadmin/{folder}/{name}"
        ))),
    }
}

fn exception(error: &Error) -> Json {
    match error {
        Error::Exception {
            class,
            code,
            message,
        } => json!({"class": class, "code": code, "message": message}),
        other => json!({"unsupported": other.to_string()}),
    }
}

/// `GraphicalFunctions` called as the recording did; the entry as the oracle writes it.
fn direct_call(replay: &Replay, recorded: &Json) -> Json {
    let fal = replay.fal(recorded["processor"].as_str().unwrap_or_default());
    let call = recorded["call"].as_array().cloned().unwrap_or_default();
    let text = |index: usize| {
        call.get(index)
            .and_then(Json::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let path = |index: usize| format!("{DIRECT_PATH}{}", text(index));
    let mut functions = GraphicalFunctions::new(&fal);
    let result = (|| -> Result<Json, Error> {
        Ok(match text(0).as_str() {
            "resize" => {
                let options = options(&fal, &call[6], "")?;
                let result = functions.resize(
                    &path(1),
                    &text(2),
                    &php(&call[3]),
                    &php(&call[4]),
                    &text(5),
                    &options,
                    call[7].as_bool().unwrap_or(false),
                )?;
                result.map_or(Json::Null, |result| {
                    to_json(&Value::Array(result.to_legacy_array()))
                })
            }
            "convert" => functions
                .convert(&path(1), &text(2))?
                .map_or(Json::Null, |result| {
                    to_json(&Value::Array(result.to_legacy_array()))
                }),
            "identify" => functions
                .image_magick_identify(&path(1))?
                .map_or(Json::Null, |result| json!(result)),
            "dimensions" => functions
                .image_dimensions_array(&path(1))?
                .map_or(Json::Null, |result| to_json(&Value::Array(result))),
            "mask" => {
                let output = format!("/instance/typo3temp/{}", text(2));
                let options = options(&fal, &call[6], "")?;
                functions.mask(&path(1), &output, &path(3), &path(4), &text(5), &options)?;
                Json::Null
            }
            other => panic!("unknown call {other}"),
        })
    })();
    let mut entry = Map::new();
    entry.insert("processor".into(), recorded["processor"].clone());
    entry.insert("call".into(), recorded["call"].clone());
    match result {
        Ok(result) => entry.insert("result".into(), result),
        Err(error) => entry.insert("exception".into(), exception(&error)),
    };
    let commands: Vec<Json> = functions
        .im_commands
        .iter()
        .map(|(output, command)| json!([output, command]))
        .collect();
    entry.insert("commands".into(), Json::Array(commands));
    entry.insert("executions".into(), Json::Array(replay.executions()));
    if text(0) == "mask" {
        let output = replay
            .environment
            .real_path(&format!("/instance/typo3temp/{}", text(2)));
        let value = std::fs::read(&output)
            .ok()
            .map(|content| json!({"size": content.len(), "sha1": sha1_hex(&content)}));
        entry.insert("output".into(), value.unwrap_or(Json::Null));
        let _ = std::fs::remove_file(output);
    }
    normalize(&Json::Object(entry), false)
}

fn sha1_hex(content: &[u8]) -> String {
    sha1::Sha1::digest(content)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The parts of a recorded direct call the replay reproduces: identify results lose the third
/// element of `IM_commands`, the outputs of executions are what the fake binary writes.
fn comparable_direct(recorded: &Json) -> Json {
    let mut entry = recorded.clone();
    if let Some(commands) = entry["commands"].as_array_mut() {
        for command in commands.iter_mut() {
            if let Some(parts) = command.as_array_mut() {
                parts.truncate(2);
            }
        }
    }
    entry["executions"] = Json::Array(
        recorded["executions"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|execution| execution["argv"].clone())
            .collect(),
    );
    entry
}

fn processed_file_rows(replay: &Replay) -> Map<String, Json> {
    let rows = replay
        .connection
        .fetch_all("SELECT * FROM sys_file_processedfile ORDER BY uid", &[])
        .expect("rows");
    rows.iter()
        .map(|row| {
            let uid = row["uid"].as_int().to_string();
            let fields: Map<String, Json> = row
                .iter()
                .filter(|(column, _)| !matches!(column.as_str(), "tstamp" | "crdate"))
                .map(|(column, value)| {
                    let value = match value {
                        DbValue::Null => Json::Null,
                        DbValue::Int(i) => json!(i),
                        DbValue::Float(f) => json!(f),
                        DbValue::Text(text) => Json::String(text.clone()),
                        DbValue::Bool(b) => json!(b),
                        DbValue::Blob(bytes) => {
                            Json::String(String::from_utf8_lossy(bytes).into_owned())
                        }
                    };
                    (column.clone(), value)
                })
                .collect();
            (uid, Json::Object(fields))
        })
        .collect()
}

/// The processed files, the images of `typo3temp/` and the temporary files (as the oracle lists
/// them).
fn files(replay: &Replay) -> Map<String, Json> {
    fn walk(
        directory: &Path,
        relative: &str,
        files: &mut std::collections::BTreeMap<String, Json>,
    ) {
        let Ok(entries) = std::fs::read_dir(directory) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = entry.path();
            let relative = format!("{relative}/{name}");
            if path.is_dir() {
                walk(&path, &relative, files);
            } else if !relative.starts_with("fileadmin/") || relative.contains("/_processed_/") {
                let content = std::fs::read(&path).unwrap_or_default();
                files.insert(
                    relative,
                    json!({"size": content.len(), "sha1": sha1_hex(&content)}),
                );
            }
        }
    }
    let root = replay.instance.path();
    let mut files = std::collections::BTreeMap::new();
    for base in ["fileadmin", "typo3temp/assets", "typo3temp/var/transient"] {
        walk(&root.join(base), base, &mut files);
    }
    for entry in std::fs::read_dir(root.join("typo3temp"))
        .into_iter()
        .flatten()
        .flatten()
    {
        if entry.path().is_file() {
            let content = std::fs::read(entry.path()).unwrap_or_default();
            files.insert(
                format!("typo3temp/{}", entry.file_name().to_string_lossy()),
                json!({"size": content.len(), "sha1": sha1_hex(&content)}),
            );
        }
    }
    files.into_iter().collect()
}

/// `normalizeChecksums()` of the oracle: rows of masked images have volatile checksums.
fn normalize_checksums(entry: &mut Json) {
    let mut checksums = Vec::new();
    if let Some(rows) = entry["rows"].as_object_mut() {
        for row in rows.values_mut() {
            if row["configuration"]
                .as_str()
                .is_some_and(|configuration| configuration.contains("\"maskImage\""))
            {
                if let Some(checksum) = row["checksum"].as_str() {
                    checksums.push(checksum.to_string());
                }
                row["configuration"] = json!("@configuration");
                row["configurationsha1"] = json!("@configuration");
            }
        }
    }
    fn replace(value: &Json, checksums: &[String]) -> Json {
        let apply = |text: &str| {
            checksums.iter().fold(text.to_string(), |text, checksum| {
                text.replace(checksum.as_str(), "@checksum")
            })
        };
        match value {
            Json::String(text) => Json::String(apply(text)),
            Json::Array(items) => {
                Json::Array(items.iter().map(|item| replace(item, checksums)).collect())
            }
            Json::Object(map) => Json::Object(
                map.iter()
                    .map(|(key, value)| (apply(key), replace(value, checksums)))
                    .collect(),
            ),
            other => other.clone(),
        }
    }
    *entry = replace(entry, &checksums);
}

fn changes(from: &Map<String, Json>, to: &Map<String, Json>) -> Json {
    let mut changes = Map::new();
    for (key, value) in to {
        if from.get(key) != Some(value) {
            changes.insert(key.clone(), value.clone());
        }
    }
    for key in from.keys() {
        if !to.contains_key(key) {
            changes.insert(key.clone(), Json::Null);
        }
    }
    Json::Object(changes)
}

/// `File::process()` as the recorded scenario did.
fn scenario(
    replay: &Replay,
    recorded: &Json,
    previous: &mut (Map<String, Json>, Map<String, Json>),
) -> Json {
    let processor = recorded["processor"].as_str().unwrap_or_default();
    let folder = recorded["folder"].as_str().unwrap_or_default();
    let scenario = recorded["scenario"].as_array().cloned().unwrap_or_default();
    let mut fal = replay.fal(processor);
    if scenario[3].as_bool().unwrap_or(false) {
        fal.request = Some(Request {
            application: ApplicationType::Backend,
            entry_script_url: "http:///typo3/index.php".into(),
            eid: false,
        });
        fal.backend_uri_builder = Some(Box::new(|route, parameters| {
            assert_eq!(route, "image_processing");
            let query: Vec<String> = parameters
                .iter()
                .map(|(name, value)| format!("{name}={value}"))
                .collect();
            Ok(format!(
                "http:///typo3/image/process?token=0123456789abcdef&{}",
                query.join("&")
            ))
        }));
    }
    let name = scenario[0].as_str().unwrap_or_default();
    let task_type = scenario[1].as_str().unwrap_or_default();
    let result = (|| -> Result<Json, Error> {
        let file = fal_file(&fal, folder, name)?;
        let mut configuration = options(&fal, &scenario[2], folder)?;
        if let Some(Value::Array(crop)) = configuration.get(&typo3_php::Key::from("crop"))
            && let Some(Value::Array(variant)) = crop.get(&typo3_php::Key::from("@cropVariant"))
        {
            let json = variant
                .values()
                .next()
                .map(typo3_resource::values::string)
                .unwrap_or_default();
            let id = variant
                .values()
                .nth(1)
                .map(typo3_resource::values::string)
                .unwrap_or_default();
            let area = CropVariantCollection::create(&json, &Array::new())
                .crop_area(&id)
                .make_absolute_based_on_file(&fal, &file)?;
            configuration.insert("crop", area.to_value());
        }
        let mut processed = file.process(&fal, task_type, &configuration)?;
        if scenario.get(4).and_then(Json::as_str) == Some("process") {
            processed = processing::process_deferred(&fal, processed.uid())?;
        }
        Ok(json!({
            "uid": processed.uid(),
            "identifier": processed.identifier(),
            "name": processed.name(),
            "usesOriginalFile": processed.uses_original_file(),
            "publicUrl": processed.public_url(&fal)?,
            "width": to_json(&processed.property(&fal, "width")?),
            "height": to_json(&processed.property(&fal, "height")?),
            "checksum": to_json(&processed.property(&fal, "checksum")?),
            "exists": processed.exists(&fal)?,
            "isProcessed": processed.is_processed(&fal)?,
        }))
    })();
    let mut entry = Map::new();
    entry.insert("processor".into(), recorded["processor"].clone());
    entry.insert("folder".into(), recorded["folder"].clone());
    entry.insert("scenario".into(), recorded["scenario"].clone());
    match result {
        Ok(result) => entry.insert("result".into(), result),
        Err(error) => entry.insert("exception".into(), exception(&error)),
    };
    entry.insert("executions".into(), Json::Array(replay.executions()));
    entry.insert("rows".into(), Json::Object(processed_file_rows(replay)));
    entry.insert("files".into(), Json::Object(files(replay)));
    let mut entry = normalize(&Json::Object(entry), true);
    normalize_checksums(&mut entry);
    entry["volatile"] = recorded["volatile"].clone();
    let rows = entry["rows"].as_object().cloned().unwrap_or_default();
    let files = entry["files"].as_object().cloned().unwrap_or_default();
    entry["rows"] = changes(&previous.0, &rows);
    entry["files"] = changes(&previous.1, &files);
    *previous = (rows, files);
    entry
}

/// The recorded scenario as the replay produces it: lists of changes are objects, executions
/// their arguments.
fn comparable_scenario(recorded: &Json) -> Json {
    let mut entry = recorded.clone();
    for key in ["rows", "files"] {
        if entry[key].as_array().is_some_and(Vec::is_empty) {
            entry[key] = Json::Object(Map::new());
        }
    }
    entry["executions"] = Json::Array(
        recorded["executions"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|execution| execution["argv"].clone())
            .collect(),
    );
    entry
}

fn difference(expected: &Json, actual: &Json) -> String {
    let mut text = String::new();
    if let (Some(expected), Some(actual)) = (expected.as_object(), actual.as_object()) {
        for key in expected.keys().chain(actual.keys()) {
            if expected.get(key) != actual.get(key) && !text.contains(&format!("[{key}]")) {
                text.push_str(&format!(
                    "[{key}]\n  expected: {}\n  actual:   {}\n",
                    expected.get(key).map(Json::to_string).unwrap_or_default(),
                    actual.get(key).map(Json::to_string).unwrap_or_default()
                ));
            }
        }
    }
    text.chars().take(6000).collect()
}

/// Runs the recording; the differences of every call and scenario.
fn replay_recording(recording: &Json) -> (usize, Vec<String>) {
    let replay = Replay::new(recording);
    let mut problems = Vec::new();
    let mut count = 0;
    for recorded in recording["direct"].as_array().into_iter().flatten() {
        count += 1;
        replay.expect_executions(
            recorded["executions"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default(),
        );
        let actual = direct_call(&replay, recorded);
        let expected = comparable_direct(recorded);
        if actual != expected {
            problems.push(format!(
                "direct {} {}:\n{}",
                recorded["processor"],
                recorded["call"],
                difference(&expected, &actual)
            ));
        }
    }
    let mtime = recording["mtime"].as_i64().unwrap_or(0);
    let mut previous = (Map::new(), Map::new());
    let mut provided = Vec::new();
    for recorded in recording["scenarios"].as_array().into_iter().flatten() {
        count += 1;
        let folder = recorded["folder"].as_str().unwrap_or_default().to_string();
        if !provided.contains(&folder) {
            provide_fal_fixtures(&replay, recording, &folder, mtime);
            provided.push(folder);
        }
        replay.expect_executions(
            recorded["executions"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default(),
        );
        let actual = scenario(&replay, recorded, &mut previous);
        let expected = comparable_scenario(recorded);
        if actual != expected {
            problems.push(format!(
                "scenario {} {}:\n{}",
                recorded["processor"],
                recorded["scenario"],
                difference(&expected, &actual)
            ));
        }
    }
    (count, problems)
}

/// The fixtures in `fileadmin/<folder>/`, indexed like the oracle does.
fn provide_fal_fixtures(replay: &Replay, recording: &Json, folder: &str, mtime: i64) {
    replay.mkdir(&format!("/instance/fileadmin/{folder}"));
    let fixtures = recording["fixtures"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    for (name, source) in &fixtures {
        let target = replay
            .environment
            .real_path(&format!("/instance/fileadmin/{folder}/{name}"));
        std::fs::copy(
            repository().join(source.as_str().unwrap_or_default()),
            &target,
        )
        .expect("fixture");
        set_mtime(&target, mtime);
    }
    let fal = replay.fal("GraphicsMagick");
    for name in fixtures.keys() {
        fal_file(&fal, folder, name).unwrap_or_else(|error| panic!("indexing {name}: {error}"));
    }
}

#[test]
fn image_processing_matches_the_recording() {
    let (count, problems) = replay_recording(&recording());
    assert!(
        problems.is_empty(),
        "{} of {count} differ:\n{}",
        problems.len(),
        problems.join("\n")
    );
}

/// `ResourceFactoryTest::retrieveFileOrFolderObjectThrowsExceptionFromPrivateExtensionResourceWhenExtensionIsNotPublic()`
/// as recorded. All places where a visitor could meet this error have their own exception around it, so only
/// this test sees the code.
#[test]
fn private_files_of_extensions_have_the_error_of_the_original() {
    const NAME: &str = "retrieveFileOrFolderObjectThrowsExceptionFromPrivateExtensionResourceWhenExtensionIsNotPublic";
    let recorded: Json =
        serde_json::from_str(include_str!("fixtures/ResourceFactory.json")).expect("JSON");
    let tests = recorded["tests"].as_array().expect("tests");
    let recorded = tests
        .iter()
        .find(|test| test["name"] == NAME)
        .expect("test");
    let expected = &recorded["exception"];
    let message = expected["message"].as_str().expect("message");
    let path = message.split('"').nth(1).expect("path");
    let replay = Replay::new(&recording());
    let mut fal = replay.fal("GraphicsMagick");
    fal.extension_url = Some(Rc::new(|_| Err("not public".into())));
    let error = factory::retrieve_file_or_folder_object(&fal, path).expect_err("private");
    assert_eq!(error.code(), expected["code"].as_i64().expect("code"));
    assert_eq!(error.class(), expected["class"].as_str());
    assert_eq!(error.message(), message);
}
