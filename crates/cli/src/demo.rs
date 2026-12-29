//! `typo3-rust demo`: the demo instances, from the content in `crates/server/demo/content/`, which
//! the PHP tests next to it record.

use std::path::{Component, Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use clap::ValueEnum;
use serde_json::{Value as Json, json};

use typo3_project::files::{canonical, copy_directory, failed};
use typo3_project::project::{Project, read};
use typo3_project::update::{Admin, create_instance, insert, password_hash};

use typo3_project::{Error, is_checkout, projects};

use crate::projects as commands;
use crate::ui::{self, Step};

/// The password of all users of a demo.
const PASSWORD: &str = "password";

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum Name {
    Demo,
    Camino,
}

/// Creates a demo in a directory that is new or empty. Without one it is `<name>-instance` in
/// `var/` of the checkout, or in the directory of the installed tool.
pub fn create(
    name: Name,
    directory: Option<PathBuf>,
    repository: PathBuf,
    port: Option<u16>,
    is_started: bool,
) -> Result<(), Error> {
    if let Some(port) = port {
        typo3_project::port::require_free(port, "typo3-rust demo")?;
    }
    let directory = match directory {
        Some(directory) => directory,
        None => match is_checkout(&repository) {
            true => repository.join("var"),
            false => typo3_project::home()?,
        }
        .join(format!("{}-instance", name.text())),
    };
    if std::fs::read_dir(&directory).is_ok_and(|mut entries| entries.next().is_some()) {
        return Err(Error::new(format!("{} is not empty.", directory.display()))
            .next("Name a new directory for the demo."));
    }
    std::fs::create_dir_all(&directory).map_err(failed(&directory))?;
    let project = Project::of_instance(&directory, repository)?;
    let step = Step::start("Creating the demo");
    let (_, users) = fill(name, &project, PASSWORD, None, None)?;
    step.done(&format!(
        "Created `{}` with the users {}, all with the password \"{PASSWORD}\"",
        project.instance.display(),
        users.join(", ")
    ));
    let entry = projects::add(&project.instance, None, port)?;
    if is_started {
        commands::start(&entry)?;
        commands::addresses(&entry);
    } else {
        ui::next(&format!("`typo3-rust start {}` starts it.", entry.name));
    }
    ui::result(
        json!({"instance": project.instance, "users": users, "name": entry.name, "url": entry.url()}),
        "",
    );
    Ok(())
}

impl Name {
    fn text(self) -> &'static str {
        match self {
            Name::Demo => "demo",
            Name::Camino => "camino",
        }
    }
}

/// Creates the instance of a project with the content of a demo and the extensions of the project.
/// Returns the administrator and the names of all users, who have the same password.
pub fn fill(
    name: Name,
    project: &Project,
    password: &str,
    title: Option<&str>,
    database: Option<&Json>,
) -> Result<(Admin, Vec<String>), Error> {
    let (directory, repository) = (&project.instance, &project.repository);
    let path = repository.join(format!("crates/server/demo/content/{}.json", name.text()));
    let content: Json = serde_json::from_str(&read(&path)?)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    project.link_extensions()?;
    let mut keys = Vec::new();
    for key in content["extensions"].as_array().into_iter().flatten() {
        let key = key.as_str().unwrap_or_default();
        if !repository.join("typo3/sysext").join(key).is_dir() {
            let extensions = directory.join("typo3conf/ext");
            std::fs::create_dir_all(&extensions).map_err(failed(&extensions))?;
            let source = canonical(&repository.join("crates/server/demo/Extensions").join(key))?;
            let target = extensions.join(key);
            if is_checkout(repository) {
                std::os::unix::fs::symlink(source, &target).map_err(failed(&target))?;
            } else {
                // An update removes the directory
                copy_directory(&source, &target, &|_| false, &ui::note)?;
            }
        }
        keys.push(key.to_string());
    }
    keys.extend(project.packages.iter().map(|package| package.key.clone()));
    write_files(&content["files"], repository, directory)?;
    let mut settings = content["settings"].clone();
    if let Some(title) = title {
        settings["SYS"]["sitename"] = title.into();
    }
    if let Some(database) = database {
        settings["DB"] = serde_json::json!({"Connections": {"Default": database}});
    }
    create_instance(project, &keys, &settings, |connection, _| {
        let password = password_hash(password)?;
        for (table, rows) in content["records"].as_object().into_iter().flatten() {
            for row in rows.as_array().into_iter().flatten() {
                let mut row = row.clone();
                if ["be_users", "fe_users"].contains(&table.as_str()) {
                    row["password"] = password.as_str().into();
                }
                // PostgreSQL keeps times in 32 bits, as TYPO3 creates its columns there: the
                // record that starts in the year 2100 starts at their end, in 2038.
                if connection.platform() == typo3_database::Platform::PostgreSql {
                    for field in ["starttime", "endtime"] {
                        if row[field]
                            .as_i64()
                            .is_some_and(|time| time > i64::from(i32::MAX))
                        {
                            row[field] = i32::MAX.into();
                        }
                    }
                }
                insert(connection, table, &row)?;
            }
        }
        Ok(())
    })?;
    let users = |table: &str| {
        let users = content["records"][table].as_array().into_iter().flatten();
        users
            .filter_map(|user| Some(user["username"].as_str()?.to_string()))
            .collect::<Vec<_>>()
    };
    let admin = Admin {
        user: users("be_users").into_iter().next().unwrap_or_default(),
        password: password.into(),
    };
    Ok((admin, [users("be_users"), users("fe_users")].concat()))
}

fn write_files(files: &Json, repository: &Path, directory: &Path) -> Result<(), String> {
    for (path, file) in files.as_object().into_iter().flatten() {
        let is_below = Path::new(path)
            .components()
            .all(|part| matches!(part, Component::Normal(_)));
        if !is_below {
            return Err(format!("{path}: not in the instance"));
        }
        let target = directory.join(path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(failed(parent))?;
        }
        let content = match file["source"].as_str() {
            Some(source) => {
                let source = repository.join(source);
                std::fs::read(&source).map_err(failed(&source))?
            }
            None => file["content"].as_str().unwrap_or_default().into(),
        };
        std::fs::write(&target, content).map_err(failed(&target))?;
        if let Some(modified) = file["modified"].as_u64() {
            // The index of files has this time
            std::fs::File::options()
                .write(true)
                .open(&target)
                .and_then(|file| file.set_modified(UNIX_EPOCH + Duration::from_secs(modified)))
                .map_err(failed(&target))?;
        }
    }
    Ok(())
}
