//! `typo3-rust new`: a project with a site, asked for step by step or by options.

use std::io::Read;
use std::path::{Path, PathBuf};

use clap::{Args, ValueEnum, ValueHint};
use serde_json::json;
use typo3_make::{Answers, Skeleton, questions};
use typo3_project::database::{Found, PASSWORD_VARIABLE, Password, Server, System, prepare};
use typo3_project::files::{canonical, failed};
use typo3_project::project::{PROJECT_FILE, is_extension_key};
use typo3_project::projects::{self, Entry, default_name};
use typo3_project::update::{Admin, NewInstance, create, generated_password};
use typo3_project::{Error, Project, port};

use crate::command::{Context, show_login};
use crate::ui::{self, Step, ui};
use crate::{ask, demo, projects as commands};

#[derive(Args, Default)]
pub struct New {
    /// The new directory; its name becomes the name of the project
    #[arg(value_hint = ValueHint::DirPath)]
    directory: Option<PathBuf>,
    /// The name of the site (default: from the directory)
    #[arg(long)]
    title: Option<String>,
    /// What the site has at the beginning
    #[arg(long, value_enum)]
    content: Option<Content>,
    /// An extension for your own code
    #[arg(long, value_enum)]
    extension: Option<Extension>,
    /// The key of the extension, such as my_site
    #[arg(long)]
    extension_key: Option<String>,
    /// The port on 127.0.0.1 (default: the next free one)
    #[arg(long)]
    port: Option<u16>,
    /// Read the password of the administrator from the standard input, instead of generating one
    #[arg(long)]
    password_stdin: bool,
    /// Only create the project
    #[arg(long)]
    no_start: bool,
    #[command(flatten)]
    server: ServerOptions,
}

/// Where a new project keeps its database.
#[derive(Args, Default)]
pub struct ServerOptions {
    /// The database: a file of SQLite in the project (default), or a server
    #[arg(long, value_enum)]
    pub database: Option<Database>,
    /// The host of the database server (default: 127.0.0.1)
    #[arg(long)]
    pub database_host: Option<String>,
    /// The port of the database server (default: 3306, PostgreSQL 5432)
    #[arg(long)]
    pub database_port: Option<u16>,
    /// The name of the database (default: from the directory); it is created when it is missing
    #[arg(long)]
    pub database_name: Option<String>,
    /// The user of the database server (default: root, PostgreSQL postgres)
    #[arg(long)]
    pub database_user: Option<String>,
    /// The environment variable with the password of that user (default: TYPO3_DB_PASSWORD)
    #[arg(long)]
    pub database_password_env: Option<String>,
    /// Use a database that has tables: what TYPO3 needs is added, nothing is removed
    #[arg(long)]
    pub database_with_tables: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Database {
    /// SQLite: a file in the project, nothing to set up
    Sqlite,
    /// MariaDB: a server you run, from version 10.4
    Mariadb,
    /// MySQL: a server you run, from version 8.0
    Mysql,
    /// PostgreSQL: a server you run, from version 10
    Postgres,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum PasswordStore {
    /// An environment variable you set where the server starts; the settings only name it
    Environment,
    /// The file settings.yaml of the project, which only you can read and Git ignores
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Content {
    /// Empty site: one page to begin with
    Empty,
    /// Demo: a small site with most content elements
    Demo,
    /// Camino: the default theme of TYPO3 with its example pages
    Camino,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Extension {
    /// None: you can add one later
    None,
    /// Extension: Rust code, configuration, icon and labels
    Plain,
    /// Extension with a sample plugin: it lists records and shows one of them
    Plugin,
    /// Sitepackage: templates, menus, page layouts and CSS of the site, without Rust code
    Sitepackage,
}

/// What the questions or the options decided.
struct Plan {
    directory: PathBuf,
    title: String,
    content: Content,
    extension: Option<(Extension, String)>,
    port: Option<u16>,
    password: Option<String>,
    start: bool,
    /// A database server that was found usable, and how; `None` is the file of SQLite.
    database: Option<(Server, Found)>,
}

pub fn run(new: New, context: &Context) -> Result<(), Error> {
    let repository = context.repository()?;
    let is_asked = ui().interactive && !ui().yes && !new.password_stdin;
    let plan = match is_asked {
        true => wizard(new, &repository, ask::Session::start()?)?,
        false => options(new, &repository)?,
    };
    create_project(&plan, &repository)
}

/// `run()` after a question that was asked already, whose session goes on.
pub fn run_in(session: ask::Session, new: New, context: &Context) -> Result<(), Error> {
    let repository = context.repository()?;
    let plan = wizard(new, &repository, session)?;
    create_project(&plan, &repository)
}

fn create_project(plan: &Plan, repository: &Path) -> Result<(), Error> {
    let (entry, admin) = build(plan, repository)?;
    ui::done(&format!("Created the project `{}`", entry.name));
    if plan.start {
        commands::start(&entry)?;
        commands::addresses(&entry);
    }
    if plan.password.is_none() {
        show_login(&admin);
    }
    let directory = commands::short_path(&entry.directory);
    ui::next(&match plan.start {
        true => {
            format!("Your files are in `{directory}`. `typo3-rust dev` there shows what happens.")
        }
        false => format!("`typo3-rust start {}` starts it.", entry.name),
    });
    let password = plan.password.is_none().then_some(&admin.password);
    ui::result(
        json!({
            "name": entry.name,
            "directory": entry.directory,
            "url": entry.url(),
            "backend": entry.backend(),
            "user": admin.user,
            "generatedPassword": password,
            "isRunning": plan.start,
        }),
        "",
    );
    Ok(())
}

/// Whether a project can be created in this directory.
fn check_directory(directory: &Path) -> Result<(), Error> {
    if directory.as_os_str().is_empty() {
        return Err("Name a directory.".into());
    }
    match std::fs::read_dir(directory) {
        Ok(entries) => {
            // What a new directory gets from others
            let harmless = [".git", ".DS_Store"];
            let is_used = entries
                .flatten()
                .any(|entry| !harmless.iter().any(|name| entry.file_name() == *name));
            match is_used {
                true => Err(Error::new(format!("{} is not empty.", directory.display()))
                    .next("Choose a new directory. `typo3-rust add` puts an existing project on the list.")),
                false => Ok(()),
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(failed(directory)(error).into()),
    }
}

fn check_key(key: &str, repository: &Path) -> Result<(), Error> {
    if !is_extension_key(key) {
        return Err(Error::new(format!("`{key}` is no extension key."))
            .next("Use lower case letters, digits and underscores, starting with a letter, such as my_site."));
    }
    if repository.join("typo3/sysext").join(key).exists() {
        return Err(
            Error::new(format!("TYPO3 has an extension {key}.")).next("Choose another key.")
        );
    }
    Ok(())
}

/// "my-shop" becomes "My shop".
fn default_title(directory: &Path) -> String {
    let directory = std::path::absolute(directory).unwrap_or_default();
    let words = default_name(&directory).replace(['-', '_', '.'], " ");
    let mut letters = words.chars();
    let first = letters.next().map(|first| first.to_ascii_uppercase());
    first.into_iter().chain(letters).collect()
}

fn check_title(title: &str) -> Result<(), Error> {
    let questions = questions(Skeleton::Sitepackage, Path::new(""), &Answers::new())?;
    match questions.iter().find(|question| question.name == "title") {
        Some(question) => Ok(question.check(title)?),
        None => Ok(()),
    }
}

fn default_key(directory: &Path) -> String {
    let name = std::path::absolute(directory).unwrap_or_default();
    let key: String = default_name(&name)
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    match key.starts_with(|c: char| c.is_ascii_lowercase()) {
        true => key,
        false => format!("site_{key}"),
    }
}

fn options(new: New, repository: &Path) -> Result<Plan, Error> {
    let directory = new.directory.ok_or_else(|| {
        Error::new("The directory of the new project is missing.")
            .next("For example: `typo3-rust new my-site`")
    })?;
    check_directory(&directory)?;
    let extension = match (new.extension, new.extension_key) {
        (Some(Extension::None), _) | (None, None) => None,
        (kind, key) => Some((
            kind.unwrap_or(Extension::Plain),
            key.unwrap_or_else(|| default_key(&directory)),
        )),
    };
    let title = new.title.unwrap_or_else(|| default_title(&directory));
    check_title(&title)?;
    if let Some((_, key)) = &extension {
        check_key(key, repository)?;
    }
    if let Some(port) = new.port {
        port::require_free(port, "typo3-rust new")?;
        check_reserved(port)?;
    }
    let password = match new.password_stdin {
        true => Some(password_from_input()?),
        false => None,
    };
    let database = new.server.prepare(&directory)?;
    Ok(Plan {
        directory,
        title,
        content: new.content.unwrap_or(Content::Empty),
        extension,
        port: new.port,
        password,
        start: !new.no_start,
        database,
    })
}

impl ServerOptions {
    /// The server the options name; `None` is the file of SQLite.
    pub fn server(&self, directory: &Path) -> Option<Server> {
        let system = system(self.database)?;
        Some(Server {
            system,
            host: self
                .database_host
                .clone()
                .unwrap_or_else(|| "127.0.0.1".into()),
            port: self.database_port.unwrap_or(system.default_port()),
            name: self
                .database_name
                .clone()
                .unwrap_or_else(|| default_key(directory)),
            user: self
                .database_user
                .clone()
                .unwrap_or_else(|| system.default_user().into()),
            password: Password::Environment(
                self.database_password_env
                    .clone()
                    .unwrap_or_else(|| PASSWORD_VARIABLE.into()),
            ),
        })
    }

    /// The server, checked, with its database, which is created when it is missing.
    pub fn prepare(&self, directory: &Path) -> Result<Option<(Server, Found)>, Error> {
        let Some(server) = self.server(directory) else {
            return Ok(None);
        };
        let found = prepare(&server.parameters()?)?;
        if let Found::Tables(tables) = &found
            && !self.database_with_tables
        {
            return Err(has_tables(&server, tables));
        }
        Ok(Some((server, found)))
    }
}

fn system(database: Option<Database>) -> Option<System> {
    match database? {
        Database::Sqlite => None,
        Database::Mariadb => Some(System::MariaDb),
        Database::Mysql => Some(System::MySql),
        Database::Postgres => Some(System::Postgres),
    }
}

/// A database with tables belongs to somebody.
fn has_tables(server: &Server, tables: &[String]) -> Error {
    let some: Vec<&str> = tables.iter().take(3).map(String::as_str).collect();
    let more = if tables.len() > 3 { ", …" } else { "" };
    Error::new(format!(
        "The database \"{}\" has {} tables already ({}{more}).",
        server.name,
        tables.len(),
        some.join(", ")
    ))
    .next("Name an empty or a new database. `--database-with-tables` uses this one: what TYPO3 needs is added, nothing is removed.")
}

/// The questions about a database server. The password is asked for when its variable is not
/// set; it then counts for this run, and the server needs the variable when it starts again.
pub fn server_questions(new: &ServerOptions, directory: &Path) -> Result<Option<Server>, Error> {
    let database = match new.database {
        Some(database) => database,
        None => ask::choice("Which database?")?,
    };
    let Some(system) = system(Some(database)) else {
        return Ok(None);
    };
    let nothing = |_: &str| Ok(());
    let host = match &new.database_host {
        Some(host) => host.clone(),
        None => ask::text("The host of the database server?", "127.0.0.1", nothing)?,
    };
    let port = match new.database_port {
        Some(port) => port,
        None => {
            let check = |text: &str| match text.parse::<u16>() {
                Ok(port) if port > 0 => Ok(()),
                _ => Err(Error::new("A port is a number from 1 to 65535.")),
            };
            let port = ask::text("Its port?", &system.default_port().to_string(), check)?;
            port.parse().unwrap_or(system.default_port())
        }
    };
    let name = match &new.database_name {
        Some(name) => name.clone(),
        None => ask::text(
            "The name of the database? It is created when it is missing.",
            &default_key(directory),
            |name| match name.is_empty() {
                true => Err(Error::new("Name the database.")),
                false => Ok(()),
            },
        )?,
    };
    let user = match &new.database_user {
        Some(user) => user.clone(),
        None => ask::text(
            "The user of the database server?",
            system.default_user(),
            nothing,
        )?,
    };
    let variable = new
        .database_password_env
        .clone()
        .unwrap_or_else(|| PASSWORD_VARIABLE.into());
    let password = match ask::choice(&format!(
        "Where does the server get the password of \"{user}\" from?"
    ))? {
        PasswordStore::Settings => {
            Password::Settings(ask::password("The password of the database user")?)
        }
        PasswordStore::Environment => {
            if std::env::var_os(&variable).is_none() {
                let password = ask::password(&format!(
                    "{variable} is not set. The password, for this run"
                ))?;
                // SAFETY: the command has one thread while it asks its questions.
                unsafe { std::env::set_var(&variable, password) };
            }
            Password::Environment(variable)
        }
    };
    Ok(Some(Server {
        system,
        host,
        port,
        name,
        user,
        password,
    }))
}

fn database_questions(
    new: &ServerOptions,
    directory: &Path,
) -> Result<Option<(Server, Found)>, Error> {
    let Some(server) = server_questions(new, directory)? else {
        return Ok(None);
    };
    let found = prepare(&server.parameters()?)?;
    if let Found::Tables(tables) = &found
        && !new.database_with_tables
    {
        let question = format!(
            "The database \"{}\" has {} tables already. Use it? What TYPO3 needs is added, nothing is removed.",
            server.name,
            tables.len()
        );
        if !ask::confirm(&question, false)? {
            return Err(has_tables(&server, tables));
        }
    }
    Ok(Some((server, found)))
}

/// The first line of the standard input.
pub fn password_from_input() -> Result<String, Error> {
    let mut input = String::new();
    std::io::stdin()
        .read_to_string(&mut input)
        .map_err(|error| Error::new(format!("standard input: {error}")))?;
    let password = input.lines().next().unwrap_or_default();
    match password.is_empty() {
        true => Err("There is no password on the standard input.".into()),
        false => Ok(password.into()),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum PasswordChoice {
    /// Generate one: it is shown once at the end
    Generate,
    /// Type one
    Type,
}

/// The terminal is as before when the session ends with the last question.
fn wizard(new: New, repository: &Path, _session: ask::Session) -> Result<Plan, Error> {
    let depth = ui().err;
    // Lines need a carriage return in raw mode
    let logotype = format!("\n{}\n\n", depth.logotype()).replace('\n', "\r\n");
    eprint!("{logotype}");
    ask::intro("A new project")?;
    let directory = match new.directory.clone() {
        Some(directory) => {
            check_directory(&directory)?;
            directory
        }
        None => {
            let is_here = check_directory(Path::new(".")).is_ok();
            let directory = ask::text(
                "In which directory? Its name becomes the name of the project.",
                if is_here { "." } else { "my-site" },
                |text| check_directory(&expand(text)),
            )?;
            expand(&directory)
        }
    };
    let title = match new.title.clone() {
        Some(title) => title,
        None => ask::text(
            "What is the site called?",
            &default_title(&directory),
            check_title,
        )?,
    };
    let content = match new.content {
        Some(content) => content,
        None => ask::choice("What should the site have at the beginning?")?,
    };
    let extension = match new.extension {
        Some(extension) => extension,
        None => ask::choice("An extension for your own code?")?,
    };
    let extension = match (extension, new.extension_key.clone()) {
        (Extension::None, _) => None,
        (kind, Some(key)) => Some((kind, key)),
        (kind, None) => {
            let checkout = repository.to_path_buf();
            let check = move |key: &str| check_key(key, &checkout);
            let key = ask::text("The key of the extension?", &default_key(&directory), check)?;
            Some((kind, key))
        }
    };
    let port = match new.port {
        Some(port) => {
            port::require_free(port, "typo3-rust new")?;
            check_reserved(port)?;
            port
        }
        None => {
            let reserved: Vec<u16> = projects::list()?.iter().map(|entry| entry.port).collect();
            let free = port::next_free(port::FIRST, &reserved);
            let port = ask::text(
                "On which port?",
                &free.map(|port| port.to_string()).unwrap_or_default(),
                |text| check_port(text).map(|_| ()),
            )?;
            check_port(&port)?
        }
    };
    let password = match ask::choice("The password of the administrator \"admin\"?")? {
        PasswordChoice::Generate => None,
        PasswordChoice::Type => {
            let password = ask::password("Password, empty to generate one")?;
            (!password.is_empty()).then_some(password)
        }
    };
    let database = database_questions(&new.server, &directory)?;
    ask::outro("Here we go")?;
    Ok(Plan {
        directory,
        title,
        content,
        extension,
        port: Some(port),
        password,
        start: !new.no_start,
        database,
    })
}

fn check_port(text: &str) -> Result<u16, Error> {
    let port = text.parse().ok().filter(|port| *port > 0);
    let port = port.ok_or_else(|| Error::new("A port is a number from 1 to 65535."))?;
    match port::is_free(port) {
        true => check_reserved(port).map(|()| port),
        false => Err(Error::new(format!("Port {port} is taken."))),
    }
}

/// A port of another project is refused here, before anything is created: the list of
/// projects would refuse it at the end.
pub fn check_reserved(port: u16) -> Result<(), Error> {
    let projects = projects::list()?;
    match projects
        .iter()
        .find(|entry| entry.port == port && entry.exists())
    {
        Some(other) => Err(Error::new(format!(
            "Port {port} belongs to the project `{}`.",
            other.name
        ))
        .next("Choose another one.")),
        None => Ok(()),
    }
}

/// "~/" as the shell reads it.
pub fn expand(path: &str) -> PathBuf {
    match (path.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => Path::new(&home).join(rest),
        _ => path.into(),
    }
}

/// What does not belong into a repository: secrets, data and what the tool writes itself.
pub const IGNORED: &str = "\
/build/
/package/
/package.tar.gz
/snapshots/
/instance/database.sqlite*
/instance/mails.mbox
/instance/typo3conf/system/settings.yaml
/instance/typo3temp/
/instance/fileadmin/_processed_/
/instance/.restore/
";

/// Creates the project, or nothing.
fn build(plan: &Plan, repository: &Path) -> Result<(Entry, Admin), Error> {
    let is_new = !plan.directory.exists();
    std::fs::create_dir_all(&plan.directory).map_err(failed(&plan.directory))?;
    let directory = canonical(&plan.directory)?;
    let before: Vec<_> = names(&directory)?;
    let result = fill(plan, &directory, repository).map_err(|mut error| {
        // What is left on the server, so that nobody has to look.
        if let Some((server, found)) = &plan.database {
            let name = &server.name;
            error.message += &match found {
                Found::Created => format!(" The database \"{name}\", which this command created, is empty and stays."),
                Found::Empty => format!(" The database \"{name}\" is empty as before."),
                Found::Tables(_) => format!(
                    " The database \"{name}\" had tables before: what this command added there stays, nothing was removed."
                ),
            };
        }
        error
    });
    if result.is_err() {
        // The directory was empty, so that all of it is from here
        for name in names(&directory)? {
            if !before.contains(&name) {
                let path = directory.join(name);
                let _ = std::fs::remove_dir_all(&path).or_else(|_| std::fs::remove_file(&path));
            }
        }
        if is_new {
            let _ = std::fs::remove_dir(&directory);
        }
    }
    result
}

fn names(directory: &Path) -> Result<Vec<std::ffi::OsString>, String> {
    let entries = std::fs::read_dir(directory).map_err(failed(directory))?;
    Ok(entries.flatten().map(|entry| entry.file_name()).collect())
}

fn fill(plan: &Plan, directory: &Path, repository: &Path) -> Result<(Entry, Admin), Error> {
    let write = |name: &str, content: &str| {
        let path = directory.join(name);
        std::fs::write(&path, content).map_err(failed(&path))
    };
    write(PROJECT_FILE, "{\n  \"extensions\": []\n}\n")?;
    write(".gitignore", IGNORED)?;
    if let Some((kind, key)) = &plan.extension {
        let mut answers = Answers::from([("directory".into(), format!("packages/{key}"))]);
        let skeleton = match kind {
            Extension::Sitepackage => Skeleton::Sitepackage,
            _ => Skeleton::Extension,
        };
        match kind {
            Extension::Sitepackage => answers.insert("title".into(), plan.title.clone()),
            Extension::Plugin => answers.insert("sample".into(), "yes".into()),
            _ => None,
        };
        typo3_make::make(skeleton, directory, repository, &answers)?;
        ui::done(&format!("Created the extension `packages/{key}`"));
    }
    let project = Project::load(directory, None, repository.into())?;
    std::fs::create_dir_all(&project.instance).map_err(failed(&project.instance))?;
    let password = plan.password.clone().unwrap_or_else(generated_password);
    let title = Some(plan.title.as_str());
    let database = plan.database.as_ref().map(|(server, _)| server.settings());
    let step = Step::start("Creating the site");
    let admin = match plan.content {
        Content::Empty => {
            let new = NewInstance {
                site_name: &plan.title,
                password: &password,
                database: database.as_ref(),
            };
            create(&project, &new)?
        }
        Content::Demo => {
            demo::fill(
                demo::Name::Demo,
                &project,
                &password,
                title,
                database.as_ref(),
            )?
            .0
        }
        Content::Camino => {
            demo::fill(
                demo::Name::Camino,
                &project,
                &password,
                title,
                database.as_ref(),
            )?
            .0
        }
    };
    step.done("Created the site with its database");
    Ok((projects::add(directory, None, plan.port)?, admin))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_from_directories() {
        for (directory, key) in [
            ("/a/My Shop", "my_shop"),
            ("/a/shop-2", "shop_2"),
            ("/a/9", "site_9"),
        ] {
            assert_eq!(default_key(Path::new(directory)), key);
            assert!(is_extension_key(key));
        }
        assert_eq!(default_title(Path::new("/a/my-shop")), "My shop");
        for (title, is_valid) in [("My shop", true), ("", false), ("a \"b\"", false)] {
            assert_eq!(check_title(title).is_ok(), is_valid, "{title}");
        }
    }
}
