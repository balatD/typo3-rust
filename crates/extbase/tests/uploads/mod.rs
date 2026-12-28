//! The uploaded files of recorded requests, as `oracle/ExtbaseRecording.php` provides them.

use std::path::Path;

use serde_json::{Value as Json, json};
use sha1::Digest;
use typo3_core::Environment;
use typo3_database::{Connection, Value};
use typo3_resource::UploadedFile;

/// The files by form field, each with its `source` below the repository and client `name`.
pub fn files(
    files: &Json,
    environment: &Environment,
    directory: &Path,
) -> Vec<(String, UploadedFile)> {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let files = files.as_object().into_iter().flatten().enumerate();
    files
        .map(|(index, (field, file))| {
            let path = format!("typo3temp/upload-{index}");
            let copy = directory.join(&path);
            std::fs::create_dir_all(directory.join("typo3temp")).unwrap();
            std::fs::copy(repository.join(file["source"].as_str().unwrap()), &copy).unwrap();
            let copy = std::fs::File::options().write(true).open(copy).unwrap();
            let mtime = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_733_400_000);
            copy.set_modified(mtime).unwrap();
            let file = UploadedFile {
                temporary_path: format!("{}/{path}", environment.public_path),
                size: copy.metadata().unwrap().len() as i64,
                error: file["error"].as_i64().unwrap_or(0),
                client_filename: file["name"].as_str().unwrap().to_owned(),
                client_media_type: "application/octet-stream".into(),
                is_array: false,
            };
            (field.clone(), file)
        })
        .collect()
}

/// The records of `extbase_upload` with their files, and the files on the disk.
pub fn observed(connection: &Connection, environment: &Environment) -> Vec<(&'static str, Json)> {
    let rows = |sql: &str| -> Json {
        let rows = connection.fetch_all(sql, &[]).unwrap().into_iter();
        rows.map(|row| {
            row.into_iter()
                .map(|(column, value)| {
                    let value = match value {
                        Value::Null => Json::Null,
                        Value::Int(int) => int.into(),
                        Value::Float(float) => float.into(),
                        Value::Text(text) => text.into(),
                        Value::Bool(b) => Json::Bool(b),
                        Value::Blob(blob) => String::from_utf8(blob).unwrap().into(),
                    };
                    (column, value)
                })
                .collect::<serde_json::Map<String, Json>>()
        })
        .collect()
    };
    let path = format!("{}/fileadmin/user_upload", environment.public_path);
    let mut stored: Vec<String> = std::fs::read_dir(environment.real_path(&path))
        .into_iter()
        .flatten()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_file())
        .map(|path| {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            format!(
                "{name} {:x}",
                sha1::Sha1::digest(std::fs::read(&path).unwrap())
            )
        })
        .collect();
    stored.sort();
    vec![
        (
            "items",
            rows("SELECT * FROM tx_extbaseupload_domain_model_singlefile ORDER BY uid"),
        ),
        (
            "files",
            rows(
                "SELECT uid, pid, missing, storage, type, identifier, identifier_hash, folder_hash, extension, mime_type, name, sha1, size, modification_date FROM sys_file WHERE identifier LIKE '/user_upload/%' ORDER BY uid",
            ),
        ),
        (
            "references",
            rows("SELECT * FROM sys_file_reference ORDER BY uid"),
        ),
        ("stored", json!(stored)),
    ]
}
