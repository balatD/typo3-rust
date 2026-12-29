//! Translates the PHP configuration of an extension to YAML. Rust code reads it. Only what that does
//! not understand goes to the converter in PHP (`crates/configuration/converter`), in a container
//! without network that can write nothing.

use std::io::{ErrorKind, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{Value as Json, json};
use typo3_configuration::php::scan::{Code, scan};
use typo3_configuration::php::{Classes, Kind, Unfinished, added, translate, write};
use typo3_configuration::uncalled::{Registration, registrations_of};
use typo3_configuration::{Array, Key, Value, from_json, outdated};
use typo3_server::environment::to_json;

use crate::files::{canonical, failed};

const IMAGE: &str = "php:8.3-cli";
const TABLES: &str = "Configuration/TCA/";
const OVERRIDES: &str = "Configuration/TCA/Overrides/";

/// The largest file and the most files of a configuration.
const SIZE: u64 = 4 * 1024 * 1024;
const FILES: usize = 5000;

/// A YAML file for a PHP file.
#[derive(Debug, Clone, PartialEq)]
pub struct ConvertedFile {
    /// In the extension, without suffix.
    pub name: String,
    pub value: Value,
    /// `Translation::partial`
    pub partial: Option<Value>,
    pub unfinished: Vec<Unfinished>,
    /// Whether the converter in PHP was needed.
    pub is_from_php: bool,
}

impl ConvertedFile {
    pub fn yaml(&self) -> String {
        write(
            &self.value,
            !matches!(Kind::of(&self.name), Kind::Data | Kind::Policies),
        )
    }
}

/// What became of the configuration of an extension.
#[derive(Debug, Default)]
pub struct Conversion {
    pub key: String,
    pub files: Vec<ConvertedFile>,
    /// Changes of outdated TCA.
    pub migrations: Vec<String>,
    /// Outdated TCA that stays, with the name of the file.
    pub outdated: Vec<(String, String)>,
    /// Files that are not translated, with the reason.
    pub notes: Vec<String>,
    pub code: Code,
    /// Why the converter in PHP was needed and did not run.
    pub container_error: Option<String>,
}

impl Conversion {
    /// What the extension registers and no Rust code calls.
    pub fn registrations(&self) -> Vec<Registration> {
        let find = |name: &str| self.files.iter().find(|file| file.name == name);
        let overrides = self.files.iter();
        let overrides: Vec<Value> = overrides
            .filter(|file| file.name.starts_with(OVERRIDES))
            .map(|file| file.value.clone())
            .collect();
        registrations_of(
            &self.key,
            find("ext_localconf").map(|file| &file.value),
            find("Configuration/RequestMiddlewares").map(|file| &file.value),
            &overrides,
        )
    }

    pub fn unfinished(&self) -> usize {
        self.files.iter().map(|file| file.unfinished.len()).sum()
    }
}

/// Reads the configuration of an extension. `others` are extensions whose classes it may name. The
/// container is only used when it is needed.
pub fn convert(
    directory: &Path,
    others: &[PathBuf],
    repository: &Path,
    may_use_container: bool,
) -> Result<Conversion, String> {
    let directory = canonical(directory)?;
    let key = extension_key(&directory);
    let mut classes = Classes::default();
    classes.add(&directory);
    classes.add_all(&repository.join("typo3/sysext"));
    for other in others {
        classes.add(other);
    }
    let mut conversion = Conversion {
        code: scan(&key, &directory, &classes),
        key,
        ..Conversion::default()
    };
    let mut names = Vec::new();
    collect(&directory, Path::new("Configuration"), &mut names)?;
    if directory.join("ext_localconf.php").is_file() {
        names.push("ext_localconf".to_string());
    }
    names.sort();
    for name in names {
        if let Some(note) = note(&name) {
            conversion.notes.push(note);
            continue;
        }
        let source = read_file(&directory, &format!("{name}.php"))?;
        let translation = translate(&source, Kind::of(&name), &classes);
        conversion.files.push(ConvertedFile {
            name,
            value: translation.value,
            partial: translation.partial,
            unfinished: translation.unfinished,
            is_from_php: false,
        });
    }
    for (file, reason) in [
        (
            "ext_tables.php",
            "not used. Settings of TYPO3_CONF_VARS belong in ext_localconf.yaml, tables in Configuration/TCA.",
        ),
        (
            "ext_emconf.php",
            "not used. The composer.json needs \"version\" and extra.typo3/cms.Package.providesPackages.",
        ),
    ] {
        if directory.join(file).is_file() {
            conversion.notes.push(format!("{file}: {reason}"));
        }
    }
    if conversion.unfinished() > 0 {
        let result = match may_use_container {
            true => use_php(&mut conversion, &directory, others, repository),
            false => Err("it was not asked for".to_string()),
        };
        conversion.container_error = result.err();
    }
    let is_tca = |file: &&mut ConvertedFile| file.name.starts_with("Configuration/TCA/");
    for file in conversion.files.iter_mut().filter(is_tca) {
        for value in std::iter::once(&mut file.value).chain(&mut file.partial) {
            with_data_structure(value);
        }
    }
    let tables = finished_tables(&conversion);
    if !outdated(&tables).is_empty() {
        let result = match may_use_container {
            true => migrate(&mut conversion, &tables, repository),
            false => Err("it was not asked for".to_string()),
        };
        if let Err(error) = result {
            conversion.container_error = Some(error);
        }
    }
    find_outdated(&mut conversion);
    Ok(conversion)
}

/// `TcaMigration::migrateSingleDataStructureConfiguration()`, also in files that change tables: the only
/// entry of `ds` takes its place. Without that no form with the field can be opened.
fn with_data_structure(value: &mut Value) {
    let Value::Array(array) = value else {
        return;
    };
    let is_flex = array.get("type").and_then(Value::as_str) == Some("flex");
    let only = match array.get("ds") {
        Some(Value::Array(structures)) if is_flex && structures.len() == 1 => {
            structures.values().next().cloned()
        }
        _ => None,
    };
    if let Some(only) = only {
        array.insert("ds", only);
    }
    let keys: Vec<Key> = array.keys().cloned().collect();
    for key in keys {
        if let Some(value) = array.get_mut(key) {
            with_data_structure(value);
        }
    }
}

/// The PHP files below a directory of the extension, without suffix. Links are not followed.
fn collect(root: &Path, relative: &Path, names: &mut Vec<String>) -> Result<(), String> {
    let directory = root.join(relative);
    if !directory.symlink_metadata().is_ok_and(|data| data.is_dir()) {
        return Ok(());
    }
    for entry in std::fs::read_dir(&directory).map_err(failed(&directory))? {
        let entry = entry.map_err(failed(&directory))?;
        let kind = entry.file_type().map_err(failed(&directory))?;
        let path = relative.join(entry.file_name());
        if kind.is_dir() && path.components().count() < 20 {
            collect(root, &path, names)?;
        } else if kind.is_file()
            && let Some(name) = path.to_str().and_then(|path| path.strip_suffix(".php"))
        {
            names.push(name.to_string());
        }
        if names.len() > FILES {
            return Err(format!("{}: too many files", directory.display()));
        }
    }
    Ok(())
}

/// Reads a file of the extension, but none a link leads to elsewhere.
fn read_file(root: &Path, name: &str) -> Result<Vec<u8>, String> {
    let path = canonical(&root.join(name))?;
    if !path.starts_with(root) {
        return Err(format!("{name}: a link that leaves the extension"));
    }
    if path.metadata().map_err(failed(&path))?.len() > SIZE {
        return Err(format!("{name}: larger than 4 MiB"));
    }
    std::fs::read(&path).map_err(failed(&path))
}

/// Why a file is not translated.
fn note(name: &str) -> Option<String> {
    if name == "Configuration/Services" {
        return Some("Configuration/Services.php: services are Rust code, there is no YAML file for it. Event listeners it registers are not in the list.".into());
    }
    let below = ["Configuration/TCA/", "Configuration/SiteConfiguration/"];
    let rest = below
        .iter()
        .find_map(|directory| name.strip_prefix(directory))?;
    let rest = rest.strip_prefix("Overrides/").unwrap_or(rest);
    rest.contains('/').then(|| {
        format!("{name}.php: TYPO3 does not load files in this directory. Take over what other files use from it.")
    })
}

/// The own tables that are read completely, by name.
fn finished_tables(conversion: &Conversion) -> Array {
    let files = conversion.files.iter();
    let files = files.filter(|file| file.unfinished.is_empty());
    let tables = files.filter_map(|file| Some((table(&file.name)?.into(), file.value.clone())));
    tables.collect()
}

/// The table a file defines.
pub fn table(name: &str) -> Option<&str> {
    name.strip_prefix(TABLES)
        .filter(|table| !table.contains('/'))
}

fn find_outdated(conversion: &mut Conversion) {
    let mut found = Vec::new();
    for file in &conversion.files {
        let tables = if let Some(table) = table(&file.name) {
            [(table.into(), file.value.clone())].into_iter().collect()
        } else if file.name.starts_with(OVERRIDES) {
            // Parts of columns whose type is unknown say nothing
            let mut tables = added(&file.value);
            for table in tables.keys().cloned().collect::<Vec<_>>() {
                let table = tables.get_mut(table).and_then(Value::as_array_mut);
                let columns = table.and_then(|table| table.get_mut("columns"));
                if let Some(Value::Array(columns)) = columns {
                    let parts: Vec<_> = columns
                        .iter()
                        .filter(|(_, column)| {
                            column
                                .get("config")
                                .and_then(|config| config.get("type"))
                                .is_none()
                        })
                        .map(|(name, _)| name.clone())
                        .collect();
                    for name in parts {
                        columns.remove(name);
                    }
                }
            }
            tables
        } else {
            continue;
        };
        let messages = outdated(&tables).into_iter();
        found.extend(messages.map(|message| (file.name.clone(), message)));
    }
    conversion.outdated = found;
}

/// Writes a file, false if there is one that must not be replaced. A link is replaced, not the file
/// it leads to.
pub fn write_file(path: &Path, content: &str, may_replace: bool) -> Result<bool, String> {
    if let Some(directory) = path.parent() {
        std::fs::create_dir_all(directory).map_err(failed(directory))?;
    }
    if may_replace && path.symlink_metadata().is_ok() {
        std::fs::remove_file(path).map_err(failed(path))?;
    }
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path);
    match file {
        Ok(mut file) => file
            .write_all(content.as_bytes())
            .map(|()| true)
            .map_err(failed(path)),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => Ok(false),
        Err(error) => Err(failed(path)(error)),
    }
}

/// The key in the composer.json, else the name of the directory.
pub fn extension_key(directory: &Path) -> String {
    let composer = read_file(directory, "composer.json").unwrap_or_default();
    let composer: Json = serde_json::from_slice(&composer).unwrap_or_default();
    match composer["extra"]["typo3/cms"]["extension-key"].as_str() {
        Some(key) => key.to_string(),
        None => directory
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
    }
}

/// Replaces what the Rust code did not understand completely with what PHP makes of it, if that is
/// more.
fn use_php(
    conversion: &mut Conversion,
    directory: &Path,
    others: &[PathBuf],
    repository: &Path,
) -> Result<(), String> {
    let mut extensions = vec![directory.to_path_buf()];
    extensions.extend(others.iter().cloned());
    let targets: Vec<String> = (0..extensions.len())
        .map(|index| format!("/extensions/{index}"))
        .collect();
    let mounts: Vec<(&Path, &str)> = extensions
        .iter()
        .map(PathBuf::as_path)
        .zip(targets.iter().map(String::as_str))
        .collect();
    let result = run_php("convert.php", &mounts, None, repository)?;
    let files = result["files"]
        .as_array()
        .ok_or("The converter returned no files")?;
    let mut translated = Vec::new();
    for file in files {
        let path = file["path"].as_str().unwrap_or_default();
        let is_inside = Path::new(path)
            .components()
            .all(|part| matches!(part, Component::Normal(_)));
        let Some(name) = path.strip_suffix(".yaml").filter(|_| is_inside) else {
            return Err(format!("The converter returned an invalid path: {path}"));
        };
        let unfinished: Vec<Unfinished> = file["unfinished"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|entry| {
                let text = |name: &str| entry[name].as_str().unwrap_or_default().to_string();
                let reason = text("reason");
                let (reason, quote) = reason.split_once(": ").unwrap_or((&reason, ""));
                Unfinished {
                    line: entry["line"].as_u64().unwrap_or(1) as usize,
                    reason: reason.to_string(),
                    quote: quote.to_string(),
                    source: text("source"),
                }
            })
            .collect();
        translated.push((name, from_json(&file["value"]), unfinished));
    }
    // Everything is checked before the first value is used
    for (name, value, unfinished) in translated {
        let own = conversion.files.iter_mut().find(|file| file.name == name);
        if let Some(own) = own.filter(|own| own.unfinished.len() > unfinished.len()) {
            own.value = value;
            own.partial = None;
            own.unfinished = unfinished;
            own.is_from_php = true;
        }
    }
    Ok(())
}

/// Migrates outdated TCA with the code of TYPO3. It gets the tables that were read, no code of the
/// extension runs.
fn migrate(conversion: &mut Conversion, tables: &Array, repository: &Path) -> Result<(), String> {
    let tables = to_json(&Value::Array(tables.clone()));
    let result = run_php("migrate.php", &[], Some(&tables), repository)?;
    let migrated = result["tables"]
        .as_object()
        .ok_or("The migration of outdated TCA returned no tables")?;
    for file in &mut conversion.files {
        let table = table(&file.name).and_then(|table| migrated.get(table));
        if let Some(table) = table.filter(|_| file.unfinished.is_empty()) {
            file.value = from_json(table);
        }
    }
    let messages = result["migrations"].as_array().into_iter().flatten();
    let messages = messages.filter_map(Json::as_str).map(str::to_string);
    conversion.migrations = messages.collect();
    Ok(())
}

/// Runs a script of the converter. The directories are read-only, there is no network.
fn run_php(
    script: &str,
    directories: &[(&Path, &str)],
    input: Option<&Json>,
    repository: &Path,
) -> Result<Json, String> {
    if !repository.join("vendor/autoload.php").is_file() {
        return Err(format!(
            "The PHP packages are missing. Run this once in {}:\n  Build/Scripts/runTests.sh -b docker -s composer -- install",
            repository.display()
        ));
    }
    let owner = directories.first().map_or(repository, |(path, _)| path);
    let owner = owner.metadata().map_err(failed(owner))?;
    let own = ["vendor", "typo3/sysext", "crates/configuration/converter"];
    let own = own.map(|path| (repository.join(path), format!("/app/{path}")));
    let mut mounts: Vec<(&Path, &str)> = own
        .iter()
        .map(|(path, target)| (path.as_path(), target.as_str()))
        .collect();
    mounts.extend(directories);
    if let Some((path, _)) = mounts
        .iter()
        .find(|(path, _)| path.to_string_lossy().contains(','))
    {
        return Err(format!(
            "{}: Docker cannot use a directory with a comma in its name",
            path.display()
        ));
    }
    let mut docker = Command::new(std::env::var_os("DOCKER").unwrap_or_else(|| "docker".into()));
    docker
        .args(["run", "--rm", "-i", "--network", "none", "--read-only"])
        .args(["--cap-drop", "ALL", "--security-opt", "no-new-privileges"])
        .args(["--memory", "2g", "--pids-limit", "64"])
        .args(["--user", &format!("{}:{}", owner.uid(), owner.gid())]);
    for (source, target) in mounts {
        let source = source.display();
        docker.arg("--mount");
        docker.arg(format!(
            "type=bind,source={source},target={target},readonly"
        ));
    }
    docker.args([IMAGE, "php"]);
    docker.arg(format!("/app/crates/configuration/converter/{script}"));
    docker.args(directories.iter().map(|(_, target)| target));
    let mut child = docker
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|error| format!("docker: {error}"))?;
    let input = input.unwrap_or(&json!(null)).to_string();
    // The script reads everything before it writes; one that ends earlier is an error below
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(input.as_bytes());
    }
    let output = child
        .wait_with_output()
        .map_err(|error| format!("docker: {error}"))?;
    if !output.status.success() {
        return Err(format!("The converter failed ({})", output.status));
    }
    serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("The converter returned no JSON: {error}"))
}
