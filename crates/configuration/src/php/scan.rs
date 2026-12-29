//! Finds the PHP code of an extension that TYPO3 calls: event listeners, as `converter/Listeners.php`
//! does, and classes with a known purpose. Nothing is executed.

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use typo3_site::yaml;

use super::parser::{Argument, Attribute, ClassDeclaration};
use super::{Classes, constant_expression, declarations};
use crate::listeners::Listener;
use crate::{Array, Key, Value};

/// The most files and the deepest directory that are looked at.
const FILES: usize = 20_000;
const DEPTH: usize = 30;

const LISTENER: &str = "event.listener";

/// What TYPO3 uses a class for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Purpose {
    Controller,
    ViewHelper,
    DataProcessor,
    Middleware,
    Command,
    SchedulerTask,
    FormFinisher,
    UpgradeWizard,
}

impl fmt::Display for Purpose {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Purpose::Controller => "controller",
            Purpose::ViewHelper => "ViewHelper",
            Purpose::DataProcessor => "data processor",
            Purpose::Middleware => "middleware",
            Purpose::Command => "console command",
            Purpose::SchedulerTask => "scheduler task",
            Purpose::FormFinisher => "finisher of forms",
            Purpose::UpgradeWizard => "upgrade wizard",
        })
    }
}

/// The parents and interfaces that tell the purpose.
const PURPOSES: [(&str, Purpose); 12] = [
    (
        "TYPO3\\CMS\\Extbase\\Mvc\\Controller\\ActionController",
        Purpose::Controller,
    ),
    (
        "TYPO3Fluid\\Fluid\\Core\\ViewHelper\\AbstractViewHelper",
        Purpose::ViewHelper,
    ),
    (
        "TYPO3Fluid\\Fluid\\Core\\ViewHelper\\AbstractTagBasedViewHelper",
        Purpose::ViewHelper,
    ),
    (
        "TYPO3Fluid\\Fluid\\Core\\ViewHelper\\AbstractConditionViewHelper",
        Purpose::ViewHelper,
    ),
    (
        "TYPO3Fluid\\Fluid\\Core\\ViewHelper\\ViewHelperInterface",
        Purpose::ViewHelper,
    ),
    (
        "TYPO3\\CMS\\Frontend\\ContentObject\\DataProcessorInterface",
        Purpose::DataProcessor,
    ),
    (
        "Psr\\Http\\Server\\MiddlewareInterface",
        Purpose::Middleware,
    ),
    (
        "Symfony\\Component\\Console\\Command\\Command",
        Purpose::Command,
    ),
    (
        "TYPO3\\CMS\\Scheduler\\Task\\AbstractTask",
        Purpose::SchedulerTask,
    ),
    (
        "TYPO3\\CMS\\Form\\Domain\\Finishers\\AbstractFinisher",
        Purpose::FormFinisher,
    ),
    (
        "TYPO3\\CMS\\Form\\Domain\\Finishers\\FinisherInterface",
        Purpose::FormFinisher,
    ),
    (
        "TYPO3\\CMS\\Core\\Upgrades\\UpgradeWizardInterface",
        Purpose::UpgradeWizard,
    ),
];

/// A class TYPO3 calls.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeClass {
    pub name: String,
    pub purpose: Purpose,
    /// In the extension.
    pub file: String,
    pub line: usize,
}

/// The code of an extension.
#[derive(Debug, Clone, Default)]
pub struct Code {
    pub listeners: Vec<Listener>,
    pub classes: Vec<CodeClass>,
    /// The number of PHP files with classes.
    pub files: usize,
    /// What could not be looked at.
    pub notes: Vec<String>,
}

struct Scan<'a> {
    extension: &'a str,
    classes: &'a Classes,
    /// By name, with the file
    declarations: HashMap<String, (String, ClassDeclaration)>,
    code: Code,
}

/// Looks at the classes and `Configuration/Services.yaml` of an extension. `classes` finds the
/// classes of others.
pub fn scan(extension: &str, directory: &Path, classes: &Classes) -> Code {
    let mut scan = Scan {
        extension,
        classes,
        declarations: HashMap::new(),
        code: Code::default(),
    };
    let mut own = Classes::default();
    own.add(directory);
    let root = directory.canonicalize();
    let root = root.unwrap_or_else(|_| directory.to_path_buf());
    let mut directories: Vec<PathBuf> = own.directories().map(Path::to_path_buf).collect();
    directories.push(root.join("Classes"));
    directories.sort();
    directories.dedup();
    for directory in &directories {
        // One that is in another is looked at with it
        let is_inside = |other: &&PathBuf| *other != directory && directory.starts_with(other);
        if !directories.iter().any(|other| is_inside(&other)) {
            scan.read(&root, directory, 0);
        }
    }
    scan.classes();
    let services = root.join("Configuration/Services.yaml");
    match std::fs::read_to_string(&services) {
        Ok(source) => scan.services(&source),
        Err(_) if !scan.code.listeners.is_empty() => scan.code.notes.push(
            "Configuration/Services.yaml does not exist: TYPO3 only uses #[AsEventListener] of classes that are services."
                .into(),
        ),
        Err(_) => {}
    }
    let key = |listener: &Listener| {
        let Listener {
            event,
            class,
            method,
            before,
            after,
            ..
        } = listener.clone();
        [event, class, method, before, after]
    };
    scan.code.listeners.sort_by_key(key);
    scan.code.listeners.dedup();
    scan.code
        .classes
        .sort_by(|a, b| (a.purpose, &a.name).cmp(&(b.purpose, &b.name)));
    scan.code
}

impl Scan<'_> {
    fn read(&mut self, root: &Path, directory: &Path, depth: usize) {
        let entries = std::fs::read_dir(directory).into_iter().flatten().flatten();
        let mut paths: Vec<PathBuf> = entries.map(|entry| entry.path()).collect();
        paths.sort();
        for path in paths {
            // Links are not followed
            let Ok(kind) = path.symlink_metadata().map(|data| data.file_type()) else {
                continue;
            };
            let name = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            if kind.is_dir()
                && depth < DEPTH
                && !["vendor", "node_modules"].contains(&name.as_str())
            {
                self.read(root, &path, depth + 1);
            }
            if !kind.is_file() || !name.ends_with(".php") || self.code.files >= FILES {
                continue;
            }
            let relative = path.strip_prefix(root).unwrap_or(&path);
            let relative = relative.to_string_lossy().into_owned();
            let classes = std::fs::read(&path).map_err(|error| error.to_string());
            match classes.and_then(|bytes| declarations(&bytes).map_err(|error| error.to_string()))
            {
                Ok(classes) => {
                    self.code.files += 1;
                    for class in classes {
                        self.declarations
                            .insert(class.name.clone(), (relative.clone(), class));
                    }
                }
                Err(error) => {
                    let note = format!("{relative}: not checked for event listeners: {error}");
                    self.code.notes.push(note);
                }
            }
        }
    }

    fn classes(&mut self) {
        let mut declarations: Vec<_> = self.declarations.values().cloned().collect();
        declarations.sort_by(|(a, _), (b, _)| a.cmp(b));
        for (file, class) in declarations {
            if !class.is_class || class.is_abstract {
                continue;
            }
            for attribute in &class.attributes {
                self.attribute(&file, &class, attribute, None);
            }
            for method in &class.methods {
                for attribute in &method.attributes {
                    self.attribute(&file, &class, attribute, Some(&method.name));
                }
            }
            if let Some(purpose) = self.purpose(&class, 0) {
                self.code.classes.push(CodeClass {
                    name: class.name.clone(),
                    purpose,
                    file,
                    line: class.line,
                });
            }
        }
    }

    fn purpose(&self, class: &ClassDeclaration, depth: usize) -> Option<Purpose> {
        let mut attributes = class.attributes.iter();
        if attributes
            .any(|attribute| attribute.name == "Symfony\\Component\\Console\\Attribute\\AsCommand")
        {
            return Some(Purpose::Command);
        }
        class
            .parent
            .iter()
            .chain(&class.interfaces)
            .find_map(|parent| {
                let mut purposes = PURPOSES.iter();
                if let Some((_, purpose)) = purposes.find(|(name, _)| name == parent) {
                    return Some(*purpose);
                }
                if depth > 10 {
                    return None;
                }
                match self.declarations.get(parent) {
                    Some((_, class)) => self.purpose(class, depth + 1),
                    None => self.purpose(self.classes.find(parent)?.as_ref(), depth + 1),
                }
            })
    }

    // Event listeners

    fn attribute(
        &mut self,
        file: &str,
        class: &ClassDeclaration,
        attribute: &Attribute,
        method: Option<&str>,
    ) {
        let result = self.tags(attribute).and_then(|tags| {
            for mut tag in tags {
                if let Some(method) = method.filter(|_| !tag.isset("method")) {
                    tag.insert("method", method.into());
                }
                self.add(&class.name, &tag)?;
            }
            Ok(())
        });
        if let Err(reason) = result {
            self.code.notes.push(format!(
                "{file}:{}: an event listener that is not in the list: {reason}",
                attribute.line
            ));
        }
    }

    /// The tags "event.listener" an attribute adds.
    fn tags(&self, attribute: &Attribute) -> Result<Vec<Array>, String> {
        let arguments =
            |names: &[&str], only: Option<&str>| self.arguments(&attribute.arguments, names, only);
        match attribute.name.as_str() {
            "TYPO3\\CMS\\Core\\Attribute\\AsEventListener" => {
                let names = ["identifier", "event", "method", "before", "after"];
                Ok(vec![arguments(&names, None)?])
            }
            "Symfony\\Component\\DependencyInjection\\Attribute\\AutoconfigureTag" => {
                let arguments = arguments(&["name", "attributes"], None)?;
                let is_listener = arguments.get("name").and_then(Value::as_str) == Some(LISTENER);
                let attributes = arguments.get("attributes").and_then(Value::as_array);
                Ok(match is_listener {
                    true => vec![attributes.cloned().unwrap_or_default()],
                    false => Vec::new(),
                })
            }
            "Symfony\\Component\\DependencyInjection\\Attribute\\Autoconfigure" => {
                // Other arguments, such as calls, do not matter
                let arguments = arguments(&["tags"], Some("tags"))?;
                Ok(arguments.get("tags").map(listener_tags).unwrap_or_default())
            }
            _ => Ok(Vec::new()),
        }
    }

    fn arguments(
        &self,
        arguments: &[Argument],
        names: &[&str],
        only: Option<&str>,
    ) -> Result<Array, String> {
        let mut result = Array::new();
        for (index, argument) in arguments.iter().enumerate() {
            let name = argument.name.as_deref().or(names.get(index).copied());
            if only.is_some() && argument.name.is_some() && name != only {
                continue;
            }
            let value = constant_expression(&argument.value, self.classes);
            let value = value.map_err(|error| error.reason)?;
            if let Some(name) = name.filter(|_| !value.is_null()) {
                result.insert(name, value);
            }
        }
        Ok(result)
    }

    fn services(&mut self, source: &str) {
        // Tags such as "!tagged_iterator" say nothing about listeners
        static TAGS: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?m)([:\-,\[{(]\s*)!(tagged\w*|service\w*|iterator|abstract|returns_clone|closure)\b")
                .expect("a valid expression")
        });
        let source = TAGS.replace_all(source, "$1");
        let services = match yaml::parse(&source, false) {
            Ok(services) => services.get("services").cloned(),
            Err(error) => {
                self.code.notes.push(format!(
                    "Configuration/Services.yaml: not checked for event listeners: {}",
                    error.message
                ));
                return;
            }
        };
        for (name, service) in services
            .iter()
            .filter_map(Value::as_array)
            .flat_map(Array::iter)
        {
            let name = name.to_php_string();
            if name == "_instanceof" {
                for (class, service) in service.as_array().into_iter().flat_map(Array::iter) {
                    let tags = service.get("tags").map(listener_tags);
                    if tags.is_some_and(|tags| !tags.is_empty()) {
                        self.code.notes.push(format!(
                            "Configuration/Services.yaml, _instanceof {}: event listeners that are not in the list.",
                            class.to_php_string()
                        ));
                    }
                }
                continue;
            }
            for tag in service.get("tags").map(listener_tags).unwrap_or_default() {
                let class = service
                    .get("class")
                    .and_then(Value::as_str)
                    .unwrap_or(&name);
                let class = class.trim_start_matches('\\').to_string();
                let result = match name.as_str() {
                    "_defaults" => Err("the tag is for all services".to_string()),
                    _ => self.add(&class, &tag),
                };
                if let Err(reason) = result {
                    self.code.notes.push(format!(
                        "Configuration/Services.yaml, {name}: an event listener that is not in the list: {reason}"
                    ));
                }
            }
        }
    }

    fn add(&mut self, class: &str, tag: &Array) -> Result<(), String> {
        let text = |name: &str| tag.get(name).map_or(String::new(), Value::to_php_string);
        let method = match text("method") {
            method if method.is_empty() => "__invoke".to_string(),
            method => method,
        };
        let events = match tag.get("event") {
            Some(Value::Array(events)) => events.values().map(Value::to_php_string).collect(),
            Some(event) => vec![event.to_php_string()],
            None => self.parameter_types(class, &method, 0),
        };
        if events.is_empty() {
            return Err(format!("no event for {class}::{method}"));
        }
        for event in events {
            self.code.listeners.push(Listener {
                extension: self.extension.to_string(),
                event: event.trim_start_matches('\\').to_string(),
                class: class.to_string(),
                method: method.clone(),
                before: text("before"),
                after: text("after"),
            });
        }
        Ok(())
    }

    /// The types of the first parameter, which name the events. The method may come from a parent
    /// class or a trait.
    fn parameter_types(&self, class: &str, method: &str, depth: usize) -> Vec<String> {
        let found = match self.declarations.get(class) {
            Some((_, class)) => Some(class.clone()),
            None => self.classes.find(class).map(|class| class.as_ref().clone()),
        };
        let Some(class) = found.filter(|_| depth < 10) else {
            return Vec::new();
        };
        let mut methods = class.methods.iter();
        if let Some(method) = methods.find(|found| found.name.eq_ignore_ascii_case(method)) {
            let types = method.parameters.first().map(|parameter| &parameter.types);
            let is_class = |name: &&String| name.contains('\\');
            return types
                .into_iter()
                .flatten()
                .filter(is_class)
                .cloned()
                .collect();
        }
        let mut parents = class.traits.iter().chain(&class.parent);
        let types = parents.find_map(|parent| {
            let types = self.parameter_types(parent, method, depth + 1);
            (!types.is_empty()).then_some(types)
        });
        types.unwrap_or_default()
    }
}

/// The attributes of the tags "event.listener".
fn listener_tags(tags: &Value) -> Vec<Array> {
    let tags = match tags {
        Value::Array(tags) => tags.values().cloned().collect(),
        tag => vec![tag.clone()],
    };
    let tags = tags.into_iter().filter_map(|tag| {
        let tag = match tag {
            // The short form "- event.listener: {event: …}"
            Value::Array(tag) if tag.len() == 1 => {
                let short = tag.iter().next().and_then(|(name, attributes)| {
                    let mut attributes = attributes.as_array()?.clone();
                    attributes.insert("name", name.to_php_string().into());
                    Some(attributes)
                });
                short.unwrap_or(tag)
            }
            Value::Array(tag) => tag,
            name => [(Key::from("name"), name)].into_iter().collect(),
        };
        (tag.get("name").and_then(Value::as_str) == Some(LISTENER)).then_some(tag)
    });
    tags.collect()
}
