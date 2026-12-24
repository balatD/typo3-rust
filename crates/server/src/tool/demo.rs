//! `typo3-rust demo`: the demo instances, from the content in `crates/server/demo/content/`, which
//! the PHP tests next to it record.

use std::path::{Component, Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use serde_json::Value as Json;

use super::project::{Project, read};
use super::snapshot::{PASSWORD, create_instance, insert, password_hash};
use super::{canonical, failed};

const DEMOS: [&str; 2] = ["demo", "camino"];

/// Creates a demo in a directory that is new or empty, `var/<name>-instance` without one.
pub fn create(name: &str, directory: Option<PathBuf>, repository: PathBuf) -> Result<(), String> {
    if !DEMOS.contains(&name) {
        return Err(format!(
            "There is no demo {name}, only {}.",
            DEMOS.join(" and ")
        ));
    }
    let directory =
        directory.unwrap_or_else(|| repository.join("var").join(format!("{name}-instance")));
    if std::fs::read_dir(&directory).is_ok_and(|mut entries| entries.next().is_some()) {
        return Err(format!("{} exists and is not empty", directory.display()));
    }
    std::fs::create_dir_all(&directory).map_err(failed(&directory))?;
    let directory = canonical(&directory)?;
    let path = repository.join(format!("crates/server/demo/content/{name}.json"));
    let content: Json = serde_json::from_str(&read(&path)?)
        .map_err(|error| format!("{}: {error}", path.display()))?;

    let project = Project::of_instance(&directory, repository.clone())?;
    let mut keys = Vec::new();
    for key in content["extensions"].as_array().into_iter().flatten() {
        let key = key.as_str().unwrap_or_default();
        if !repository.join("typo3/sysext").join(key).is_dir() {
            let extensions = directory.join("typo3conf/ext");
            std::fs::create_dir_all(&extensions).map_err(failed(&extensions))?;
            let source = canonical(&repository.join("crates/server/demo/Extensions").join(key))?;
            let link = extensions.join(key);
            std::os::unix::fs::symlink(source, &link).map_err(failed(&link))?;
        }
        keys.push(key.to_string());
    }
    write_files(&content["files"], &repository, &directory)?;
    create_instance(&project, &keys, &content["settings"], |connection, _| {
        let password = password_hash()?;
        for (table, rows) in content["records"].as_object().into_iter().flatten() {
            for row in rows.as_array().into_iter().flatten() {
                let mut row = row.clone();
                if ["be_users", "fe_users"].contains(&table.as_str()) {
                    row["password"] = password.as_str().into();
                }
                insert(connection, table, &row)?;
            }
        }
        Ok(())
    })?;
    let users: Vec<&str> = ["be_users", "fe_users"]
        .iter()
        .flat_map(|table| content["records"][table].as_array().into_iter().flatten())
        .filter_map(|user| user["username"].as_str())
        .collect();
    eprintln!(
        "Created {} with the users {}, all with the password \"{PASSWORD}\".",
        directory.display(),
        users.join(", ")
    );
    Ok(())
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
