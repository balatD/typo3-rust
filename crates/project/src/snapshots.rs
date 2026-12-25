//! Saved states of a site: database, settings, sites and files, in `snapshots/` of the project.
//!
//! They contain the encryption key and the password hashes, so that only the user can read them and
//! Git ignores them.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use typo3_database::Connection;

use crate::control::{self, lock_instance};
use crate::event::{Record, local};
use crate::files::failed;
use crate::projects::{Entry, private_directory};
use crate::update::{DATABASE, database_error, open};
use crate::{Error, Project, event::Event};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    /// The name of the directory.
    pub name: String,
    /// The name somebody gave it, if it is another one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Seconds since 1970.
    pub created: i64,
    /// The size of all files in bytes.
    pub size: u64,
    /// Why the tool took it by itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl Snapshot {
    /// The name for people.
    pub fn label(&self) -> &str {
        self.title.as_deref().unwrap_or(&self.name)
    }
}

/// What a snapshot has besides the database.
const PARTS: [&str; 3] = ["typo3conf", "fileadmin", "instance.json"];

/// What describes a snapshot; it is written at last.
const DESCRIPTION: &str = "snapshot.json";

fn directory(project: &Project) -> PathBuf {
    project.directory.join("snapshots")
}

/// All snapshots of a project, the last one first.
pub fn list(project: &Project) -> Result<Vec<Snapshot>, Error> {
    let directory = directory(project);
    let entries = match std::fs::read_dir(&directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(failed(&directory)(error).into()),
    };
    let mut snapshots: Vec<Snapshot> = entries
        .flatten()
        .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
        .filter_map(|entry| std::fs::read(entry.path().join(DESCRIPTION)).ok())
        .filter_map(|content| serde_json::from_slice(&content).ok())
        .collect();
    snapshots.sort_by(|a, b| (b.created, &b.name).cmp(&(a.created, &a.name)));
    Ok(snapshots)
}

pub fn find(project: &Project, name: &str) -> Result<Snapshot, Error> {
    let snapshots = list(project)?;
    let found = snapshots
        .iter()
        .find(|snapshot| snapshot.name == name || snapshot.title.as_deref() == Some(name));
    found.cloned().ok_or_else(|| {
        Error::new(format!("There is no snapshot `{name}`."))
            .next("`typo3-rust snapshot list` shows all of them.")
    })
}

/// Saves the present state, also while the server runs. Any text can be the name; without one it is
/// the time.
pub fn create(
    project: &Project,
    title: Option<&str>,
    reason: Option<&str>,
) -> Result<Snapshot, Error> {
    let _lock = lock_instance(&project.instance)?;
    recover(&project.instance)?;
    save(project, title, reason)
}

fn save(project: &Project, title: Option<&str>, reason: Option<&str>) -> Result<Snapshot, Error> {
    project.check_exists()?;
    let all = directory(project);
    let created = Record::now(Event::Note {
        text: String::new(),
    })
    .time;
    let title = title.map(str::trim);
    if let Some(title) = title {
        if title.is_empty() || title.len() > 200 || title.contains(char::is_control) {
            return Err("The name of a snapshot has 1 to 200 characters in one line.".into());
        }
        if find(project, title).is_ok() {
            return Err(
                Error::new(format!("There is a snapshot `{title}` already."))
                    .next("Choose another name."),
            );
        }
    }
    let time = local(created, "%Y%m%d-%H%M%S");
    let base = match title.map(file_name) {
        Some(name) if !name.is_empty() => name,
        _ => time,
    };
    let name = std::iter::once(base.clone())
        .chain((2..).map(|number| format!("{base}-{number}")))
        .find(|name| !all.join(name).exists())
        .unwrap_or(base);
    let title = title.filter(|title| *title != name);
    private_directory(&all)?;
    let ignored = all.join(".gitignore");
    if !ignored.exists() {
        std::fs::write(&ignored, "*\n").map_err(failed(&ignored))?;
    }
    // It gets its name when it is complete
    let new = all.join(format!(".new-{name}"));
    let _ = std::fs::remove_dir_all(&new);
    private_directory(&new)?;
    let result = fill(project, &new, (&name, title), created, reason).and_then(|snapshot| {
        let target = all.join(&name);
        std::fs::rename(&new, &target).map_err(failed(&target))?;
        Ok(snapshot)
    });
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&new);
    }
    result
}

fn fill(
    project: &Project,
    target: &Path,
    (name, title): (&str, Option<&str>),
    created: i64,
    reason: Option<&str>,
) -> Result<Snapshot, Error> {
    let copy = target.join(DATABASE);
    let connection = open(&project.instance)?;
    let quoted = connection.quote(&copy.to_string_lossy());
    connection
        .execute_batch(&format!("VACUUM INTO {quoted}"))
        .map_err(database_error)?;
    drop(connection);
    forget_processed_files(&copy)?;
    set_mode(&copy, 0o600)?;
    let mut size = copy.metadata().map_err(failed(&copy))?.len();
    for part in PARTS {
        let source = project.instance.join(part);
        if source.symlink_metadata().is_ok() {
            size += copy_tree(&source, &target.join(part), &|_| 0o600)?;
        }
    }
    let snapshot = Snapshot {
        name: name.into(),
        title: title.map(str::to_string),
        created,
        size,
        reason: reason.map(str::to_string),
    };
    let path = target.join(DESCRIPTION);
    let content = serde_json::to_string_pretty(&snapshot).unwrap_or_default();
    std::fs::write(&path, content).map_err(failed(&path))?;
    set_mode(&path, 0o600)?;
    Ok(snapshot)
}

/// Processed images are not saved. TYPO3 creates them again when the database does not know them.
fn forget_processed_files(database: &Path) -> Result<(), Error> {
    let table = "sys_file_processedfile";
    let copy = Connection::open(&database.to_string_lossy()).map_err(database_error)?;
    let columns = copy.table_column_names(table).map_err(database_error)?;
    if !columns.is_empty() {
        copy.execute_batch(&format!("DELETE FROM {table}"))
            .map_err(database_error)?;
    }
    Ok(())
}

fn set_mode(path: &Path, mode: u32) -> Result<(), String> {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).map_err(failed(path))
}

/// Copies a file, a link as a link, or a directory without processed images. Returns the size.
fn copy_tree(from: &Path, to: &Path, mode: &dyn Fn(&Path) -> u32) -> Result<u64, String> {
    let data = from.symlink_metadata().map_err(failed(from))?;
    if data.is_symlink() {
        let target = std::fs::read_link(from).map_err(failed(from))?;
        std::os::unix::fs::symlink(target, to).map_err(failed(to))?;
        return Ok(0);
    }
    if data.is_file() {
        std::fs::copy(from, to).map_err(failed(from))?;
        // The index of files has this time
        let modified = data.modified().map_err(failed(from))?;
        std::fs::File::options()
            .write(true)
            .open(to)
            .and_then(|file| file.set_modified(modified))
            .map_err(failed(to))?;
        set_mode(to, mode(from))?;
        return Ok(data.len());
    }
    if !data.is_dir() {
        return Ok(0);
    }
    std::fs::create_dir(to).map_err(failed(to))?;
    let mut size = 0;
    for entry in std::fs::read_dir(from).map_err(failed(from))? {
        let name = entry.map_err(failed(from))?.file_name();
        if name != "_processed_" {
            size += copy_tree(&from.join(&name), &to.join(&name), mode)?;
        }
    }
    Ok(size)
}

/// The name of the directory for a title: "Before: the design" becomes "Before-the-design".
fn file_name(title: &str) -> String {
    let words = title.split(|c: char| !c.is_ascii_alphanumeric() && !"._".contains(c));
    let words: Vec<&str> = words.filter(|word| !word.is_empty()).collect();
    let name: String = words.join("-").chars().take(60).collect();
    name.trim_matches(['.', '-']).to_string()
}

/// Brings back a snapshot and returns the one it takes of the present state before. A running
/// project ends its server meanwhile.
pub fn restore(project: &Project, entry: Option<&Entry>, name: &str) -> Result<Snapshot, Error> {
    let snapshot = find(project, name)?;
    let paused = match entry {
        Some(entry) => control::pause(&entry.name)?,
        None => None,
    };
    let lock = lock_instance(&project.instance)?;
    recover(&project.instance)?;
    let before = save(
        project,
        None,
        Some(&format!("before restoring {}", snapshot.label())),
    )?;
    replace(&project.instance, &directory(project).join(&snapshot.name))?;
    drop(lock);
    drop(paused);
    Ok(before)
}

pub fn delete(project: &Project, name: &str) -> Result<(), Error> {
    let name = find(project, name)?.name;
    let path = directory(project).join(&name);
    // Not half of it, if it is interrupted
    let gone = directory(project).join(format!(".new-{name}"));
    let _ = std::fs::remove_dir_all(&gone);
    std::fs::rename(&path, &gone).map_err(failed(&path))?;
    Ok(std::fs::remove_dir_all(&gone).map_err(failed(&gone))?)
}

/// Where a restoration works, in the instance so that everything can be renamed: `new/`, `old/`
/// and `plan.json` with the parts there were before.
const WORK: &str = ".restore";
const PLAN: &str = "plan.json";

/// Whether a restoration was interrupted, which the next command undoes.
pub(crate) fn is_interrupted(instance: &Path) -> bool {
    instance.join(WORK).join(PLAN).is_file()
}

/// Everything a restoration replaces: SQLite keeps unfinished transactions next to the database.
fn replaced() -> impl Iterator<Item = String> {
    let database = ["", "-wal", "-shm", "-journal"];
    let database = database.map(|end| format!("{DATABASE}{end}"));
    database.into_iter().chain(PARTS.map(str::to_string))
}

/// Replaces the parts of an instance by those of a snapshot, all or none.
fn replace(instance: &Path, snapshot: &Path) -> Result<(), Error> {
    let work = instance.join(WORK);
    let (new, old) = (work.join("new"), work.join("old"));
    let mode = |path: &Path| match path.file_name().and_then(|name| name.to_str()) {
        Some("settings.yaml" | "additional.yaml" | "instance.json") => 0o600,
        _ => 0o644,
    };
    let prepared = (|| {
        private_directory(&new)?;
        private_directory(&old)?;
        for part in replaced() {
            let source = snapshot.join(&part);
            if source.symlink_metadata().is_ok() {
                copy_tree(&source, &new.join(&part), &mode)?;
            }
        }
        let database = instance.join(DATABASE);
        if let Ok(data) = database.metadata() {
            let mode = data.permissions().mode() & 0o777;
            set_mode(&new.join(DATABASE), mode)?;
        }
        let present: Vec<String> = replaced()
            .filter(|part| instance.join(part).symlink_metadata().is_ok())
            .collect();
        let plan = work.join(PLAN);
        std::fs::write(&plan, serde_json::json!(present).to_string()).map_err(failed(&plan))
    })();
    let result = prepared.and_then(|()| {
        for part in replaced() {
            for (from, to) in [
                (instance.join(&part), old.join(&part)),
                (new.join(&part), instance.join(&part)),
            ] {
                if from.symlink_metadata().is_ok() {
                    std::fs::rename(&from, &to).map_err(failed(&from))?;
                }
            }
        }
        // From here on it counts
        let plan = work.join(PLAN);
        std::fs::remove_file(&plan).map_err(failed(&plan))
    });
    if let Err(message) = result {
        recover(instance)?;
        return Err(Error::new(format!("Nothing was restored. {message}")));
    }
    let _ = std::fs::remove_dir_all(&work);
    Ok(())
}

/// Undoes a restoration that was interrupted.
pub(crate) fn recover(instance: &Path) -> Result<(), Error> {
    let work = instance.join(WORK);
    if !work.exists() {
        return Ok(());
    }
    if let Ok(plan) = std::fs::read(work.join(PLAN)) {
        let present: Vec<String> = serde_json::from_slice(&plan)
            .map_err(|error| Error::new(format!("{}: {error}", work.join(PLAN).display())))?;
        for part in replaced() {
            let (path, old) = (instance.join(&part), work.join("old").join(&part));
            let was_moved = old.symlink_metadata().is_ok();
            if (was_moved || !present.contains(&part)) && path.symlink_metadata().is_ok() {
                let removed = match path.is_dir() && !path.is_symlink() {
                    true => std::fs::remove_dir_all(&path),
                    false => std::fs::remove_file(&path),
                };
                removed.map_err(failed(&path))?;
            }
            if was_moved {
                std::fs::rename(&old, &path).map_err(failed(&old))?;
            }
        }
        let plan = work.join(PLAN);
        std::fs::remove_file(&plan).map_err(failed(&plan))?;
    }
    Ok(std::fs::remove_dir_all(&work).map_err(failed(&work))?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    /// An instance and what its parts contain.
    fn instance(text: &str) -> TempDir {
        let root = TempDir::new().unwrap();
        write(root.path(), "typo3conf/system/extensions.yaml", "[]");
        write(root.path(), "typo3conf/system/settings.yaml", text);
        write(root.path(), "fileadmin/a.txt", text);
        write(root.path(), "fileadmin/_processed_/b.txt", text);
        let database = open(root.path()).unwrap();
        database
            .execute_batch(&format!(
                "CREATE TABLE a (b TEXT); INSERT INTO a VALUES ('{text}');
                 CREATE TABLE sys_file_processedfile (uid INT); INSERT INTO sys_file_processedfile VALUES (1);"
            ))
            .unwrap();
        root
    }

    fn write(root: &Path, path: &str, text: &str) {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn state(root: &Path) -> [String; 3] {
        let read = |path: &str| std::fs::read_to_string(root.join(path)).unwrap_or_default();
        let rows = open(root).unwrap().fetch_all("SELECT b FROM a", &[]);
        [
            read("typo3conf/system/settings.yaml"),
            read("fileadmin/a.txt"),
            rows.unwrap()[0]["b"].as_string().to_string(),
        ]
    }

    fn change(root: &Path, text: &str) {
        write(root, "typo3conf/system/settings.yaml", text);
        write(root, "fileadmin/a.txt", text);
        write(root, "fileadmin/new.txt", text);
        let sql = format!("UPDATE a SET b = '{text}'");
        open(root).unwrap().execute_batch(&sql).unwrap();
    }

    fn project(root: &TempDir) -> Project {
        Project::of_instance(root.path(), root.path().into()).unwrap()
    }

    fn modes(path: &Path, found: &mut Vec<(String, u32)>) {
        let data = path.metadata().unwrap();
        found.push((
            path.display().to_string(),
            data.permissions().mode() & 0o777,
        ));
        if data.is_dir() {
            for entry in std::fs::read_dir(path).unwrap() {
                modes(&entry.unwrap().path(), found);
            }
        }
    }

    #[test]
    fn a_snapshot_brings_everything_back() {
        let root = instance("one");
        let project = project(&root);
        let link = root.path().join("typo3conf/ext/other");
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink("/nowhere", &link).unwrap();
        let first = save(&project, Some("first"), None).unwrap();
        assert!(first.size > 0);
        let saved = root.path().join("snapshots/first");
        assert!(!saved.join("fileadmin/_processed_").exists());
        let copy = open(&saved).unwrap();
        let rows = copy.fetch_all("SELECT * FROM sys_file_processedfile", &[]);
        assert!(rows.unwrap().is_empty());
        let ignored = std::fs::read_to_string(root.path().join("snapshots/.gitignore"));
        assert_eq!(ignored.unwrap(), "*\n");
        assert_eq!(
            std::fs::read_link(saved.join("typo3conf/ext/other")).unwrap(),
            Path::new("/nowhere")
        );
        std::fs::remove_file(saved.join("typo3conf/ext/other")).unwrap();
        let mut found = Vec::new();
        modes(&saved, &mut found);
        for (path, mode) in found {
            // The directory above is closed
            assert!(
                mode == 0o600 || Path::new(&path).is_dir(),
                "{path}: {mode:o}"
            );
        }
        let mode = root
            .path()
            .join("snapshots")
            .metadata()
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o700);

        change(root.path(), "two");
        replace(root.path(), &saved).unwrap();
        assert_eq!(state(root.path()), ["one"; 3]);
        assert!(!root.path().join("fileadmin/new.txt").exists());
        assert!(!root.path().join(WORK).exists());
        let settings = root.path().join("typo3conf/system/settings.yaml");
        assert_eq!(
            settings.metadata().unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn an_interrupted_restoration_is_undone() {
        // After each step of the exchange the process may be gone
        for steps in 0..=10 {
            let root = instance("one");
            let project = project(&root);
            save(&project, Some("first"), None).unwrap();
            change(root.path(), "two");
            write(root.path(), "database.sqlite-journal", "");
            std::fs::remove_file(root.path().join("database.sqlite-journal")).unwrap();
            let snapshot = root.path().join("snapshots/first");
            write(&snapshot, "instance.json", "of the snapshot");
            let work = root.path().join(WORK);
            for part in replaced() {
                let source = snapshot.join(&part);
                if source.exists() {
                    std::fs::create_dir_all(work.join("new")).unwrap();
                    copy_tree(&source, &work.join("new").join(&part), &|_| 0o644).unwrap();
                }
            }
            write(
                root.path(),
                ".restore/plan.json",
                r#"["database.sqlite", "typo3conf", "fileadmin"]"#,
            );
            std::fs::create_dir(work.join("old")).unwrap();
            let mut moves = Vec::new();
            for part in replaced() {
                moves.push((root.path().join(&part), work.join("old").join(&part)));
                moves.push((work.join("new").join(&part), root.path().join(&part)));
            }
            let moves = moves
                .into_iter()
                .filter(|(from, _)| from.exists() || from.starts_with(&work));
            for (from, to) in moves.take(steps) {
                if from.exists() {
                    std::fs::rename(from, to).unwrap();
                }
            }
            assert!(is_interrupted(root.path()));
            recover(root.path()).unwrap();
            assert_eq!(state(root.path()), ["two"; 3], "after {steps} steps");
            assert!(!root.path().join("instance.json").exists());
            assert!(!work.exists());
        }
    }

    #[test]
    fn a_failed_restoration_changes_nothing() {
        let root = instance("one");
        let project = project(&root);
        save(&project, Some("first"), None).unwrap();
        change(root.path(), "two");
        let file = root.path().join("snapshots/first/fileadmin/a.txt");
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o000)).unwrap();
        let error = replace(root.path(), &root.path().join("snapshots/first")).unwrap_err();
        assert!(
            error.message.starts_with("Nothing was restored."),
            "{error}"
        );
        assert_eq!(state(root.path()), ["two"; 3]);
        assert!(!root.path().join(WORK).exists());
    }

    #[test]
    fn names_and_order() {
        let root = instance("one");
        let project = project(&root);
        for name in ["", " ", "two\nlines"] {
            assert!(save(&project, Some(name), None).is_err(), "{name}");
        }
        for (title, name) in [
            ("before design", "before-design"),
            ("After: design", "After-design"),
            ("../../up", "up"),
            (".hidden", "hidden"),
            ("before  design", "before-design-2"),
        ] {
            let snapshot = save(&project, Some(title), None).unwrap();
            assert_eq!((snapshot.name.as_str(), snapshot.label()), (name, title));
            assert_eq!(find(&project, title).unwrap(), snapshot);
            assert!(save(&project, Some(title), None).is_err());
            delete(&project, title).unwrap_or_else(|error| panic!("{error}"));
            if title == "before design" {
                save(&project, Some(title), None).unwrap();
            }
        }
        // Without letters for a name it is the time
        assert!(
            save(&project, Some("äöü"), None)
                .unwrap()
                .name
                .starts_with("20")
        );
        for snapshot in list(&project).unwrap() {
            delete(&project, &snapshot.name).unwrap();
        }
        save(&project, Some("a"), None).unwrap();
        assert!(save(&project, Some("a"), None).is_err());
        // Two in the same second are two
        let names = [0, 1].map(|_| save(&project, None, Some("why")).unwrap().name);
        assert_ne!(names[0], names[1]);
        assert_eq!(list(&project).unwrap().len(), 3);
        delete(&project, "a").unwrap();
        assert!(find(&project, "a").is_err());
        assert!(delete(&project, "..").is_err());
        assert_eq!(list(&project).unwrap().len(), 2);
    }
}
