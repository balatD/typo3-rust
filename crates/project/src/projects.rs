//! The list of the projects on this machine, `projects.json` in the directory of the tool.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::files::{canonical, failed};
use crate::project::{PROJECT_FILE, is_instance};
use crate::{Error, Project, home, port, repository};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub name: String,
    pub directory: PathBuf,
    pub port: u16,
}

#[derive(Default, Serialize, Deserialize)]
struct List {
    projects: Vec<Entry>,
}

impl Entry {
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/", self.port)
    }

    pub fn backend(&self) -> String {
        format!("{}typo3/", self.url())
    }

    /// Whether the directory is still a project.
    pub fn exists(&self) -> bool {
        self.directory.join(PROJECT_FILE).is_file() || is_instance(&self.directory)
    }

    /// The project, or an error if its directory was moved or deleted.
    pub fn open(&self) -> Result<Project, Error> {
        self.require()?;
        Ok(Project::open(&self.directory, repository(None)?)?)
    }

    pub fn require(&self) -> Result<(), Error> {
        if self.exists() {
            return Ok(());
        }
        let message = format!(
            "The project `{}` is not in {} any more.",
            self.name,
            self.directory.display()
        );
        Err(Error::new(message).next(format!(
            "If you moved it, run `typo3-rust add` in the new directory. `typo3-rust remove {}` takes it off the list.",
            self.name
        )))
    }
}

/// Creates a directory only the user can read.
pub fn private_directory(path: &Path) -> Result<(), String> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .map_err(failed(path))?;
    let mode = path.metadata().map_err(failed(path))?.permissions().mode();
    if mode & 0o077 != 0 {
        let private = std::fs::Permissions::from_mode(0o700);
        std::fs::set_permissions(path, private).map_err(failed(path))?;
    }
    Ok(())
}

/// Opens a file only the user can read, for a lock or a log.
pub fn private_file(path: &Path) -> Result<File, String> {
    OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)
        .map_err(failed(path))
}

/// All projects by name.
pub fn list() -> Result<Vec<Entry>, Error> {
    Ok(read(&home()?.join("projects.json"))?.projects)
}

fn read(path: &Path) -> Result<List, Error> {
    match std::fs::read(path) {
        Ok(content) => serde_json::from_slice(&content).map_err(|error| {
            Error::new(format!("{}: {error}", path.display())).next(
                "Repair or delete the file. The projects themselves are not in it, `typo3-rust add` puts them back.",
            )
        }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(List::default()),
        Err(error) => Err(failed(path)(error).into()),
    }
}

/// Changes the list; two commands at once wait for each other.
fn change<T>(change: impl FnOnce(&mut Vec<Entry>) -> Result<T, Error>) -> Result<T, Error> {
    let home = home()?;
    private_directory(&home)?;
    let path = home.join("projects.json");
    let lock = private_file(&home.join("projects.lock"))?;
    lock.lock().map_err(failed(&path))?;
    let mut list = read(&path)?;
    let before = list.projects.clone();
    let result = change(&mut list.projects)?;
    if list.projects != before {
        list.projects.sort_by(|a, b| a.name.cmp(&b.name));
        let new = path.with_extension("json.new");
        let _ = std::fs::remove_file(&new);
        let content = serde_json::to_string_pretty(&list).unwrap_or_default();
        private_file(&new)?
            .write_all(content.as_bytes())
            .map_err(failed(&new))?;
        std::fs::rename(&new, &path).map_err(failed(&path))?;
    }
    Ok(result)
}

/// The project with this name, or the one in this directory.
pub fn find(project: &str) -> Result<Entry, Error> {
    let list = list()?;
    if let Some(entry) = list.iter().find(|entry| entry.name == project) {
        return Ok(entry.clone());
    }
    if let Some(entry) = at(Path::new(project))? {
        return Ok(entry);
    }
    let distance = |entry: &&Entry| strsim::damerau_levenshtein(&entry.name, project);
    let similar = list.iter().min_by_key(distance);
    let similar = similar.filter(|entry| distance(entry) <= 2 || entry.name.starts_with(project));
    let next = match similar {
        Some(entry) => format!("Did you mean `{}`? ", entry.name),
        None => String::new(),
    };
    Err(Error::new(format!("There is no project `{project}`."))
        .next(next + "`typo3-rust list` shows all projects."))
}

/// The project of the list a directory belongs to.
pub fn at(directory: &Path) -> Result<Option<Entry>, Error> {
    let Some(root) = crate::project::root(directory) else {
        return Ok(None);
    };
    let entry = list()?.into_iter().find(|entry| entry.directory == root);
    Ok(entry)
}

/// Puts a project on the list, or returns the entry it has. Without a port it gets the next one no
/// other project has and nothing listens on. The entry of a project with the same directory name
/// that is gone is taken over, because the project was probably moved.
pub fn add(directory: &Path, name: Option<&str>, port: Option<u16>) -> Result<Entry, Error> {
    let directory = canonical(directory)?;
    if let Some(name) = name {
        check_name(name)?;
    }
    change(|list| {
        let of_other = |entry: &&Entry| Some(entry.port) == port && entry.directory != directory;
        if let Some(other) = list.iter().find(of_other).filter(|entry| entry.exists()) {
            let message = format!(
                "Port {} belongs to the project `{}`.",
                other.port, other.name
            );
            return Err(Error::new(message).next("Choose another one."));
        }
        if let Some(entry) = list.iter_mut().find(|entry| entry.directory == directory) {
            entry.port = port.unwrap_or(entry.port);
            return Ok(entry.clone());
        }
        let default = default_name(&directory);
        let wanted = name.unwrap_or(&default);
        if let Some(entry) = list.iter_mut().find(|entry| entry.name == wanted) {
            if !entry.exists() {
                entry.directory = directory;
                entry.port = port.unwrap_or(entry.port);
                return Ok(entry.clone());
            }
            if name.is_some() {
                return Err(
                    Error::new(format!("There is a project `{wanted}` already."))
                        .next("Choose another name."),
                );
            }
        }
        let name = std::iter::once(wanted.to_string())
            .chain((2..).map(|number| format!("{wanted}-{number}")))
            .find(|name| list.iter().all(|entry| entry.name != *name))
            .unwrap_or_default();
        let reserved: Vec<u16> = list.iter().map(|entry| entry.port).collect();
        let port = port
            .or_else(|| port::next_free(port::FIRST, &reserved))
            .ok_or("There is no free port.")?;
        let entry = Entry {
            name,
            directory,
            port,
        };
        list.push(entry.clone());
        Ok(entry)
    })
}

/// Takes a project off the list. Its files stay.
pub fn remove(name: &str) -> Result<(), Error> {
    change(|list| {
        list.retain(|entry| entry.name != name);
        Ok(())
    })
}

pub fn check_name(name: &str) -> Result<(), Error> {
    let is_valid = name.len() <= 60
        && name.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_.".contains(&b));
    is_valid.then_some(()).ok_or_else(|| {
        Error::new(format!("`{name}` cannot be the name of a project."))
            .next("Use up to 60 lower case letters, digits, dashes, dots and underscores.")
    })
}

/// A name from the name of the directory.
pub fn default_name(directory: &Path) -> String {
    let name = directory.file_name().unwrap_or_default().to_string_lossy();
    let name: String = name
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "-_.".contains(c) {
                c
            } else {
                '-'
            }
        })
        .take(50)
        .collect();
    match name.trim_matches(['-', '_', '.']) {
        "" => "project".into(),
        name => name.into(),
    }
}
