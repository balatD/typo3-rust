//! The part of an instance only PHP can evaluate: the TCA, `ext_localconf.php` and the database
//! schema. `ProjectInstanceTest.php` sets up an instance with the extensions in Docker.

use std::path::Path;
use std::process::Command;

use serde_json::{Value as Json, json};
use typo3_database::{Connection, Value};

use super::project::{Project, hash, read, run};
use super::{copy_directory, failed};

const TEST: &str = "crates/server/demo/ProjectInstanceTest.php";

/// Creates the instance of the project, or updates it and keeps its content.
pub fn update(project: &Project) -> Result<(), String> {
    if !project.repository.join("vendor/autoload.php").is_file() {
        return Err(format!(
            "The PHP packages are missing. Run this once in {}:\n  Build/Scripts/runTests.sh -b docker -s composer -- install",
            project.repository.display()
        ));
    }
    eprintln!("PHP evaluates TCA, ext_localconf.php and the database schema in Docker ...");
    let staging = format!("var/snapshot-{}", hash(&project.directory));
    let directory = project.repository.join(&staging);
    let _ = std::fs::remove_dir_all(&directory);
    let result = record(project, &staging, &directory).and_then(|()| {
        let snapshot = directory.join("instance");
        if project.instance.join("instance.json").exists() {
            merge(&snapshot, &project.instance)
        } else {
            create(&snapshot, &project.instance)
        }
    });
    let _ = std::fs::remove_dir_all(&directory);
    result
}

/// Writes `<directory>/instance` with copies of the extensions: Docker sees only the checkout.
fn record(project: &Project, staging: &str, directory: &Path) -> Result<(), String> {
    let mut keys = Vec::new();
    for package in &project.packages {
        copy_directory(
            &package.directory,
            &directory.join("extensions").join(&package.key),
            &|path| {
                [".git", "node_modules", "target", "vendor"]
                    .iter()
                    .any(|name| path == Path::new(name))
            },
        )?;
        keys.push(&package.key);
    }
    std::fs::create_dir_all(directory).map_err(failed(directory))?;
    let list = directory.join("extensions.json");
    std::fs::write(&list, json!(keys).to_string()).map_err(failed(&list))?;
    run(Command::new(
        project
            .repository
            .join("Build/Scripts/rustFunctionalOracle.sh"),
    )
    .arg(TEST)
    .env(
        "CONTAINER_COMMON_PARAMS_CI",
        format!("-e TYPO3_RUST_SNAPSHOT={staging}"),
    ))?;
    let path = directory.join("instance/instance.json");
    let json = read(&path)?.replace(
        &format!("/repository/{staging}/extensions/"),
        "/extensions/",
    );
    std::fs::write(&path, json).map_err(failed(&path))
}

fn read_json(path: &Path) -> Result<Json, String> {
    serde_json::from_str(&read(path)?).map_err(|error| format!("{}: {error}", path.display()))
}

/// Writes `instance.json` with the encryption key at once, as a running server may read it.
fn write_environment(snapshot: &Path, instance: &Path, key: Json) -> Result<(), String> {
    let mut environment = read_json(&snapshot.join("instance.json"))?;
    environment["confVars"]["SYS"]["encryptionKey"] = key;
    let new = instance.join("instance.json.new");
    std::fs::write(&new, format!("{environment:#}\n")).map_err(failed(&new))?;
    std::fs::rename(&new, instance.join("instance.json")).map_err(failed(&new))
}

fn create(snapshot: &Path, instance: &Path) -> Result<(), String> {
    copy_directory(snapshot, instance, &|_| false)?;
    // The testing framework uses a well-known key
    let key: String = typo3_authentication::php::random_bytes(48)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    write_environment(snapshot, instance, key.into())?;
    eprintln!(
        "Created {} with the backend user \"admin\", password \"password\".",
        instance.display()
    );
    Ok(())
}

/// Takes over the configuration and the new tables and fields. Files, sites and all records of
/// the instance stay.
fn merge(snapshot: &Path, instance: &Path) -> Result<(), String> {
    let path = instance.join("instance.json");
    let key = read_json(&path)?["confVars"]["SYS"]["encryptionKey"].take();
    for change in update_schema(
        &snapshot.join("database.sqlite"),
        &instance.join("database.sqlite"),
    )
    .map_err(|error| format!("database: {error:?}"))?
    {
        eprintln!("database: {change}");
    }
    write_environment(snapshot, instance, key)?;
    eprintln!("Updated {}, its content is unchanged.", instance.display());
    Ok(())
}

/// Adds the tables, fields and indexes of `new` that `current` does not have.
fn update_schema(new: &Path, current: &Path) -> Result<Vec<String>, typo3_database::Error> {
    let new = Connection::open(&new.to_string_lossy())?;
    let current = Connection::open(&current.to_string_lossy())?;
    let objects = "SELECT type, name, tbl_name, sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' ORDER BY type DESC";
    let text = |row: &typo3_database::Row, name: &str| row[name].as_string();
    let existing: Vec<String> = current
        .fetch_all(objects, &[])?
        .iter()
        .map(|row| text(row, "name"))
        .collect();
    let mut changes = Vec::new();
    current.transactional(|current| {
        for object in new.fetch_all(objects, &[])? {
            let name = text(&object, "name");
            if !existing.contains(&name) {
                current.execute_batch(&text(&object, "sql"))?;
                changes.push(format!("new {} {name}", text(&object, "type")));
                continue;
            }
            if text(&object, "type") != "table" {
                continue;
            }
            let columns = current.table_column_names(&name)?;
            let table = current.quote_identifier(&name);
            for column in new.fetch_all(&format!("PRAGMA table_info({table})"), &[])? {
                let field = text(&column, "name");
                if columns.contains(&field) {
                    continue;
                }
                let mut definition = format!(
                    "{} {}",
                    current.quote_identifier(&field),
                    text(&column, "type")
                );
                if !matches!(column["dflt_value"], Value::Null) {
                    definition += &format!(" DEFAULT {}", text(&column, "dflt_value"));
                }
                if column["notnull"].as_int() == 1 {
                    definition += " NOT NULL";
                }
                current.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {definition}"))?;
                changes.push(format!("new field {name}.{field}"));
            }
        }
        Ok::<(), typo3_database::Error>(())
    })?;
    Ok(changes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_tables_and_fields_keep_the_records() {
        let directory = tempfile::TempDir::new().unwrap();
        let [new, current] = ["new", "current"].map(|name| directory.path().join(name));
        let open = |path: &Path| Connection::open(&path.to_string_lossy()).unwrap();
        open(&current)
            .execute_batch("CREATE TABLE page (uid INTEGER PRIMARY KEY, title TEXT, old TEXT); INSERT INTO page VALUES (1, 'Home', 'kept')")
            .unwrap();
        open(&new)
            .execute_batch("CREATE TABLE page (uid INTEGER PRIMARY KEY, title TEXT, sorting INTEGER DEFAULT 0 NOT NULL, slug VARCHAR(255) DEFAULT '' NOT NULL, note CLOB DEFAULT NULL); CREATE INDEX sorting ON page (sorting); CREATE TABLE item (uid INTEGER PRIMARY KEY); INSERT INTO page (uid, title) VALUES (1, 'New'), (2, 'Other')")
            .unwrap();
        let changes = update_schema(&new, &current).unwrap();
        assert_eq!(
            changes,
            [
                "new field page.sorting",
                "new field page.slug",
                "new field page.note",
                "new table item",
                "new index sorting"
            ]
        );
        let rows = open(&current).fetch_all("SELECT * FROM page", &[]).unwrap();
        let row: Vec<String> = rows[0].values().map(Value::as_string).collect();
        assert_eq!(rows.len(), 1);
        assert_eq!(row, ["1", "Home", "kept", "0", "", ""]);
        assert!(update_schema(&new, &current).unwrap().is_empty());
    }
}
