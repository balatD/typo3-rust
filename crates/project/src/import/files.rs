//! The files of the project: its storages and its site configurations.

use std::path::{Component, Path, PathBuf};

use typo3_configuration::Value;
use typo3_database::{Connection, Row};
use typo3_resource::flexform::{
    convert_flex_form_content_to_array, local_driver_configuration_xml,
};

use super::find::{LARGEST_FILE, read_inside, relative, yaml};
use super::{Area, Finding, Findings, Found, Severity, Target};
use crate::files::failed;
use crate::{Error, Notes};

/// Copies files. What a link outside of the allowed directories leads to is left out and named.
struct Copy<'a> {
    allowed: Vec<PathBuf>,
    skip: &'a dyn Fn(&Path) -> bool,
    files: u64,
    bytes: u64,
    /// What was left out, with the reason.
    left_out: Vec<(PathBuf, String)>,
    /// `.htaccess` files, which no server reads here.
    rules: Vec<PathBuf>,
    is_check: bool,
}

/// A path that cannot be nested deeper by a file system people use.
const DEEPEST: usize = 200;

impl Copy<'_> {
    /// `above` has the real directories that lead here, so that a link to one of them ends.
    fn run(&mut self, from: &Path, to: &Path, above: &mut Vec<PathBuf>) -> Result<(), String> {
        let real = match from.canonicalize() {
            Ok(real) => real,
            Err(error) => {
                self.left_out.push((from.into(), error.to_string()));
                return Ok(());
            }
        };
        if !self.allowed.iter().any(|allowed| real.starts_with(allowed)) {
            let reason = format!("leads out of the project, to {}", real.display());
            self.left_out.push((from.into(), reason));
            return Ok(());
        }
        let data = real.metadata().map_err(failed(from))?;
        if data.is_dir() {
            if above.contains(&real) || above.len() > DEEPEST {
                self.left_out
                    .push((from.into(), "is a link to a directory above it".into()));
                return Ok(());
            }
            let entries = match std::fs::read_dir(&real) {
                Ok(entries) => entries,
                Err(error) => {
                    self.left_out.push((from.into(), error.to_string()));
                    return Ok(());
                }
            };
            if !self.is_check {
                std::fs::create_dir_all(to).map_err(failed(to))?;
            }
            above.push(real);
            for entry in entries {
                let name = entry.map_err(failed(from))?.file_name();
                let path = from.join(&name);
                if !(self.skip)(&path) {
                    self.run(&path, &to.join(&name), above)?;
                }
            }
            above.pop();
        } else if data.is_file() {
            if from.file_name().is_some_and(|name| name == ".htaccess") && has_access_rules(&real) {
                self.rules.push(from.into());
            }
            if !self.is_check
                && let Err(error) = copy_file(&real, to, &data)
            {
                if !error.is_source {
                    return Err(error.message);
                }
                self.left_out.push((from.into(), error.message));
                return Ok(());
            }
            self.files += 1;
            self.bytes += data.len();
        } else {
            self.left_out
                .push((from.into(), "is neither a file nor a directory".into()));
        }
        Ok(())
    }
}

/// TYPO3 itself writes a file with headers into `fileadmin/`, which protects nothing.
fn has_access_rules(file: &Path) -> bool {
    let content = std::fs::read(file).unwrap_or_default();
    let content = String::from_utf8_lossy(&content).to_lowercase();
    content.lines().any(|line| {
        ["require", "deny", "authtype", "order", "rewriterule"]
            .iter()
            .any(|word| line.trim_start().starts_with(word))
    })
}

struct CopyError {
    message: String,
    /// Whether the file cannot be read, instead of the copy not written.
    is_source: bool,
}

/// `std::fs::copy()` makes a clone where the file system can. The index of files has the time.
fn copy_file(from: &Path, to: &Path, data: &std::fs::Metadata) -> Result<(), CopyError> {
    if let Err(error) = std::fs::File::open(from) {
        return Err(CopyError {
            message: error.to_string(),
            is_source: true,
        });
    }
    let target = |error: std::io::Error| CopyError {
        message: failed(to)(error),
        is_source: false,
    };
    std::fs::copy(from, to).map_err(target)?;
    let modified = data.modified().map_err(target)?;
    let mut permissions = to.metadata().map_err(target)?.permissions();
    if permissions.readonly() {
        // A file nobody may write cannot get its time
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        std::fs::set_permissions(to, permissions).map_err(target)?;
    }
    std::fs::File::options()
        .write(true)
        .open(to)
        .and_then(|file| file.set_modified(modified))
        .map_err(target)
}

/// A storage of the local driver.
#[derive(Debug, Clone, PartialEq)]
struct Storage {
    uid: i64,
    name: String,
    from: PathBuf,
    /// Below the instance.
    to: String,
    /// The new configuration, when the directory is another one than before.
    configuration: Option<String>,
}

/// Names in an instance that are no place for files of a storage.
const RESERVED: [&str; 5] = [
    "typo3conf",
    "typo3temp",
    "typo3",
    "_assets",
    "instance.json",
];

/// `path` without `.` and `..`, `None` when it leads above the root of the file system.
fn normalized(path: &Path) -> Option<PathBuf> {
    let mut result = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                result.file_name()?;
                result.pop();
            }
            Component::CurDir => {}
            other => result.push(other),
        }
    }
    Some(result)
}

fn storage(
    found: &Found,
    row: &Row,
    outside: &[PathBuf],
    findings: &mut Findings,
) -> Option<Storage> {
    let uid = row.get("uid").map_or(0, |uid| uid.as_int());
    let text = |name: &str| {
        row.get(name)
            .map(|value| value.as_string())
            .unwrap_or_default()
    };
    let name = text("name");
    let mut push = |severity, detail: String, action: &str| {
        let subject = format!("Storage \"{name}\" (uid {uid})");
        let mut finding = Finding::new(Area::Files, severity, subject, detail);
        finding.action = (!action.is_empty()).then(|| action.to_string());
        findings.push(finding);
    };
    if text("driver") != "Local" {
        push(
            Severity::Unsupported,
            format!(
                "uses the driver \"{}\", and only the local one is ported: its files are not available",
                text("driver")
            ),
            "",
        );
        return None;
    }
    let configuration =
        convert_flex_form_content_to_array(&text("configuration")).unwrap_or_default();
    let setting = |name: &str| {
        let value = configuration.get(&typo3_php::Key::from(name));
        value
            .and_then(|value| value.as_str())
            .unwrap_or_default()
            .to_string()
    };
    let base_path = setting("basePath");
    if base_path.trim_matches(['/', '.']).is_empty() {
        push(
            Severity::Unsupported,
            "names no directory of its own".into(),
            "",
        );
        return None;
    }
    let is_relative = setting("pathType") == "relative";
    let configured = match is_relative {
        true => found.web.join(base_path.trim_start_matches('/')),
        false => PathBuf::from(&base_path),
    };
    let Some(directory) = normalized(&configured) else {
        push(Severity::Unsupported, "leads nowhere".into(), "");
        return None;
    };
    // `/var/www/html/…` of a container is the project here
    let mut candidate = directory.clone();
    if !is_relative && !directory.is_dir() {
        let parts: Vec<_> = directory.components().skip(1).collect();
        let same_end = (1..parts.len())
            .map(|start| found.root.join(parts[start..].iter().collect::<PathBuf>()))
            .find(|path| path.is_dir());
        candidate = same_end.unwrap_or(candidate);
    }
    let Ok(real) = candidate.canonicalize() else {
        push(
            Severity::Decision,
            format!("its directory {} does not exist", directory.display()),
            "Copy the files to the same place in the instance, or delete the storage.",
        );
        return None;
    };
    let is_allowed =
        |path: &Path| path.starts_with(&found.root) || outside.iter().any(|o| path.starts_with(o));
    if !is_allowed(&real) {
        push(
            Severity::Decision,
            format!(
                "its directory {} is outside of the project and not taken over",
                real.display()
            ),
            &format!(
                "Import with `--outside {}` to copy it, too.",
                real.display()
            ),
        );
        return None;
    }
    // Settings, passwords and code are no files of a storage, and a public one would show them
    let is_private = found.config.starts_with(&real)
        || real.starts_with(&found.config)
        || found
            .vendor
            .as_ref()
            .is_some_and(|vendor| real.starts_with(vendor))
        || real
            .strip_prefix(&found.web)
            .ok()
            .and_then(|path| path.components().next())
            .is_some_and(|first| {
                let first = first.as_os_str().to_string_lossy().to_lowercase();
                RESERVED.contains(&first.as_str())
            });
    if is_private {
        push(
            Severity::Unsupported,
            format!("its directory {base_path} has parts of TYPO3 itself, and is not taken over"),
            "",
        );
        return None;
    }
    // The same place below the web directory, or a name of its own
    let to = candidate
        .strip_prefix(&found.web)
        .ok()
        .and_then(Path::to_str)
        .map(str::to_string);
    let is_same = is_relative && to.as_deref() == Some(base_path.trim_matches('/'));
    let to = to.unwrap_or_else(|| format!("storage-{uid}"));
    let configuration = (!is_same).then(|| {
        let is_sensitive = !["", "0"].contains(&setting("caseSensitive").as_str());
        let xml = local_driver_configuration_xml(&format!("{to}/"), "relative", is_sensitive);
        let base_uri = setting("baseUri")
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        match base_uri.is_empty() {
            true => xml,
            false => xml.replacen(
                "            </language>",
                &format!("                <field index=\"baseUri\">\n                    <value index=\"vDEF\">{base_uri}</value>\n                </field>\n            </language>"),
                1,
            ),
        }
    });
    if configuration.is_some() {
        push(
            Severity::Note,
            format!("its files are in {to}/ of the instance now, before in {base_path}"),
            "",
        );
    }
    Some(Storage {
        uid,
        name,
        from: candidate,
        to,
        configuration,
    })
}

/// Copies the directories of the storages, and tells the new database where they are.
pub fn storages(
    found: &Found,
    target: Option<(&Target, &Connection)>,
    rows: &[Row],
    outside: &[PathBuf],
    findings: &mut Findings,
    notes: Notes<'_>,
) -> Result<(), Error> {
    let mut storages: Vec<Storage> = rows
        .iter()
        .filter(|row| {
            row.get("deleted")
                .is_none_or(|deleted| deleted.as_int() == 0)
        })
        .filter_map(|row| storage(found, row, outside, findings))
        .collect();
    // TYPO3 creates this one when the table is empty
    let fileadmin = found.web.join("fileadmin");
    if fileadmin.is_dir() && !storages.iter().any(|storage| storage.to == "fileadmin") {
        storages.push(Storage {
            uid: 0,
            name: "fileadmin".into(),
            from: fileadmin,
            to: "fileadmin".into(),
            configuration: None,
        });
    }
    // A storage inside of another one comes with it
    storages.sort_by(|a, b| a.to.cmp(&b.to));
    let mut done: Vec<String> = Vec::new();
    for storage in &storages {
        let is_inside = done
            .iter()
            .any(|to| storage.to == *to || storage.to.starts_with(&format!("{to}/")));
        if !is_inside {
            done.push(storage.to.clone());
            notes(&format!("Copying the files of {}", storage.to));
            let mut allowed = vec![found.root.clone()];
            allowed.extend(outside.iter().cloned());
            let mut copy = Copy {
                allowed,
                // Processed images and uploads that are under way
                skip: &|path| {
                    let name = path.file_name();
                    name.is_some_and(|name| name == "_processed_" || name == "_temp_")
                },
                files: 0,
                bytes: 0,
                left_out: Vec::new(),
                rules: Vec::new(),
                is_check: target.is_none(),
            };
            let to = match target {
                Some((target, _)) => target.instance.join(&storage.to),
                None => PathBuf::new(),
            };
            copy.run(&storage.from, &to, &mut Vec::new())?;
            findings.push(Finding::new(
                Area::Files,
                Severity::Taken,
                format!("{}/", storage.to),
                format!("{} files, {}", copy.files, size(copy.bytes)),
            ));
            for (path, reason) in copy.left_out {
                findings.push(Finding::new(
                    Area::Files,
                    Severity::Decision,
                    relative(&found.root, &path),
                    format!("is left out: {reason}"),
                ));
            }
            for path in copy.rules {
                findings.push(
                    Finding::new(
                        Area::Files,
                        Severity::Decision,
                        relative(&found.root, &path),
                        "has rules for Apache, which TYPO3 Rust does not read: files it protects can be public",
                    )
                    .action("Move files nobody may see into a storage that is not public."),
                );
            }
        }
        if let (Some(configuration), Some((_, connection))) = (&storage.configuration, target) {
            let update = [("configuration", configuration.as_str())];
            let row: Row = update
                .map(|(column, value)| (column.to_string(), value.into()))
                .into_iter()
                .collect();
            let uid: Row = [("uid".to_string(), typo3_database::Value::Int(storage.uid))]
                .into_iter()
                .collect();
            connection
                .update("sys_file_storage", &row, &uid)
                .map_err(super::database::message)?;
        }
    }
    Ok(())
}

/// "12.3 MB"
fn size(bytes: u64) -> String {
    match bytes {
        ..1024 => format!("{bytes} bytes"),
        1024..1048576 => format!("{:.1} KB", bytes as f64 / 1024.0),
        1048576..1073741824 => format!("{:.1} MB", bytes as f64 / 1048576.0),
        _ => format!("{:.1} GB", bytes as f64 / 1073741824.0),
    }
}

/// Copies the site configurations with the files they import.
pub fn sites(found: &Found, target: Option<&Target>, findings: &mut Findings) -> Result<(), Error> {
    for site in &found.sites {
        let to = target.map(|target| {
            target
                .instance
                .join("typo3conf/sites")
                .join(&site.identifier)
        });
        let mut copy = Copy {
            allowed: vec![found.root.clone()],
            skip: &|_| false,
            files: 0,
            bytes: 0,
            left_out: Vec::new(),
            rules: Vec::new(),
            is_check: target.is_none(),
        };
        copy.run(
            &site.directory,
            to.as_deref().unwrap_or(Path::new("")),
            &mut Vec::new(),
        )?;
        for (path, reason) in copy.left_out {
            findings.push(Finding::new(
                Area::Sites,
                Severity::Decision,
                relative(&found.root, &path),
                format!("is left out: {reason}"),
            ));
        }
        let languages = site.languages.len();
        findings.push(Finding::new(
            Area::Sites,
            Severity::Taken,
            format!("Site \"{}\"", site.identifier),
            format!(
                "{} with {languages} language{}",
                site.base,
                if languages == 1 { "" } else { "s" }
            ),
        ));
        if let Some((scheme, rest)) = site.base.split_once("//")
            && !rest.is_empty()
        {
            let host = rest.split('/').next().unwrap_or_default();
            findings.push(
                Finding::new(
                    Area::Sites,
                    Severity::Decision,
                    format!("Site \"{}\"", site.identifier),
                    format!("answers only to requests for {scheme}//{host}, as before"),
                )
                .action(format!(
                    "To see it on this machine, change `base` in typo3conf/sites/{}/config.yaml to `/`, or add a `baseVariants` entry.",
                    site.identifier
                )),
            );
        }
        let mut names = Vec::new();
        for name in ["config.yaml", "settings.yaml", "csp.yaml"] {
            let path = site.directory.join(name);
            if path.is_file() {
                imports(found, target, &path, &mut names, &mut Vec::new(), findings)?;
            }
        }
        names.sort();
        names.dedup();
        for name in names {
            findings.push(
                Finding::new(
                    Area::Sites,
                    Severity::Decision,
                    format!("Site \"{}\"", site.identifier),
                    format!("takes a value from the environment variable {name}, as before"),
                )
                .action(format!("Set {name} where the server starts.")),
            );
        }
    }
    Ok(())
}

/// Copies what a YAML file imports from other directories of the configuration, and collects the
/// environment variables it names.
fn imports(
    found: &Found,
    target: Option<&Target>,
    file: &Path,
    variables: &mut Vec<String>,
    seen: &mut Vec<PathBuf>,
    findings: &mut Findings,
) -> Result<(), Error> {
    if seen.iter().any(|seen| seen == file) {
        return Ok(());
    }
    seen.push(file.into());
    let place = relative(&found.root, file);
    let mut push = |detail: String| {
        findings.push(Finding::new(
            Area::Sites,
            Severity::Unsupported,
            place.clone(),
            detail,
        ));
    };
    let content = read_inside(&found.root, file, LARGEST_FILE)
        .map_err(|error| error.message)
        .and_then(|source| yaml(&source));
    let content = match content {
        Ok(content) => content,
        Err(message) => {
            push(format!("cannot be read: {message}"));
            return Ok(());
        }
    };
    environment_variables(&content, variables);
    let Some(Value::Array(list)) = content.get("imports") else {
        return Ok(());
    };
    let mut next = Vec::new();
    for import in list.values() {
        let Some(resource) = import.get("resource").and_then(Value::as_str) else {
            continue;
        };
        if resource.starts_with("EXT:") {
            continue;
        }
        if resource.contains(['%', '*']) {
            push(format!(
                "imports `{resource}`, whose files are not looked for"
            ));
            continue;
        }
        let path = file.parent().unwrap_or(file).join(resource);
        let Some(path) = normalized(&path).filter(|_| !resource.starts_with('/')) else {
            push(format!(
                "imports `{resource}`, which is not in the configuration"
            ));
            continue;
        };
        // The instance reads its settings and its list of extensions from system/, and only the
        // import itself writes there.
        let below = found
            .sites_root()
            .and_then(|root| path.strip_prefix(root).ok().map(Path::to_path_buf));
        let is_system = below.as_ref().is_some_and(|below| {
            let first = below.components().next();
            first.is_some_and(|first| first.as_os_str().eq_ignore_ascii_case("system"))
        });
        let Some(below) = below.filter(|_| !is_system) else {
            push(format!(
                "imports `{resource}`, which is not in a directory of the configuration that is taken over"
            ));
            continue;
        };
        if !path.is_file() {
            push(format!("imports `{resource}`, which does not exist"));
            continue;
        }
        if let Some(target) = target {
            let to = target.instance.join("typo3conf").join(below);
            if !to.exists() {
                let content = read_inside(&found.root, &path, LARGEST_FILE)?;
                if let Some(directory) = to.parent() {
                    std::fs::create_dir_all(directory).map_err(failed(directory))?;
                }
                std::fs::write(&to, content).map_err(failed(&to))?;
            }
        }
        next.push(path);
    }
    for path in next {
        imports(found, target, &path, variables, seen, findings)?;
    }
    Ok(())
}

impl Found {
    /// The directory above `sites/`: the paths of imports are relative to it.
    fn sites_root(&self) -> Option<PathBuf> {
        let site = self.sites.first()?;
        Some(site.directory.parent()?.parent()?.to_path_buf())
    }
}

/// The names in `%env(NAME)%`.
fn environment_variables(value: &Value, names: &mut Vec<String>) {
    match value {
        Value::Array(array) => {
            for value in array.values() {
                environment_variables(value, names);
            }
        }
        Value::String(text) => {
            for part in text.split("%env(").skip(1) {
                if let Some((name, _)) = part.split_once(")%") {
                    names.push(name.trim_matches(['"', '\'']).to_string());
                }
            }
        }
        _ => {}
    }
}
