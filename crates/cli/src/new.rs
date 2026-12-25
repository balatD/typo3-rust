//! `typo3-rust new`: a project with a site, asked for step by step or by options.

use std::io::Read;
use std::path::{Path, PathBuf};

use clap::{Args, ValueEnum, ValueHint};
use serde_json::json;
use typo3_make::{Answers, Skeleton, questions};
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
    }
    let password = match new.password_stdin {
        true => Some(password_from_input()?),
        false => None,
    };
    Ok(Plan {
        directory,
        title,
        content: new.content.unwrap_or(Content::Empty),
        extension,
        port: new.port,
        password,
        start: !new.no_start,
    })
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
    let directory = match new.directory {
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
    let title = match new.title {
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
    let extension = match (extension, new.extension_key) {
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
    ask::outro("Here we go")?;
    Ok(Plan {
        directory,
        title,
        content,
        extension,
        port: Some(port),
        password,
        start: !new.no_start,
    })
}

fn check_port(text: &str) -> Result<u16, Error> {
    let port = text.parse().ok().filter(|port| *port > 0);
    let port = port.ok_or_else(|| Error::new("A port is a number from 1 to 65535."))?;
    match port::is_free(port) {
        true => Ok(port),
        false => Err(Error::new(format!("Port {port} is taken."))),
    }
}

/// "~/" as the shell reads it.
fn expand(path: &str) -> PathBuf {
    match (path.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => Path::new(&home).join(rest),
        _ => path.into(),
    }
}

/// What does not belong into a repository: secrets, data and what the tool writes itself.
const IGNORED: &str = "\
/build/
/package/
/package.tar.gz
/snapshots/
/instance/database.sqlite*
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
    let result = fill(plan, &directory, repository);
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
    let step = Step::start("Creating the site");
    let admin = match plan.content {
        Content::Empty => {
            let new = NewInstance {
                site_name: &plan.title,
                password: &password,
            };
            create(&project, &new)?
        }
        Content::Demo => demo::fill(demo::Name::Demo, &project, &password, title)?.0,
        Content::Camino => demo::fill(demo::Name::Camino, &project, &password, title)?.0,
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
