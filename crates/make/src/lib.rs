//! Skeletons: adds an extension, a sitepackage, a plugin, a backend module or a content
//! element with a test to a project. The questions are data, so that the wizard, the options of the
//! command line and the tools for AI assistants use the same ones:
//!
//! ```text
//! let questions = questions(skeleton, project, &answers)?; // defaults follow from the answers
//! let made = make(skeleton, project, repository, &answers)?;
//! ```

mod files;
pub mod plan;

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Value as Json, json};

pub use plan::{ByHand, Made, below};
use typo3_project::Error;
use typo3_project::files::{canonical, failed};
use typo3_project::project::{PROJECT_FILE, Package, extension_paths, is_extension_key};

/// The answers by the name of the question.
pub type Answers = BTreeMap<String, String>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skeleton {
    Extension,
    Sitepackage,
    Plugin,
    Module,
    Content,
}

impl Skeleton {
    pub const ALL: [Self; 5] = [
        Self::Extension,
        Self::Sitepackage,
        Self::Plugin,
        Self::Module,
        Self::Content,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Extension => "extension",
            Self::Sitepackage => "sitepackage",
            Self::Plugin => "plugin",
            Self::Module => "module",
            Self::Content => "content",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Extension => {
                "A small extension with a Rust crate, configuration, icon and labels"
            }
            Self::Sitepackage => {
                "The theme of a site: templates, menus, page layouts, CSS and settings, without Rust code"
            }
            Self::Plugin => {
                "A plugin in an extension: controller, model, repository, table and templates"
            }
            Self::Module => "A backend module in an extension",
            Self::Content => {
                "A content element in an extension: fields, template, preview and icon, without Rust code"
            }
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Text,
    /// "yes" or "no".
    Flag,
    Choice(Vec<String>),
}

#[derive(Clone)]
pub struct Question {
    /// The name of the option and of the parameter for AI assistants.
    pub name: &'static str,
    pub text: &'static str,
    /// What the answer is used for, with an example.
    pub help: &'static str,
    pub kind: Kind,
    /// `None` when there has to be an answer.
    pub default: Option<String>,
    check: fn(&str) -> Result<(), String>,
}

impl Question {
    /// Why an answer is not possible.
    pub fn check(&self, answer: &str) -> Result<(), String> {
        let is_possible = match &self.kind {
            Kind::Text => return (self.check)(answer),
            Kind::Flag => ["yes", "no"].contains(&answer),
            Kind::Choice(choices) => choices.iter().any(|choice| choice == answer),
        };
        let choices = match &self.kind {
            Kind::Choice(choices) if choices.is_empty() => {
                return Err("There is no extension in the project, create one first.".into());
            }
            Kind::Choice(choices) => choices.join(", "),
            _ => "yes, no".into(),
        };
        is_possible
            .then_some(())
            .ok_or_else(|| format!("\"{answer}\" is not possible, only: {choices}"))
    }
}

const KEYWORDS: [&str; 24] = [
    "as", "async", "await", "box", "const", "crate", "dyn", "enum", "extern", "fn", "impl", "lib",
    "loop", "main", "mod", "move", "pub", "register", "self", "static", "std", "struct", "trait",
    "type",
];

fn check_name(what: &str, name: &str) -> Result<(), String> {
    match KEYWORDS.contains(&name) {
        true => Err(format!(
            "{what} \"{name}\" is a word of Rust, choose another one."
        )),
        false => Ok(()),
    }
}

fn check_key(key: &str) -> Result<(), String> {
    if !is_extension_key(key) || key.ends_with('_') || key.contains("__") {
        return Err(
            "The name of the directory becomes the extension key: lower case letters, digits and underscores, starting with a letter, such as packages/book_list."
                .into(),
        );
    }
    check_name("The extension key", key)
}

/// Titles come into YAML, XML, JSON and Rust as they are.
fn check_title(title: &str) -> Result<(), String> {
    let is_special = |c: char| c.is_control() || "<>&\"'\\{}$".contains(c);
    match title.trim().is_empty() || title.contains(is_special) {
        true => Err("The title is a text without < > & \" ' \\ { } $".into()),
        false => Ok(()),
    }
}

fn check_vendor(vendor: &str) -> Result<(), String> {
    let is_name = vendor.starts_with(|c: char| c.is_ascii_uppercase())
        && vendor.bytes().all(|byte| byte.is_ascii_alphanumeric());
    is_name
        .then_some(())
        .ok_or_else(|| "The vendor starts with an upper case letter and has only letters and digits, such as Acme.".into())
}

/// The extension key, the last part of a directory.
fn directory_key(directory: &str) -> String {
    let name = Path::new(directory).file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

fn check_directory(directory: &str) -> Result<(), String> {
    check_key(&directory_key(directory))
}

fn check_element(name: &str) -> Result<(), String> {
    let words = words(name);
    let is_name = name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || " _-".contains(c))
        && name.starts_with(|c: char| c.is_ascii_alphabetic());
    if !is_name {
        return Err(
            "The name has letters and digits and starts with a letter, such as BookList.".into(),
        );
    }
    check_name("The name", &words.join("_"))
}

/// The words of "BookList", "book_list" or "Book list", in lower case.
fn words(name: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    let mut is_new = true;
    let mut previous = ' ';
    for c in name.chars() {
        if !c.is_ascii_alphanumeric() {
            is_new = true;
        } else {
            if is_new || (c.is_ascii_uppercase() && !previous.is_ascii_uppercase()) {
                words.push(String::new());
            }
            if let Some(word) = words.last_mut() {
                word.push(c.to_ascii_lowercase());
            }
            is_new = false;
        }
        previous = c;
    }
    words
}

fn capitalized(word: &str) -> String {
    let (first, rest) = word.split_at(word.len().min(1));
    first.to_ascii_uppercase() + rest
}

fn camel_case(words: &[String]) -> String {
    words.iter().map(|word| capitalized(word)).collect()
}

/// "Book list".
fn title_of(name: &str) -> String {
    capitalized(&words(name).join(" "))
}

/// The key made of a title, e.g. "my_site"; empty if it has no letters for one.
fn key_of(title: &str) -> String {
    let key = words(title).join("_");
    key.trim_start_matches(|c: char| !c.is_ascii_lowercase())
        .to_string()
}

/// The extensions of the project below its directory or elsewhere.
fn packages(project: &Path) -> Result<Vec<Package>, String> {
    if !project.join(PROJECT_FILE).is_file() {
        return Ok(Vec::new());
    }
    extension_paths(project)?
        .iter()
        .map(|path| Package::load(&project.join(path)))
        .collect()
}

/// The sites of the instance.
fn sites(project: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(project.join("instance/typo3conf/sites"));
    let mut sites: Vec<String> = entries
        .into_iter()
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| path.join("config.yaml").is_file())
        .filter_map(|path| Some(path.file_name()?.to_str()?.to_string()))
        .collect();
    sites.sort();
    sites
}

/// The questions about a skeleton. Defaults and choices follow from the project and the answers so
/// far, so ask for them again after each answer.
pub fn questions(
    skeleton: Skeleton,
    project: &Path,
    answers: &Answers,
) -> Result<Vec<Question>, String> {
    let answer = |name: &str| answers.get(name).cloned().unwrap_or_default();
    let question = |name, text, help, default, check| Question {
        name,
        text,
        help,
        kind: Kind::Text,
        default,
        check,
    };
    let filled = |text: String| (!text.is_empty()).then_some(text);
    let vendor = question(
        "vendor",
        "Vendor",
        "The first part of class names and of the package name, such as Acme",
        Some("Vendor".into()),
        check_vendor,
    );
    let directory = |key: String| {
        question(
            "directory",
            "Directory",
            "The new directory, such as packages/book_list; its name becomes the extension key",
            filled(key).map(|key| format!("packages/{key}")),
            check_directory,
        )
    };
    Ok(match skeleton {
        Skeleton::Extension => vec![
            directory(String::new()),
            question(
                "title",
                "Title",
                "A name for people, such as Book list",
                filled(title_of(&directory_key(&answer("directory")))),
                check_title,
            ),
            vendor,
            Question {
                kind: Kind::Flag,
                ..question(
                    "sample",
                    "With a sample plugin?",
                    "Adds a plugin that lists records and shows one of them",
                    Some("no".into()),
                    |_| Ok(()),
                )
            },
        ],
        Skeleton::Sitepackage => {
            let title = filled(answer("title")).unwrap_or_else(|| "My site".into());
            let sites = sites(project);
            let mut questions = vec![
                question(
                    "title",
                    "Name of the site",
                    "Shown in the header of each page, a setting of the site",
                    Some("My site".into()),
                    check_title,
                ),
                directory(key_of(&title)),
                vendor,
            ];
            // A new instance uses all sets by itself
            if !sites.is_empty() {
                questions.push(Question {
                    default: sites.first().cloned().filter(|_| sites.len() == 1),
                    kind: Kind::Choice(sites.into_iter().chain(["none".into()]).collect()),
                    ..question(
                        "site",
                        "Site that uses the theme",
                        "The site gets the site set of the theme; none to choose it later in the module Setup",
                        None,
                        |_| Ok(()),
                    )
                });
            }
            questions
        }
        Skeleton::Plugin | Skeleton::Module | Skeleton::Content => {
            let keys: Vec<String> = packages(project)?.into_iter().map(|p| p.key).collect();
            let name = answer("name");
            let example = match skeleton {
                Skeleton::Plugin => "Letters and digits, such as Books",
                Skeleton::Module => "Letters and digits, such as Statistics",
                _ => "Letters and digits, such as Teaser",
            };
            let mut questions = vec![
                question("name", "Name", example, None, check_element),
                Question {
                    default: keys.first().cloned().filter(|_| keys.len() == 1),
                    kind: Kind::Choice(keys),
                    ..question(
                        "extension",
                        "Extension",
                        "The extension of the project that gets the files",
                        None,
                        |_| Ok(()),
                    )
                },
                question(
                    "title",
                    "Title",
                    "What editors see in the backend",
                    filled(title_of(&name)),
                    check_title,
                ),
            ];
            let choice = |name, text, help, choices: &[&str]| Question {
                kind: Kind::Choice(choices.iter().map(ToString::to_string).collect()),
                ..question(name, text, help, Some(choices[0].into()), |_| Ok(()))
            };
            if skeleton == Skeleton::Plugin {
                let words = words(&name);
                let singular = words.join(" ");
                let record = match singular.strip_suffix('s') {
                    _ if singular.is_empty() => String::new(),
                    Some(record) if !record.is_empty() => camel_case(&self::words(record)),
                    _ => camel_case(&words) + "Item",
                };
                questions.push(question(
                    "record",
                    "Name of a record",
                    "The model and its table, in the singular, such as Book",
                    filled(record),
                    check_element,
                ));
            }
            if skeleton == Skeleton::Module {
                questions.push(choice(
                    "parent",
                    "Part of the menu",
                    "Where the module stands in the menu of the backend",
                    &["content", "media", "site", "admin"],
                ));
                questions.push(choice(
                    "access",
                    "Who may use it",
                    "user: administrators and groups that have the module; admin: only administrators",
                    &["user", "admin"],
                ));
            }
            questions
        }
    })
}

/// All answers with the defaults for those that are missing. Every one is checked.
pub fn complete(skeleton: Skeleton, project: &Path, answers: &Answers) -> Result<Answers, String> {
    let names: Vec<&str> = questions(skeleton, project, answers)?
        .iter()
        .map(|question| question.name)
        .collect();
    if let Some(name) = answers.keys().find(|name| !names.contains(&name.as_str())) {
        return Err(format!(
            "`make {}` has no option `{name}`, only: {}",
            skeleton.name(),
            names.join(", ")
        ));
    }
    let mut complete = answers.clone();
    for name in names {
        let questions = questions(skeleton, project, &complete)?;
        let Some(question) = questions.iter().find(|question| question.name == name) else {
            continue;
        };
        let answer = match (complete.get(name), &question.default) {
            (Some(answer), _) => answer.clone(),
            (None, Some(default)) => default.clone(),
            (None, None) => {
                let choices = match &question.kind {
                    Kind::Choice(choices) if !choices.is_empty() => {
                        format!(" ({})", choices.join(", "))
                    }
                    Kind::Choice(_) => {
                        question.check("")?;
                        String::new()
                    }
                    _ => String::new(),
                };
                return Err(format!(
                    "`make {}` needs `{name}`: {}{choices}",
                    skeleton.name(),
                    question.help
                ));
            }
        };
        question
            .check(&answer)
            .map_err(|error| format!("{name}: {error}"))?;
        complete.insert(name.into(), answer);
    }
    Ok(complete)
}

/// Creates the files. Nothing is overwritten; nothing is written if an answer is wrong.
pub fn make(
    skeleton: Skeleton,
    project: &Path,
    repository: &Path,
    answers: &Answers,
) -> Result<Made, Error> {
    let answers = complete(skeleton, project, answers)?;
    Ok(match skeleton {
        Skeleton::Extension => files::extension(project, repository, &answers)?,
        Skeleton::Sitepackage => files::sitepackage(project, repository, &answers)?,
        _ => files::element(skeleton, project, &answers)?,
    })
}

/// A small extension without a plugin, in `target`, which is relative to the project or absolute.
pub fn extension(target: &Path, project: &Path, repository: &Path) -> Result<Made, Error> {
    let directory = ("directory".into(), target.to_string_lossy().into_owned());
    make(
        Skeleton::Extension,
        project,
        repository,
        &Answers::from([directory]),
    )
}

/// The theme of a site with this name. If there is one site already, it uses the theme.
pub fn sitepackage(
    target: &Path,
    project: &Path,
    repository: &Path,
    title: &str,
) -> Result<Made, Error> {
    let answers = Answers::from([
        ("directory".into(), target.to_string_lossy().into_owned()),
        ("title".into(), title.into()),
    ]);
    make(Skeleton::Sitepackage, project, repository, &answers)
}

/// Lists an extension in the project file, which it creates if there is none.
fn list_extension(project: &Path, directory: &Path) -> Result<(), String> {
    let file = project.join(PROJECT_FILE);
    let mut content: Json = match file.exists() {
        true => {
            extension_paths(project)?;
            serde_json::from_slice(&std::fs::read(&file).map_err(failed(&file))?)
                .map_err(|error| format!("{}: {error}", file.display()))?
        }
        false => json!({"extensions": []}),
    };
    // Relative if it is below the project, so that the project can move
    let root = canonical(project)?;
    let directory = canonical(directory)?;
    let listed = directory.strip_prefix(&root).unwrap_or(&directory);
    if let Some(extensions) = content["extensions"].as_array_mut() {
        extensions.push(listed.to_string_lossy().into());
    }
    std::fs::write(&file, format!("{content:#}\n")).map_err(failed(&file))
}

/// A new extension may have the key of no other one.
fn check_new_key(key: &str, project: &Path, repository: &Path) -> Result<(), String> {
    if repository.join("typo3/sysext").join(key).exists() {
        return Err(format!("TYPO3 has an extension {key}, choose another key."));
    }
    match packages(project)?.iter().find(|package| package.key == key) {
        Some(package) => Err(format!(
            "An extension {key} exists in this project, in {}.",
            package.directory.display()
        )),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        for name in ["BookList", "book_list", "Book list", "book-list"] {
            assert_eq!(words(name), ["book", "list"], "{name}");
        }
        assert_eq!(camel_case(&words("book list")), "BookList");
        assert_eq!(title_of("BookList"), "Book list");
        assert_eq!(key_of("My site"), "my_site");
        assert_eq!(key_of("2 Räder"), "r_der");
        assert_eq!(words("FAQ"), ["faq"]);
    }

    #[test]
    fn answers_are_checked_and_completed() {
        let project = tempfile::TempDir::new().unwrap();
        let answers = |list: &[(&str, &str)]| -> Answers {
            list.iter()
                .map(|(name, answer)| (name.to_string(), answer.to_string()))
                .collect()
        };
        let complete = |skeleton, list: &[(&str, &str)]| {
            super::complete(skeleton, project.path(), &answers(list))
        };
        let answer = ("directory", "packages/book_list");
        let extension = complete(Skeleton::Extension, &[answer]).unwrap();
        assert_eq!(extension["title"], "Book list");
        let site = complete(Skeleton::Sitepackage, &[("title", "Our Club")]).unwrap();
        assert_eq!(site["directory"], "packages/our_club");
        for (list, message) in [
            (&[][..], "needs `directory`"),
            (&[("directory", "a/Book")], "lower case"),
            (&[("directory", "type")], "word of Rust"),
            (&[("directory", "a/..")], "lower case"),
            (&[("directory", "a"), ("title", "a\"; evil")], "without"),
            (&[("directory", "a"), ("vendor", "a\\b")], "vendor"),
            (&[("directory", "a"), ("sample", "maybe")], "yes, no"),
            (
                &[("directory", "a"), ("nothing", "a")],
                "no option `nothing`",
            ),
        ] {
            let error = complete(Skeleton::Extension, list).unwrap_err();
            assert!(error.contains(message), "{error}");
        }
        let error = complete(Skeleton::Content, &[("name", "Teaser")]).unwrap_err();
        assert!(error.contains("create one first"), "{error}");
    }
}
