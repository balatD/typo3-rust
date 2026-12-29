//! The import from the beginning to the end, complete or undone. A mark in the new directory says
//! that an import is under way: after an interruption the next one removes what is there and
//! starts again.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value as Json, json};
use typo3_configuration::{Array, Key, Value, from_json, settings as settings_yaml};
use typo3_database::{Connection, ConnectionParameters, Driver, ErrorKind, Platform};
use typo3_schema::{Table, Target as SchemaTarget};
use typo3_server::Config;
use typo3_server::database::{connect, describe};
use typo3_server::environment::{assemble_parts, extension_keys, write_extension_keys};

use super::database::{Load, UNUSED, assumed_target, for_writing, message, read};
use super::settings::Source;
use super::{Area, Finding, Findings, Found, PackageKind, Severity, Target};
use super::{extensions, files, find, pages, report, settings, sql_dump};
use crate::database::{Found as State, Server, System, prepare};
use crate::files::{canonical, failed};
use crate::project::PROJECT_FILE;
use crate::update::{expected_tables, text};
use crate::{Error, Notes, Project};

/// What the user has decided.
pub struct Options {
    /// The project of TYPO3 (PHP).
    pub source: PathBuf,
    /// The new project; `None` only looks (`--check`).
    pub directory: Option<PathBuf>,
    /// The database server of the new project; `None` is the file of SQLite.
    pub server: Option<Server>,
    /// Use a database that has tables, as long as none of them has a name the import needs.
    pub with_tables: bool,
    /// A dump instead of the database of the project.
    pub dump: Option<PathBuf>,
    /// The database of the project as it is reached from here.
    pub database: Source,
    /// Directories outside of the project that may be read.
    pub outside: Vec<PathBuf>,
    /// Write the password of the mail server into `settings.yaml`.
    pub keep_passwords: bool,
    /// What Git does not see in the new project.
    pub ignored: &'static str,
}

/// Where the import is, for tests that stop it there.
pub type Step<'a> = &'a mut dyn FnMut(&str) -> Result<(), String>;

/// The mark of an import that is under way, with what it works on.
pub const MARK: &str = ".typo3-rust-import.json";
/// The tables it created in the database of a server, one per line.
const TABLES: &str = ".typo3-rust-import.tables";

/// Everything the import writes into the directory of the project.
const OWN: [&str; 8] = [
    PROJECT_FILE,
    ".gitignore",
    "instance",
    "packages",
    "build",
    report::MARKDOWN,
    report::JSON,
    TABLES,
];

pub struct Imported {
    pub found: Found,
    pub findings: Findings,
}

/// Imports the project, or only says what an import would take over.
pub fn run(
    options: &Options,
    repository: &Path,
    notes: Notes<'_>,
    step: Step<'_>,
) -> Result<Imported, Error> {
    let mut findings = Findings::default();
    let found = find::find(&options.source, &mut findings)?;
    let outside = options
        .outside
        .iter()
        .map(|directory| canonical(directory))
        .collect::<Result<Vec<_>, _>>()?;
    let refusal = find::refusal(&found.version);
    let Some(directory) = options.directory.as_deref() else {
        if let Some(refusal) = refusal {
            findings.push(Finding {
                action: refusal.next,
                ..Finding::new(
                    Area::Project,
                    Severity::Unsupported,
                    format!("TYPO3 {}", found.version),
                    refusal.message,
                )
            });
        }
        // What the settings and extensions mean can only be computed from files.
        let work = Temporary::new()?;
        let target = target(&work.0, repository);
        Import {
            options,
            outside,
            found: &found,
            findings: &mut findings,
            target: &target,
            notes,
            is_check: true,
        }
        .run(&mut |_| Ok(()))?;
        return Ok(Imported { found, findings });
    };
    if let Some(refusal) = refusal {
        return Err(refusal);
    }
    check_directory(directory, &found)?;
    let is_new = !directory.exists();
    if directory.join(MARK).is_file() {
        recover(directory, options.server.as_ref())?;
        notes(
            "An import into this directory was interrupted. What it left is removed, and it starts again.",
        );
    }
    let left = match &options.server {
        Some(server) => prepare_server(server, options.with_tables)?,
        None => String::new(),
    };
    std::fs::create_dir_all(directory).map_err(failed(directory))?;
    let directory = canonical(directory)?;
    let target = target(&directory, repository);
    let result = mark(&directory, &found, options.server.as_ref()).and_then(|()| {
        Import {
            options,
            outside,
            found: &found,
            findings: &mut findings,
            target: &target,
            notes,
            is_check: false,
        }
        .run(step)
    });
    if let Err(mut error) = result {
        if let Err(problem) = recover(&directory, options.server.as_ref()) {
            error.message += &format!(" What was written could not be removed: {problem}");
        } else {
            error.message += " Nothing was imported, and the original is as before.";
            error.message += &left;
        }
        if is_new {
            let _ = std::fs::remove_dir(&directory);
        }
        return Err(error);
    }
    // From here on it counts
    let _ = std::fs::remove_file(directory.join(TABLES));
    let mark = directory.join(MARK);
    std::fs::remove_file(&mark).map_err(failed(&mark))?;
    Ok(Imported { found, findings })
}

fn target(directory: &Path, repository: &Path) -> Target {
    Target {
        directory: directory.into(),
        instance: directory.join("instance"),
        packages: directory.join("packages"),
        repository: repository.into(),
    }
}

/// A directory that is gone afterwards, readable only for the user.
struct Temporary(PathBuf);

impl Temporary {
    fn new() -> Result<Self, Error> {
        let name = format!(
            "typo3-rust-import-{}",
            typo3_authentication::php::random_hex(24)
        );
        let directory = std::env::temp_dir().join(name);
        crate::projects::private_directory(&directory)?;
        Ok(Self(canonical(&directory)?))
    }
}

impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The new project is an empty directory, or what an interrupted import left, and lies beside the
/// original: neither is inside of the other.
fn check_directory(directory: &Path, found: &Found) -> Result<(), Error> {
    let absolute = std::path::absolute(directory).map_err(failed(directory))?;
    // Links in the part of the path that exists
    let real = absolute.ancestors().find_map(|path| {
        let real = path.canonicalize().ok()?;
        Some(real.join(absolute.strip_prefix(path).ok()?))
    });
    let real = real.unwrap_or(absolute);
    if real.starts_with(&found.root) || found.root.starts_with(&real) {
        return Err(Error::new(format!(
            "{} is in the directory of the original, or the other way round. The original stays as it is.",
            directory.display()
        ))
        .next("Choose a directory beside it."));
    }
    let entries = match std::fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(failed(directory)(error).into()),
    };
    if directory.join(MARK).is_file() {
        return Ok(());
    }
    let is_used = entries.flatten().any(|entry| {
        ![".git", ".DS_Store"]
            .iter()
            .any(|name| entry.file_name() == *name)
    });
    match is_used {
        true => Err(Error::new(format!("{} is not empty.", directory.display()))
            .next("Choose a new directory.")),
        false => Ok(()),
    }
}

fn place(server: Option<&Server>) -> Json {
    match server {
        Some(server) => json!({"host": server.host, "port": server.port, "name": server.name}),
        None => Json::Null,
    }
}

fn mark(directory: &Path, found: &Found, server: Option<&Server>) -> Result<(), Error> {
    let path = directory.join(MARK);
    let content = json!({"source": found.root, "database": place(server)});
    Ok(std::fs::write(&path, content.to_string()).map_err(failed(&path))?)
}

/// Removes what an import wrote that did not come to its end: the tables it created, and its own
/// files. Everything else in the directory stays.
fn recover(directory: &Path, server: Option<&Server>) -> Result<(), Error> {
    let path = directory.join(MARK);
    let mark: Json = std::fs::read(&path)
        .ok()
        .and_then(|content| serde_json::from_slice(&content).ok())
        .unwrap_or_default();
    let tables = std::fs::read_to_string(directory.join(TABLES)).unwrap_or_default();
    if !tables.is_empty() {
        let server = server
            .filter(|_| mark["database"] == place(server))
            .ok_or_else(|| {
                Error::new(format!(
                    "The interrupted import has written into the database \"{}\" on {}:{}.",
                    mark["database"]["name"].as_str().unwrap_or_default(),
                    mark["database"]["host"].as_str().unwrap_or_default(),
                    mark["database"]["port"]
                ))
                .next("Name the same database again, so that its tables can be removed.")
            })?;
        let connection = Connection::connect(&for_writing(&server.parameters()?))
            .map_err(|error| Error::new(message(error)))?;
        let present = connection.table_names().map_err(message)?;
        // A line that is not complete names a table that was not created
        let complete = tables
            .rsplit_once('\n')
            .map_or("", |(complete, _)| complete);
        for table in complete
            .lines()
            .filter(|table| present.iter().any(|name| name == table))
        {
            let sql = format!("DROP TABLE {}", connection.quote_identifier(table));
            connection.execute_batch(&sql).map_err(message)?;
        }
    }
    for name in OWN {
        let path = directory.join(name);
        let Ok(data) = path.symlink_metadata() else {
            continue;
        };
        let removed = match data.is_dir() {
            true => std::fs::remove_dir_all(&path),
            false => std::fs::remove_file(&path),
        };
        removed.map_err(failed(&path))?;
    }
    match std::fs::remove_file(&path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            Err(failed(&path)(error).into())
        }
        _ => Ok(()),
    }
}

/// Notes a table before it is created.
fn journal(directory: &Path, table: &str) -> Result<(), String> {
    let path = directory.join(TABLES);
    std::fs::File::options()
        .create(true)
        .append(true)
        .open(&path)
        .and_then(|mut file| writeln!(file, "{table}"))
        .map_err(failed(&path))
}

struct Import<'a> {
    options: &'a Options,
    outside: Vec<PathBuf>,
    found: &'a Found,
    findings: &'a mut Findings,
    target: &'a Target,
    notes: Notes<'a>,
    is_check: bool,
}

impl Import<'_> {
    fn run(mut self, step: Step<'_>) -> Result<(), Error> {
        let instance = &self.target.instance;
        step("directories")?;
        for directory in ["typo3conf/sites", "typo3temp", "fileadmin"] {
            let directory = instance.join(directory);
            std::fs::create_dir_all(&directory).map_err(failed(&directory))?;
        }
        std::fs::create_dir_all(&self.target.packages).map_err(failed(&self.target.packages))?;
        for (name, content) in [
            (PROJECT_FILE, "{\n  \"extensions\": []\n}\n"),
            (".gitignore", self.options.ignored),
        ] {
            let path = self.target.directory.join(name);
            std::fs::write(&path, content).map_err(failed(&path))?;
        }

        step("settings")?;
        let keys = self.settings()?;

        step("database")?;
        let config = Config {
            instance: instance.clone(),
            repository: self.target.repository.clone(),
            extensions: self.target.directory.join("build/extensions"),
            register: |_| {},
        };
        let (environment, parameters) = assemble_parts(&config, &keys).map_err(text)?;
        let connection = match self.is_check {
            true => None,
            false => {
                let parameters = for_writing(&parameters);
                Some(connect(&parameters, Duration::ZERO).map_err(text)?)
            }
        };
        let target = match (&connection, &self.options.server) {
            (Some(connection), _) => SchemaTarget::of(connection).map_err(message)?,
            (None, None) => assumed_target(Platform::Sqlite),
            (None, Some(server)) => assumed_target(match server.system {
                System::Sqlite => Platform::Sqlite,
                System::MariaDb => Platform::MariaDb,
                System::MySql => Platform::MySql,
                System::Postgres => Platform::PostgreSql,
            }),
        };
        let expected = expected_tables(&environment, &target)?;
        let kept = self.content(connection.as_ref(), target, expected, step)?;

        step("files")?;
        let rows = kept.get("sys_file_storage").cloned().unwrap_or_default();
        let target = (!self.is_check).then_some(self.target);
        files::storages(
            self.found,
            target.zip(connection.as_ref()),
            &rows,
            &self.outside,
            self.findings,
            self.notes,
        )?;
        drop(connection);
        step("sites")?;
        files::sites(self.found, target, self.findings)?;
        self.user_tsconfig(&kept);
        let tasks = kept.get("tx_scheduler_task");
        self.tasks(tasks.map(Vec::as_slice).unwrap_or_default());

        step("extensions")?;
        if !self.is_check {
            write_extension_keys(instance, &keys).map_err(text)?;
        }
        extensions::extensions(
            self.found,
            target,
            &self.target.repository,
            self.findings,
            self.notes,
        )?;
        self.forget_used_tables();
        let missing = self.findings.0.iter();
        let missing = missing.filter(|finding| finding.is_protection).count();
        if missing > 0 {
            let detail = format!(
                "The new project is less protected than the original: {missing} findings below are about a check or a Content Security Policy that is missing"
            );
            self.findings.push(
                Finding::new(Area::Extensions, Severity::Summary, "Security", detail)
                    .action("Go through them before the site goes online."),
            );
        }
        if let Some(target) = target {
            step("update")?;
            let project = Project::load(&target.directory, None, target.repository.clone())?;
            self.journal_missing_tables(&project)?;
            crate::update::update(&project, self.notes)?;
            step("pages")?;
            pages::check(self.found, target, self.findings, self.notes)?;
            report::write(&target.directory, self.found, self.findings)?;
        }
        step("end")?;
        Ok(())
    }

    /// The content came before the extensions: their tables are used, although the notes say otherwise.
    fn forget_used_tables(&mut self) {
        let packages = self.found.packages.iter();
        let packages = packages.filter(|package| {
            package.is_active && package.kind == PackageKind::Extension && package.path.is_some()
        });
        let directories: Vec<PathBuf> = packages
            .filter_map(|package| match self.is_check {
                true => package.path.clone(),
                false => Some(self.target.packages.join(&package.key)),
            })
            .collect();
        let is_used = |table: &str| {
            let mut directories = directories.iter();
            directories.any(|directory| has_table(directory, table))
        };
        self.findings
            .0
            .retain(|finding| !(finding.detail.ends_with(UNUSED) && is_used(&finding.subject)));
    }

    /// Writes `settings.yaml` and returns the system extensions that stay active.
    fn settings(&mut self) -> Result<Vec<String>, Error> {
        let mut settings =
            settings::settings(self.found, self.options.keep_passwords, self.findings)?;
        // A check does not need to reach the new server
        if let Some(server) = self.options.server.as_ref().filter(|_| !self.is_check) {
            let database = json!({"Connections": {"Default": server.settings()}});
            settings.insert(Key::from("DB"), from_json(&database));
        }
        // Without it a page with content that needs PHP code answers with status 501.
        let skip = json!({"skipUnsupportedContent": true});
        settings.insert(Key::from("SERVER"), from_json(&skip));
        self.findings.push(
            Finding::new(
                Area::Settings,
                Severity::Note,
                "SERVER.skipUnsupportedContent",
                "is on: visitors do not see content that needs PHP code of an extension, and the rest of the page works",
            )
            .action("Remove it from typo3conf/system/settings.yaml when all content works."),
        );
        let mut factory = factory(&self.target.repository)?;
        merge(&mut factory, settings);
        let path = self.target.instance.join("typo3conf");
        if !settings_yaml::create_file(&path.to_string_lossy(), &factory).map_err(text)? {
            return Err("settings.yaml exists already.".into());
        }
        let system = self.target.repository.join("typo3/sysext");
        let packages = self.found.packages.iter();
        let active: Vec<String> = packages
            .filter(|package| package.is_active && package.kind == PackageKind::System)
            .map(|package| package.key.clone())
            .collect();
        Ok(active
            .into_iter()
            .filter(|key| system.join(key).join("composer.json").is_file())
            .collect())
    }

    /// Copies the content, and returns the rows the files and the scheduler need.
    fn content(
        &mut self,
        connection: Option<&Connection>,
        target: SchemaTarget,
        expected: Vec<Table>,
        step: Step<'_>,
    ) -> Result<std::collections::HashMap<String, Vec<typo3_database::Row>>, Error> {
        let present = match connection {
            Some(connection) => connection.table_names().map_err(message)?,
            None => Vec::new(),
        };
        if !present.is_empty() && !self.options.with_tables {
            return Err(Error::new(format!(
                "The new database has {} tables already.",
                present.len()
            ))
            .next("Name an empty or a new database."));
        }
        let directory = &self.target.directory;
        let is_file = target.platform == Platform::Sqlite;
        let mut creates = |table: &str| {
            step(&format!("table {table}"))?;
            if present.iter().any(|name| name.eq_ignore_ascii_case(table)) {
                return Err(format!(
                    "The new database has a table {table} already, which is not touched. Name an empty or a new database."
                ));
            }
            // Before the table exists, so that it is known whatever happens next
            if !is_file {
                journal(directory, table)?;
            }
            Ok(())
        };
        let mut load = Load::new(connection, target, expected, &mut creates)?;
        // One transaction for a file: faster, and complete or not there
        let transaction = connection.filter(|_| is_file);
        if let Some(connection) = transaction {
            connection.begin_transaction().map_err(message)?;
        }
        let views = match &self.options.dump {
            Some(file) => {
                let rest = sql_dump::read(file, &mut load)?;
                if !rest.is_complete {
                    self.findings.push(
                        Finding::new(
                            Area::Database,
                            Severity::Decision,
                            file.display().to_string(),
                            "does not say that it is complete",
                        )
                        .action("Compare its last lines with the database, or export it again."),
                    );
                }
                if rest.programs > 0 {
                    self.findings.push(Finding::new(
                        Area::Database,
                        Severity::Unsupported,
                        "Triggers and procedures",
                        format!("{} in the dump are left out", rest.programs),
                    ));
                }
                rest.views
            }
            None => {
                let parameters = settings::database(
                    self.found,
                    &self.options.database,
                    &self.outside,
                    self.findings,
                )?;
                read_project(&parameters, &mut load)?
            }
        };
        load.finish()?;
        if let Some(connection) = transaction {
            connection.commit().map_err(message)?;
        }
        load.report(&views, self.findings);
        if !load.copied.iter().any(|copied| copied.table == "pages") {
            return Err(
                "The database of the project has no table \"pages\": it is not one of TYPO3."
                    .into(),
            );
        }
        Ok(std::mem::take(&mut load.kept))
    }

    /// The extensions may need more tables, which an interruption has to remove, too.
    fn journal_missing_tables(&self, project: &Project) -> Result<(), Error> {
        if self.options.server.is_none() {
            return Ok(());
        }
        project.link_extensions()?;
        let mut keys = extension_keys(&project.instance)
            .map_err(text)?
            .unwrap_or_default();
        // `update` adds those of the project to the list
        for package in &project.packages {
            if !keys.contains(&package.key) {
                keys.push(package.key.clone());
            }
        }
        let (environment, parameters) = assemble_parts(&project.config(), &keys).map_err(text)?;
        let connection = connect(&parameters, Duration::ZERO).map_err(text)?;
        let target = SchemaTarget::of(&connection).map_err(message)?;
        let present = connection.table_names().map_err(message)?;
        for table in expected_tables(&environment, &target)? {
            if !present
                .iter()
                .any(|name| name.eq_ignore_ascii_case(&table.name))
            {
                journal(&self.target.directory, &table.name)?;
            }
        }
        Ok(())
    }

    /// Users who perhaps cannot log in, because an extension has functions for conditions in PHP.
    fn user_tsconfig(
        &mut self,
        kept: &std::collections::HashMap<String, Vec<typo3_database::Row>>,
    ) {
        let mut packages = self.found.packages.iter();
        let extension = packages.find(|package| {
            let file = "Configuration/ExpressionLanguage.php";
            package.is_active
                && package.kind == PackageKind::Extension
                && package
                    .path
                    .as_ref()
                    .is_some_and(|path| path.join(file).is_file())
        });
        let Some(extension) = extension.map(|package| package.key.clone()) else {
            return;
        };
        for (table, name, what) in [
            ("be_users", "username", "Backend user"),
            ("be_groups", "title", "Backend group"),
        ] {
            for row in kept.get(table).into_iter().flatten() {
                let text = |name: &str| {
                    row.get(name)
                        .map(|value| value.as_string())
                        .unwrap_or_default()
                };
                let ts_config = text("TSconfig");
                let has_condition = ts_config
                    .lines()
                    .any(|line| line.trim_start().starts_with('['));
                if has_condition && text("deleted") != "1" {
                    self.findings.push(
                        Finding::new(
                            Area::Database,
                            Severity::Decision,
                            format!("{what} \"{}\"", text(name)),
                            format!("has conditions in its TSconfig, and the extension {extension} adds functions for conditions in PHP. With one of them, only administrators can log in to the backend"),
                        )
                        .action("Remove conditions with functions of the extension from the TSconfig."),
                    );
                }
            }
        }
    }

    /// Tasks TYPO3 has not migrated to the form of version 14.
    fn tasks(&mut self, rows: &[typo3_database::Row]) {
        let text = |row: &typo3_database::Row, name: &str| {
            row.get(name)
                .map(|value| value.as_string())
                .unwrap_or_default()
        };
        let old: Vec<String> = rows
            .iter()
            .filter(|row| text(row, "deleted") != "1" && text(row, "tasktype").is_empty())
            .map(|row| text(row, "uid"))
            .collect();
        if !old.is_empty() {
            self.findings.push(
                Finding::new(
                    Area::Database,
                    Severity::Unsupported,
                    "Tasks of the scheduler",
                    format!(
                        "{} tasks are from before TYPO3 14 and will not run (uid {})",
                        old.len(),
                        old.join(", ")
                    ),
                )
                .action("Run the upgrade wizard of EXT:scheduler in the project and import again, or create the tasks again."),
            );
        }
    }
}

/// Reads the database of the project. A server that listens only inside of a container is
/// explained.
fn read_project(
    parameters: &ConnectionParameters,
    load: &mut Load<'_>,
) -> Result<Vec<String>, Error> {
    if parameters.driver == Driver::Sqlite {
        return read_file(parameters, load);
    }
    match Connection::connect_read_only(parameters) {
        Err(error)
            if error.kind == ErrorKind::Connection || error.kind == ErrorKind::ConnectionLost =>
        {
            let refused = [1044, 1045].contains(&error.code)
                || error
                    .sqlstate
                    .as_deref()
                    .is_some_and(|state| state.starts_with("28"));
            let failure = Error::new(format!(
                "The database of the project cannot be opened ({}): {}",
                describe(parameters),
                error.message
            ));
            Err(match refused {
                true => failure.next("Name a user that may read it: `--source-user`, and with `--source-password-env` the environment variable with the password."),
                false => failure.next("A server in Docker or DDEV often listens only inside of its network. Export the database (DDEV: `ddev export-db --file=dump.sql.gz` in the project) and import with `--dump dump.sql.gz`; or name the address it has on this machine with `--source-host 127.0.0.1 --source-port …`, which `ddev describe` shows."),
            })
        }
        Err(error) => Err(Error::new(message(error))),
        Ok(connection) => {
            drop(connection);
            Ok(read(parameters, load)?)
        }
    }
}

/// SQLite with a write-ahead log creates files beside the database even when it only reads. A
/// copy of the files is read then.
fn read_file(parameters: &ConnectionParameters, load: &mut Load<'_>) -> Result<Vec<String>, Error> {
    let file = parameters.path.clone().unwrap_or_default();
    let beside = |end: &str| {
        let mut name = file.clone().into_os_string();
        name.push(end);
        PathBuf::from(name)
    };
    let parts: Vec<&str> = ["-wal", "-journal"]
        .into_iter()
        .filter(|end| beside(end).metadata().is_ok_and(|data| data.len() > 0))
        .collect();
    if parts.is_empty() && !has_write_ahead_log(&file)? {
        return Ok(read(parameters, load)?);
    }
    let work = Temporary::new()?;
    let copy = work.0.join("database.sqlite");
    let state = |file: &Path| {
        let data = file.metadata().ok()?;
        Some((data.len(), data.modified().ok()?))
    };
    let states = || -> Vec<_> {
        std::iter::once("")
            .chain(parts.iter().copied())
            .map(|end| state(&beside(end)))
            .collect()
    };
    let before = states();
    std::fs::copy(&file, &copy).map_err(failed(&file))?;
    for end in &parts {
        std::fs::copy(beside(end), work.0.join(format!("database.sqlite{end}")))
            .map_err(failed(&file))?;
    }
    if states() != before {
        return Err(
            Error::new("The database of the project was written while it was copied.")
                .next("Try again when nobody uses the site."),
        );
    }
    // Takes over what the log has
    let connection =
        Connection::open(&copy.to_string_lossy()).map_err(|error| Error::new(message(error)))?;
    let state = connection.integrity_check().map_err(message)?;
    drop(connection);
    if state != "ok" {
        return Err(Error::new(format!(
            "The database of the project is damaged: {state}"
        )));
    }
    Ok(read(&ConnectionParameters::sqlite(copy), load)?)
}

/// Bytes 18 and 19 of the file are 2 with a write-ahead log.
fn has_write_ahead_log(file: &Path) -> Result<bool, Error> {
    use std::io::Read;
    let mut start = [0; 20];
    let mut opened = std::fs::File::open(file).map_err(failed(file))?;
    match opened.read_exact(&mut start) {
        Ok(()) if start.starts_with(b"SQLite format 3\0") => Ok(start[18] == 2 || start[19] == 2),
        _ => Err(Error::new(format!(
            "{} is no database of SQLite.",
            file.display()
        ))),
    }
}

/// What TYPO3 writes into the settings of every new project, without a database.
fn factory(repository: &Path) -> Result<Array, Error> {
    let core = typo3_server::environment::environment_packages(&json!({"packages": [{
        "key": "core",
        "realPath": format!("{}/typo3/sysext/core/", repository.display()),
    }]}));
    let factory = typo3_configuration::load(&core.active[0], "Configuration/FactoryConfiguration");
    let Some(Value::Array(mut factory)) = factory.map_err(text)? else {
        return Err("The factory configuration is missing.".into());
    };
    factory.remove("DB");
    Ok(factory)
}

fn merge(target: &mut Array, values: Array) {
    for (key, value) in values {
        match (target.get_mut(key.clone()), value) {
            (Some(Value::Array(target)), Value::Array(values)) if !values.is_list() => {
                merge(target, values)
            }
            (_, value) => {
                target.insert(key, value);
            }
        }
    }
}

/// Checks the database of the new project and creates it when it is missing, as `new` does it.
/// One with tables needs the word of the user. Returns what a failed import leaves there.
fn prepare_server(server: &Server, with_tables: bool) -> Result<String, Error> {
    match prepare(&server.parameters()?)? {
        State::Tables(tables) if !with_tables => Err(Error::new(format!(
            "The database \"{}\" has {} tables already.",
            server.name,
            tables.len()
        ))
        .next("Name an empty or a new database. `--database-with-tables` uses this one, as long as no table has a name the import needs.")),
        State::Created => Ok(format!(
            " The database \"{}\", which this command created, is empty and stays.",
            server.name
        )),
        _ => Ok(String::new()),
    }
}

/// Whether an extension has the TCA of a table or names it in `ext_tables.sql`.
fn has_table(extension: &Path, table: &str) -> bool {
    let file = extension.join("Configuration/TCA").join(table);
    let sql = std::fs::read_to_string(extension.join("ext_tables.sql")).unwrap_or_default();
    let mut names = sql.split(|c: char| !c.is_ascii_alphanumeric() && c != '_');
    let mut suffixes = ["yaml", "php"].iter();
    suffixes.any(|suffix| file.with_extension(suffix).is_file()) || names.any(|name| name == table)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_of_an_extension_are_known() {
        let extension = tempfile::tempdir().unwrap();
        let path = extension.path();
        std::fs::create_dir_all(path.join("Configuration/TCA")).unwrap();
        std::fs::write(path.join("Configuration/TCA/tx_a_one.yaml"), "").unwrap();
        std::fs::write(path.join("Configuration/TCA/tx_a_two.php"), "").unwrap();
        std::fs::write(
            path.join("ext_tables.sql"),
            "CREATE TABLE `tx_a_mm` (uid int);",
        )
        .unwrap();
        for (table, expected) in [
            ("tx_a_one", true),
            ("tx_a_two", true),
            ("tx_a_mm", true),
            ("tx_a", false),
            ("tx_b", false),
        ] {
            assert_eq!(has_table(path, table), expected, "{table}");
        }
    }

    #[test]
    fn a_check_leaves_no_directory() {
        let work = Temporary::new().unwrap();
        let path = work.0.clone();
        std::fs::write(path.join("a"), "a").unwrap();
        let mode = std::os::unix::fs::PermissionsExt::mode(&path.metadata().unwrap().permissions());
        assert_eq!(mode & 0o777, 0o700);
        drop(work);
        assert!(!path.exists());
    }
}
