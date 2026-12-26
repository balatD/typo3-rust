//! `typo3-rust package`: a directory and an archive with everything the server needs.
//!
//! Only what TYPO3 reads at runtime is copied; caches, sessions and processed images are left out
//! and come back on their own.

use std::path::Path;
use std::process::Command;

use serde_json::json;
use typo3_authentication::password_hashing::{Algorithm, PasswordHash};
use typo3_database::Connection;
use typo3_php::Array;
use typo3_server::environment::{EXTENSIONS_FILE, load_environment};

use typo3_project::files::{copy_directory, failed};
use typo3_project::project::{Project, run};

use crate::ui;

/// Tables of an instance that a new installation has to start without.
const EMPTY_TABLES: [&str; 3] = ["be_sessions", "fe_sessions", "sys_file_processedfile"];

pub fn write(project: &Project, binary: &Path, output: &Path) -> Result<(), String> {
    let has_files = project.instance.join(EXTENSIONS_FILE).is_file();
    let config = project.config();
    let environment = load_environment(&config).map_err(|error| error.to_string())?;
    let key = environment["confVars"]["SYS"]["encryptionKey"].as_str();
    if key.unwrap_or_default().len() < 40 {
        return Err(format!(
            "The encryption key of the instance is the public one of the PHP tests or too short, so that everybody could sign logins. Replace SYS.encryptionKey in {} by 96 random hex digits, e.g. from `openssl rand -hex 48`.",
            if has_files {
                "typo3conf/system/settings.yaml"
            } else {
                "instance.json (confVars)"
            }
        ));
    }
    std::fs::create_dir_all(output).map_err(failed(output))?;
    let copy =
        |from: &Path, name: &str| std::fs::copy(from, output.join(name)).map_err(failed(from));
    copy(binary, "typo3-rust")?;
    copy(&project.repository.join("LICENSE.txt"), "LICENSE.txt")?;

    for package in environment["packages"].as_array().into_iter().flatten() {
        let source = Path::new(package["realPath"].as_str().unwrap_or_default());
        let key = package["key"].as_str().unwrap_or_default();
        let target = match source.strip_prefix(&project.repository) {
            _ if source.starts_with(&config.extensions) => Path::new("extensions").join(key),
            Ok(path) if !has_files || path.starts_with("typo3/sysext") => {
                Path::new("repository").join(path)
            }
            _ => Path::new("extensions").join(key),
        };
        copy_directory(
            source,
            &output.join(target),
            &|path| !is_needed(path),
            &ui::note,
        )?;
    }

    let instance = output.join("instance");
    std::fs::create_dir_all(instance.join("typo3temp")).map_err(failed(&instance))?;
    if !has_files {
        copy(
            &project.instance.join("instance.json"),
            "instance/instance.json",
        )?;
    }
    for name in ["typo3conf", "fileadmin"] {
        let source = project.instance.join(name);
        if source.is_dir() {
            let skip = |path: &Path| {
                // Extensions are copied above
                path.ends_with("_processed_") || name == "typo3conf" && path.starts_with("ext")
            };
            copy_directory(&source, &instance.join(name), &skip, &ui::note)?;
        }
    }
    let parameters =
        typo3_server::database::parameters(&config).map_err(|error| error.to_string())?;
    if parameters.driver == typo3_database::Driver::Sqlite {
        let database = instance.join("database.sqlite");
        copy_database(&project.instance.join("database.sqlite"), &database)
            .map_err(|error| format!("database: {error:?}"))?;
        for warning in warnings(&database)? {
            ui::warning(&warning);
        }
    } else {
        // The package has the settings; where it runs, the same server has to be reachable.
        ui::warning(&format!(
            "the database is not part of the package: it stays on its server ({}). The package connects to it with the settings of the instance; a password from an environment variable has to be set where it runs.",
            typo3_server::database::describe(&parameters)
        ));
    }
    if environment["confVars"]["SYS"]["trustedHostsPattern"] == ".*" {
        ui::warning(
            "the site answers to any host name, which can end up in the links of its mails. Set SYS.trustedHostsPattern to the name of the site.",
        );
    }

    let archive = format!("{}.tar.gz", output.display());
    let parent = output.parent().unwrap_or(output);
    run(Command::new("tar")
        // No resource forks from macOS
        .env("COPYFILE_DISABLE", "1")
        .arg("-czf")
        .arg(&archive)
        .arg("-C")
        .arg(if parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            parent
        })
        .arg(output.file_name().unwrap_or_default()))?;
    ui::done(&format!("Wrote `{}` and `{archive}`", output.display()));
    ui::next(&format!(
        "Start it on any machine of this platform: `{}/typo3-rust --listen 127.0.0.1:8080`",
        output.display()
    ));
    ui::result(json!({"directory": output, "archive": archive}), "");
    Ok(())
}

/// Whether the server reads a file or directory of a package.
fn is_needed(path: &Path) -> bool {
    let mut parts = path.iter().filter_map(|part| part.to_str());
    let first = parts.next().unwrap_or_default();
    let is_public_part = matches!(first, "Configuration" | "Resources" | "composer.json")
        || first.starts_with("ext_");
    is_public_part && !path.starts_with("Resources/Private/TypeScript")
}

/// Copies the database as it is at one moment, also while a server writes to it.
fn copy_database(from: &Path, to: &Path) -> Result<(), typo3_database::Error> {
    let source = Connection::open(&from.to_string_lossy())?;
    source.copy_into(to)?;
    let copy = Connection::open(&to.to_string_lossy())?;
    for table in EMPTY_TABLES {
        if !copy.table_column_names(table)?.is_empty() {
            copy.execute_batch(&format!("DELETE FROM {table}"))?;
        }
    }
    copy.vacuum()
}

/// What must not go online: the password of the demos.
fn warnings(database: &Path) -> Result<Vec<String>, String> {
    let error = |error: typo3_database::Error| format!("database: {error:?}");
    let connection = Connection::open(&database.to_string_lossy()).map_err(error)?;
    let mut warnings = Vec::new();
    for (table, kind) in [("be_users", "backend"), ("fe_users", "frontend")] {
        if connection
            .table_column_names(table)
            .map_err(error)?
            .is_empty()
        {
            continue;
        }
        let sql = format!("SELECT username, password FROM {table} WHERE deleted = 0");
        for user in connection.fetch_all(&sql, &[]).map_err(error)? {
            if has_demo_password(&user["password"].as_string()) {
                warnings.push(format!(
                    "the {kind} user \"{}\" has the password \"password\". Change it before anybody else can reach the server.",
                    user["username"].as_string()
                ));
            }
        }
    }
    Ok(warnings)
}

fn has_demo_password(hash: &str) -> bool {
    [
        Algorithm::Argon2i,
        Algorithm::Argon2id,
        Algorithm::Bcrypt,
        Algorithm::Pbkdf2,
        Algorithm::Phpass,
        Algorithm::Blowfish,
        Algorithm::Md5,
    ]
    .into_iter()
    .filter_map(|algorithm| PasswordHash::new(algorithm, &Array::new()).ok())
    .any(|algorithm| {
        algorithm.is_valid_salted_pw(hash)
            && algorithm.check_password(b"password", hash).unwrap_or(false)
    })
}
