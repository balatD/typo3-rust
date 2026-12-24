//! Finds and parses the YAML files of an extension in its directory. Those of the system extensions
//! are embedded.

use typo3_core::package::Package;

use crate::{Error, Value};

include!(concat!(env!("OUT_DIR"), "/files.rs"));

/// The embedded files below `<extension key>/<directory>/`.
fn embedded(prefix: &str) -> &'static [(&'static str, &'static str)] {
    let start = FILES.partition_point(|(path, _)| *path < prefix);
    let files = &FILES[start..];
    &files[..files.partition_point(|(path, _)| path.starts_with(prefix))]
}

/// Parses a file. One that `typo3-rust convert` could not translate completely is an error.
fn parse(source: &str) -> Result<Value, Error> {
    let value =
        typo3_site::yaml::parse(source, false).map_err(|error| Error::new(error.message))?;
    match unfinished(&value) {
        Some(entry) => {
            let entry = entry.get(0).unwrap_or(entry);
            let get = |name: &str| entry.get(name).map_or(String::new(), Value::to_php_string);
            Err(Error::new(format!(
                "unfinished, line {} of the PHP file has no counterpart: {}",
                get("line"),
                get("reason")
            )))
        }
        None => Ok(value),
    }
}

/// The first `$unfinished` in a value.
fn unfinished(value: &Value) -> Option<&Value> {
    let array = value.as_array()?;
    array
        .get("$unfinished")
        .or_else(|| array.values().find_map(unfinished))
}

/// The value of a configuration file, `None` when the extension does not have it. `name` is the
/// path in the extension without suffix, e.g. "Configuration/Backend/Routes".
///
/// A file that only exists in PHP is an error.
pub fn load(package: &Package, name: &str) -> Result<Option<Value>, Error> {
    let file = format!("EXT:{}/{name}.yaml", package.key);
    let path = format!("{}{name}.yaml", package.path);
    let source = if std::path::Path::new(&path).is_file() {
        Some(
            std::fs::read_to_string(&path)
                .map_err(|error| Error::new(format!("{file}: {error}")))?,
        )
    } else {
        let path = format!("{}/{name}.yaml", package.key);
        FILES
            .binary_search_by(|(file, _)| (*file).cmp(path.as_str()))
            .ok()
            .map(|index| FILES[index].1.to_string())
    };
    let Some(source) = source else {
        if std::path::Path::new(&format!("{}{name}.php", package.path)).is_file() {
            return Err(Error::new(format!(
                "unsupported: EXT:{}/{name}.php has no YAML file",
                package.key
            )));
        }
        return Ok(None);
    };
    parse(&source).map(Some).map_err(|error| error.at(file))
}

/// The names for [`load()`] of the files directly in a directory of the extension, sorted by file
/// name. PHP files without a YAML file are included, so that loading them reports them.
pub fn list(package: &Package, directory: &str) -> Result<Vec<String>, Error> {
    let mut names = Vec::new();
    let path = format!("{}{directory}", package.path);
    if std::path::Path::new(&path).is_dir() {
        let error = |error: std::io::Error| Error::new(format!("{path}: {error}"));
        for entry in std::fs::read_dir(&path).map_err(error)? {
            let file = entry.map_err(error)?.file_name();
            let file = file.to_string_lossy();
            if let Some(name) = file.strip_suffix(".yaml").or(file.strip_suffix(".php")) {
                names.push(format!("{directory}/{name}"));
            }
        }
    }
    for (path, _) in embedded(&format!("{}/{directory}/", package.key)) {
        let name = &path[package.key.len() + 1..path.len() - ".yaml".len()];
        if !name[directory.len() + 1..].contains('/') {
            names.push(name.to_string());
        }
    }
    // The order of the file names, not of the names: "a-b.php" comes before "a.php"
    names.sort_by_cached_key(|name| format!("{name}."));
    names.dedup();
    Ok(names)
}

/// The value of a file of the instance, `None` when it does not exist. `path` has no suffix.
pub(crate) fn load_path(path: &str) -> Result<Option<Value>, Error> {
    let file = format!("{path}.yaml");
    if !std::path::Path::new(&file).is_file() {
        if std::path::Path::new(&format!("{path}.php")).is_file() {
            return Err(Error::new(format!(
                "unsupported: {path}.php has no YAML file"
            )));
        }
        return Ok(None);
    }
    let source =
        std::fs::read_to_string(&file).map_err(|error| Error::new(format!("{file}: {error}")))?;
    parse(&source).map(Some).map_err(|error| error.at(file))
}
