//! `system/settings.yaml` of an instance whose configuration is still the snapshot of PHP
//! (`confVars` in `instance.json`).

use std::io::{ErrorKind, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use serde_json::Value as Json;

use crate::array::at;
use crate::localconf::{Site, create, create_with};
use crate::system::STRIP_PARAMETERS;
use crate::{Array, Error, Key, Value};

/// Set by the snapshot, whatever the instance has.
const SNAPSHOT_KEYS: [&str; 2] = ["displayErrors", "debugExceptionHandler"];

/// Writes the settings that make [`create()`] return the values of the snapshot. Returns false when
/// there is a `settings.yaml` already, which is not touched but has to have the same encryption key:
/// sessions and form tokens depend on it.
///
/// Nothing is written when a value of the snapshot cannot be kept; the error names it.
pub fn write(site: Site, conf_vars: &Json) -> Result<bool, Error> {
    let recorded = match value(conf_vars) {
        Value::Array(recorded) => recorded,
        _ => return Err(Error::new("confVars is not an object")),
    };
    let key =
        encryption_key(&recorded).ok_or_else(|| Error::new("confVars has no encryption key"))?;
    if Path::new(site.config_path)
        .join("system/settings.yaml")
        .exists()
    {
        return check_existing(site, &key).map(|()| false);
    }

    let settings = from_snapshot(site, &recorded)?;
    if create_file(site.config_path, &settings)? {
        return Ok(true);
    }
    check_existing(site, &key).map(|()| false)
}

/// Creates `system/settings.yaml`, readable only for its owner. Returns false when it exists.
pub fn create_file(config_path: &str, settings: &Array) -> Result<bool, Error> {
    let directory = Path::new(config_path).join("system");
    let path = directory.join("settings.yaml");
    let yaml = typo3_site::yaml_dump::dump(&settings.clone().into(), false);
    if typo3_site::yaml::parse(&yaml, false).ok() != Some(settings.clone().into()) {
        return Err(Error::new("the settings do not survive as YAML"));
    }
    let error = |error: std::io::Error| Error::new(format!("{}: {error}", path.display()));
    std::fs::create_dir_all(&directory).map_err(error)?;
    match write_new(&path, &yaml) {
        Ok(()) => Ok(true),
        Err(failure) if failure.kind() == ErrorKind::AlreadyExists && path.exists() => Ok(false),
        Err(failure) => Err(error(failure)),
    }
}

/// Creates the file with its whole content at once, readable only for the owner. An existing file
/// is an error.
fn write_new(path: &Path, content: &str) -> std::io::Result<()> {
    let temporary = path.with_extension(format!("yaml.{}", std::process::id()));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temporary)?;
    let result = file
        .write_all(content.as_bytes())
        .and_then(|()| file.sync_all())
        // Unlike a rename, a link never replaces a file
        .and_then(|()| std::fs::hard_link(&temporary, path));
    std::fs::remove_file(&temporary)?;
    result
}

fn encryption_key(conf: &Array) -> Option<String> {
    at(conf, &["SYS", "encryptionKey"])
        .and_then(Value::as_str)
        .filter(|key| !key.is_empty())
        .map(str::to_string)
}

fn check_existing(site: Site, key: &str) -> Result<(), Error> {
    if encryption_key(&create(site)?.conf).as_deref() == Some(key) {
        return Ok(());
    }
    Err(Error::new(format!(
        "{}/system/settings.yaml has another encryption key than instance.json",
        site.config_path
    )))
}

/// The settings that differ from what the instance has without any.
fn from_snapshot(site: Site, recorded: &Array) -> Result<Array, Error> {
    let mut recorded = recorded.clone();
    let mut base = create_with(site, &Array::new().into())?.conf;
    // Otherwise the settings would remove them
    for conf in [&mut recorded, &mut base] {
        if let Some(Value::Array(system)) = conf.get_mut("SYS") {
            for key in SNAPSHOT_KEYS {
                system.remove(key);
            }
        }
    }
    let mut settings = Array::new();
    for (group, recorded) in recorded.iter() {
        if let Some(changed) = changed(base.get(group.clone()), recorded, is_complete(group)) {
            settings.insert(group.clone(), changed);
        }
    }

    let result = create_with(site, &settings.clone().into())?.conf;
    let mut lost = Vec::new();
    for (group, recorded) in recorded.iter() {
        let remaining = changed(result.get(group.clone()), recorded, is_complete(group));
        if let Some(remaining) = remaining {
            add_paths(&remaining, group.to_php_string(), &mut lost);
        }
    }
    lost.retain(|path| {
        !SNAPSHOT_KEYS
            .iter()
            .any(|key| path == &format!("SYS/{key}"))
    });
    if lost.is_empty() {
        return Ok(settings);
    }
    Err(Error::new(format!(
        "settings.yaml cannot keep these values of instance.json, write it by hand: {}",
        lost.join(", ")
    )))
}

/// The snapshot has only two keys of EXTCONF, and in EXTENSIONS only what PHP had filled by then.
fn is_complete(group: &Key) -> bool {
    !matches!(group.as_str(), Some("EXTCONF" | "EXTENSIONS"))
}

/// What has to be merged into the base to get the recorded value, `None` when they are equal.
/// Entries that are not recorded are removed if the recorded value is complete.
fn changed(base: Option<&Value>, recorded: &Value, is_complete: bool) -> Option<Value> {
    let (base, entries) = match (base, recorded) {
        (Some(Value::Array(base)), Value::Array(entries)) => (base, entries),
        // JSON has no difference between 1 and 1.0
        (Some(Value::Float(base)), Value::Int(int)) if *base == *int as f64 => return None,
        (Some(base), _) if base == recorded => return None,
        _ => return Some(recorded.clone()),
    };
    let mut result = Array::new();
    for (key, recorded) in entries.iter() {
        if let Some(changed) = changed(base.get(key.clone()), recorded, true) {
            let is_replaced = key.as_str() == Some(STRIP_PARAMETERS);
            let value = if is_replaced {
                recorded.clone()
            } else {
                changed
            };
            result.insert(key.clone(), value);
        }
    }
    if is_complete {
        for key in base
            .keys()
            .filter(|key| !entries.contains_key((*key).clone()))
        {
            result.insert(key.clone(), "__UNSET".into());
        }
    }
    (!result.is_empty()).then(|| result.into())
}

fn add_paths(value: &Value, path: String, paths: &mut Vec<String>) {
    match value {
        Value::Array(entries) if !entries.is_empty() => {
            for (key, value) in entries.iter() {
                add_paths(value, format!("{path}/{}", key.to_php_string()), paths);
            }
        }
        _ => paths.push(path),
    }
}

/// A JSON value as value of the configuration.
pub fn value(json: &Json) -> Value {
    match json {
        Json::Null => Value::Null,
        Json::Bool(value) => Value::Bool(*value),
        Json::Number(number) => match number.as_i64() {
            Some(int) => Value::Int(int),
            None => Value::Float(number.as_f64().unwrap_or_default()),
        },
        Json::String(value) => value.as_str().into(),
        Json::Array(values) => Array::list(values.iter().map(self::value)).into(),
        Json::Object(entries) => Value::Array(
            entries
                .iter()
                .map(|(key, value)| (Key::from(key.as_str()), self::value(value)))
                .collect(),
        ),
    }
}
