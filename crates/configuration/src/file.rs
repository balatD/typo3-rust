//! Finds and parses the YAML files of an extension: those of the system extensions are embedded,
//! any other extension has them in its own directory.

use typo3_core::package::Package;

use crate::{Error, Value};

include!(concat!(env!("OUT_DIR"), "/files.rs"));

/// The embedded files below `<extension key>/<directory>/`.
fn embedded(prefix: &str) -> &'static [(&'static str, &'static str)] {
    let start = FILES.partition_point(|(path, _)| *path < prefix);
    let files = &FILES[start..];
    &files[..files.partition_point(|(path, _)| path.starts_with(prefix))]
}

fn is_system_extension(key: &str) -> bool {
    !embedded(&format!("{key}/")).is_empty()
}

/// The value of a configuration file, `None` when the extension does not have it. `name` is the
/// path in the extension without suffix, e.g. "Configuration/Backend/Routes".
///
/// A file that only exists in PHP is an error.
pub fn load(package: &Package, name: &str) -> Result<Option<Value>, Error> {
    let file = format!("EXT:{}/{name}.yaml", package.key);
    let path = format!("{}{name}.yaml", package.path);
    let source = if is_system_extension(&package.key) {
        let path = format!("{}/{name}.yaml", package.key);
        FILES
            .binary_search_by(|(file, _)| (*file).cmp(path.as_str()))
            .ok()
            .map(|index| FILES[index].1.to_string())
    } else if std::path::Path::new(&path).is_file() {
        Some(
            std::fs::read_to_string(&path)
                .map_err(|error| Error::new(format!("{file}: {error}")))?,
        )
    } else {
        None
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
    typo3_site::yaml::parse(&source, false)
        .map(Some)
        .map_err(|error| Error::new(format!("{file}: {}", error.message)))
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
    typo3_site::yaml::parse(&source, false)
        .map(Some)
        .map_err(|error| Error::new(format!("{file}: {}", error.message)))
}
