//! `PackageManager`: the extensions of a directory, their versions and their loading order.

use std::collections::HashMap;
use std::path::Path;
use std::sync::LazyLock;

use indexmap::IndexMap;
use regex::Regex;
use serde_json::Value as Json;
use typo3_core::Package;
use typo3_page_renderer::ordering::{Graph, build_graph, calculate_order, find_root_ids};
use typo3_php::{Array, Key, Value};

use crate::Error;

pub const TYPO3_VERSION: &str = "14.3.13";

const NO_VERSION_SET: &str = "1.0.0+no-version-set";

/// An extension as its composer.json describes it.
#[derive(Debug, Clone)]
pub struct Extension {
    pub package: Package,
    pub version: String,
    /// The type "typo3-cms-framework".
    framework: bool,
    requires: Vec<String>,
    suggests: Vec<String>,
    replaces: Vec<String>,
    provides: Vec<String>,
}

fn is_framework_package(name: &str) -> bool {
    include_str!("framework_packages.txt")
        .lines()
        .any(|package| package == name)
}

/// `isComposerDependency()`: PHP and the libraries that are part of TYPO3.
fn is_composer_dependency(name: &str) -> bool {
    !is_framework_package(name)
        && (name == "php"
            || name == "composer-runtime-api"
            || name.starts_with("ext-")
            || include_str!("composer_packages.txt")
                .lines()
                .any(|package| package == name))
}

fn is_package_key_valid(key: &str) -> bool {
    static PATTERN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"^(?:[0-9a-zA-Z_-]+|[a-z0-9_.-]+/[a-z0-9_.-]+|(?i:[a-z0-9]+\.(?:[a-z0-9][.a-z0-9]*)+))$",
        )
        .expect("valid pattern")
    });
    PATTERN.is_match(key)
}

fn names(manifest: &Json, name: &str) -> Vec<String> {
    manifest[name]
        .as_object()
        .into_iter()
        .flat_map(|object| object.keys().cloned())
        .collect()
}

/// The extension in a directory, `None` when it has no composer.json or `PackageManager` skips it.
pub fn read(directory: &Path) -> Result<Option<Extension>, Error> {
    let file = directory.join("composer.json");
    let Ok(content) = std::fs::read(&file) else {
        return Ok(None);
    };
    let Ok(manifest) = serde_json::from_slice::<Json>(&content) else {
        return Ok(None);
    };
    let extra = &manifest["extra"]["typo3/cms"];
    let package_type = manifest["type"].as_str().unwrap_or_default();
    let key = extra["extension-key"].as_str().unwrap_or_default();
    if !package_type.starts_with("typo3-cms-") || key == "0" || !is_package_key_valid(key) {
        return Ok(None);
    }
    let version = [&extra["version"], &manifest["version"]]
        .into_iter()
        .find(|version| !version.is_null());
    if directory.join("ext_emconf.php").is_file()
        && (extra["Package"]["providesPackages"].is_null() || version.is_none())
    {
        return Err(Error::new(format!(
            "unsupported: EXT:{key}/ext_emconf.php is used, because composer.json has no \"version\" or no \"extra.typo3/cms.Package.providesPackages\""
        )));
    }
    let name = manifest["name"].as_str();
    let mut version = version
        .and_then(Json::as_str)
        .unwrap_or(NO_VERSION_SET)
        .to_string();
    if is_framework_package(name.unwrap_or(key)) {
        version = TYPO3_VERSION.to_string();
    } else if let Some(state) = manifest["state"].as_str()
        && version != NO_VERSION_SET
        && !version.contains('-')
    {
        let stability = ["dev", "stable", "alpha", "beta", "RC", "unknown"].contains(&state);
        version = format!("{version}{}{state}", if stability { '-' } else { '+' });
    }
    Ok(Some(Extension {
        package: Package {
            key: key.to_string(),
            composer_name: name.map(str::to_string),
            path: format!("{}/", directory.display()),
        },
        version: normalize_version(&version)
            .map_err(|error| Error::new(format!("{}: {error}", file.display())))?,
        framework: package_type == "typo3-cms-framework",
        requires: names(&manifest, "require"),
        suggests: names(&manifest, "suggest"),
        replaces: names(&manifest, "replace"),
        provides: names(&extra["Package"], "providesPackages"),
    }))
}

/// `scanPackagePathsForExtensions()`: the extensions in the directories below `base_paths`. When
/// several have the same key, that of the first base path is used.
pub fn scan(base_paths: &[&Path]) -> Result<Vec<Extension>, Error> {
    let mut extensions: IndexMap<String, Extension> = IndexMap::new();
    for base_path in base_paths {
        let error = |error| Error::new(format!("{}: {error}", base_path.display()));
        let mut directories = std::fs::read_dir(base_path)
            .map_err(error)?
            .map(|entry| entry.map(|entry| entry.path()))
            .collect::<Result<Vec<_>, _>>()
            .map_err(error)?;
        directories.sort();
        for directory in directories {
            if let Some(extension) = read(&directory)? {
                extensions
                    .entry(extension.package.key.clone())
                    .or_insert(extension);
            }
        }
    }
    Ok(extensions.into_values().collect())
}

/// The system extensions every instance has.
pub const REQUIRED: [&str; 5] = ["core", "backend", "frontend", "extbase", "fluid"];

/// The extensions with these keys, the required ones and the system extensions they need, in
/// loading order. Each is the directory of this name in `system` or else in one of `others`.
pub fn activate(system: &Path, others: &[&Path], keys: &[String]) -> Result<Vec<Extension>, Error> {
    let find = |key: &str| {
        for directory in std::iter::once(&system).chain(others) {
            let directory = directory.join(key);
            if !directory.join("composer.json").is_file() {
                continue;
            }
            let Some(extension) = read(&directory)? else {
                return Err(Error::new(format!(
                    "{}/composer.json is invalid or not that of an extension: it needs a type such as \"typo3-cms-extension\" and extra.typo3/cms.extension-key",
                    directory.display()
                )));
            };
            return match extension.package.key == key {
                true => Ok(extension),
                false => Err(Error::new(format!(
                    "{} has the extension key {}",
                    extension.package.path, extension.package.key
                ))),
            };
        }
        Err(Error::new(format!("The extension {key} does not exist.")))
    };
    let system_extensions = scan(&[system])?;
    let mut wanted: Vec<&str> = REQUIRED.into_iter().collect();
    for key in keys {
        if !wanted.contains(&key.as_str()) {
            wanted.push(key);
        }
    }
    let mut active = Vec::new();
    let mut position = 0;
    while let Some(key) = wanted.get(position).copied() {
        position += 1;
        let extension = find(key)?;
        for name in &extension.requires {
            let required = system_extensions
                .iter()
                .find(|extension| extension.package.composer_name.as_ref() == Some(name))
                .map(|extension| extension.package.key.as_str());
            if let Some(required) = required.filter(|key| !wanted.contains(key)) {
                wanted.push(required);
            }
        }
        active.push(extension);
    }
    sort(active)
}

/// `MetaData::setVersion()`: the version without build metadata, normalized by Composer and
/// shortened to three numbers.
fn normalize_version(version: &str) -> Result<String, String> {
    const MODIFIER: &str =
        r"[._-]?(?:(stable|beta|b|RC|alpha|a|patch|pl|p)((?:[.-]?[0-9]+)*)?)?([.-]?dev)?$";
    static CLASSICAL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"(?i)^v?([0-9]{{1,5}})(\.[0-9]+)?(\.[0-9]+)?(\.[0-9]+)?{MODIFIER}"
        ))
        .expect("valid pattern")
    });
    static DATE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"(?i)^v?([0-9]{{4}}(?:[.:-]?[0-9]{{2}}){{1,6}}(?:[.:-]?[0-9]{{1,3}}){{0,2}}){MODIFIER}"
        ))
        .expect("valid pattern")
    });
    static BRANCH: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)^v?([0-9]+)(\.(?:[0-9]+|[x*]))?(\.(?:[0-9]+|[x*]))?(\.(?:[0-9]+|[x*]))?[.-]?dev$",
        )
        .expect("valid pattern")
    });
    let version = match version.split_once('+') {
        Some(("", _)) => return Err("Version base must not be empty.".into()),
        Some((version, _)) => version,
        None => version,
    }
    .trim();
    if ["master", "trunk", "default"].contains(&version) {
        return Ok(format!("dev-{version}"));
    }
    if let Some(start) = version.get(..4)
        && start.eq_ignore_ascii_case("dev-")
    {
        return Ok(format!("dev-{}", &version[4..]));
    }
    let invalid = || format!("Invalid version string \"{version}\"");
    let (numbers, captures, index) = if let Some(captures) = CLASSICAL.captures(version) {
        let part = |index| captures.get(index).map_or(".0", |part| part.as_str());
        let numbers = format!("{}{}{}", &captures[1], part(2), part(3));
        (numbers, captures, 5)
    } else if let Some(captures) = DATE.captures(version) {
        let numbers: Vec<&str> = captures[1].split(['.', ':', '-']).collect();
        // Only four numbers are shortened to three
        let count = if numbers.len() == 4 { 3 } else { numbers.len() };
        (numbers[..count].join("."), captures, 2)
    } else if let Some(captures) = BRANCH.captures(version) {
        let part = |index| match captures.get(index).map(|part| part.as_str()) {
            None | Some(".x" | ".X" | ".*") => ".9999999",
            Some(part) => part,
        };
        return Ok(format!("{}{}{}-dev", &captures[1], part(2), part(3)));
    } else {
        return Err(invalid());
    };
    let mut result = numbers;
    let text = |index| captures.get(index).map_or("", |part| part.as_str());
    if !text(index).is_empty() {
        let stability = match text(index).to_lowercase().as_str() {
            // Written in another way it is kept
            "stable" if text(index) == "stable" => return Ok(result),
            "a" => "alpha".to_string(),
            "b" => "beta".to_string(),
            "p" | "pl" => "patch".to_string(),
            "rc" => "RC".to_string(),
            stability => stability.to_string(),
        };
        let number = text(index + 1).trim_start_matches(['.', '-']);
        result.push_str(&format!("-{stability}{number}"));
    }
    if !text(index + 2).is_empty() {
        result.push_str("-dev");
    }
    Ok(result)
}

/// The packages by key with the names that refer to them.
struct Registry<'e> {
    extensions: IndexMap<&'e str, &'e Extension>,
    names: HashMap<&'e str, &'e str>,
    provided: Vec<&'e str>,
}

impl<'e> Registry<'e> {
    fn new(extensions: &'e [Extension]) -> Self {
        let mut names = HashMap::new();
        for extension in extensions {
            if let Some(name) = &extension.package.composer_name {
                names.insert(name.as_str(), extension.package.key.as_str());
            }
        }
        // A replacement wins against the package of this name
        for extension in extensions {
            for name in &extension.replaces {
                names.insert(name, &extension.package.key);
            }
        }
        Self {
            extensions: extensions
                .iter()
                .map(|extension| (extension.package.key.as_str(), extension))
                .collect(),
            names,
            provided: extensions
                .iter()
                .flat_map(|extension| extension.provides.iter().map(String::as_str))
                .collect(),
        }
    }

    /// The package keys (or unknown names) of the constraints that matter for the order.
    fn keys(
        &self,
        extension: &Extension,
        constraints: &'e [String],
    ) -> impl Iterator<Item = &'e str> {
        constraints
            .iter()
            .map(String::as_str)
            .filter(move |name| {
                !is_composer_dependency(name)
                    && (is_framework_package(name)
                        || !extension.framework && !self.provided.contains(name))
            })
            .map(|name| self.names.get(name).copied().unwrap_or(name))
    }

    /// `getDependencyArrayForPackage()`. The order does not matter for the graph.
    fn collect_dependencies(
        &self,
        key: &'e str,
        dependencies: &mut Vec<&'e str>,
        visited: &mut Vec<&'e str>,
    ) {
        let Some(extension) = self.extensions.get(key) else {
            return;
        };
        if visited.contains(&key) {
            return;
        }
        visited.push(key);
        for dependency in self.keys(extension, &extension.requires) {
            if !dependencies.contains(&dependency) && !visited.contains(&dependency) {
                dependencies.push(dependency);
            }
            self.collect_dependencies(dependency, dependencies, visited);
        }
    }

    /// `convertConfigurationForGraph()` and `buildDependencyGraph()`.
    fn graph(&self, constraints: &IndexMap<&str, Constraints>) -> Result<Graph, Error> {
        let mut items = Array::new();
        for (key, constraints_of_package) in constraints {
            for dependency in &constraints_of_package.dependencies {
                if !constraints.contains_key(dependency.as_str()) {
                    return Err(Error::new(format!(
                        "The package \"{key}\" depends on \"{dependency}\" which is not present in the system."
                    )));
                }
            }
            let list = |keys: &mut dyn Iterator<Item = &String>| {
                Value::Array(keys.map(|key| Value::from(key.as_str())).collect())
            };
            let suggestions = &constraints_of_package.suggestions;
            let mut item = Array::new();
            item.insert(
                "after",
                list(&mut constraints_of_package.dependencies.iter()),
            );
            item.insert(
                "after-resilient",
                list(
                    &mut suggestions
                        .iter()
                        .filter(|key| constraints.contains_key(key.as_str())),
                ),
            );
            items.insert(Key::from(*key), item);
        }
        build_graph(&items).map_err(|error| Error::new(error.message))
    }
}

#[derive(Clone)]
struct Constraints {
    dependencies: Vec<String>,
    suggestions: Vec<String>,
}

/// `sortActivePackagesByDependencies()`: the extensions in loading order.
pub fn sort(extensions: Vec<Extension>) -> Result<Vec<Extension>, Error> {
    let order = loading_order(&extensions)?;
    let mut extensions: HashMap<String, Extension> = extensions
        .into_iter()
        .map(|extension| (extension.package.key.clone(), extension))
        .collect();
    Ok(order
        .iter()
        .filter_map(|key| extensions.remove(key))
        .collect())
}

fn loading_order(extensions: &[Extension]) -> Result<Vec<String>, Error> {
    let registry = Registry::new(extensions);
    let mut constraints: IndexMap<&str, Constraints> = registry
        .extensions
        .iter()
        .map(|(key, extension)| {
            let mut dependencies = Vec::new();
            registry.collect_dependencies(key, &mut dependencies, &mut Vec::new());
            let suggestions: Vec<&str> = registry
                .keys(extension, &extension.suggests)
                .filter(|key| registry.extensions.contains_key(key))
                .collect();
            let strings = |keys: Vec<&str>| keys.into_iter().map(str::to_string).collect();
            let constraints = Constraints {
                dependencies: strings(dependencies),
                suggestions: strings(suggestions),
            };
            (*key, constraints)
        })
        .collect();
    constraints.sort_by(|a, _, b, _| {
        typo3_php::sort::compare_keys(&Key::from(*a), &Key::from(*b)).cmp(&0)
    });
    // All other extensions come after the framework
    let is_framework = |key: &str| registry.extensions[key].framework;
    let framework = constraints
        .iter()
        .filter(|(key, _)| is_framework(key))
        .map(|(key, constraints)| (*key, constraints.clone()))
        .collect();
    let roots: Vec<String> = find_root_ids(&registry.graph(&framework)?)
        .iter()
        .map(key_string)
        .collect();
    for (key, constraints) in &mut constraints {
        if !is_framework(key) {
            constraints
                .dependencies
                .retain(|key| !framework.contains_key(key.as_str()));
            constraints.dependencies.extend(roots.iter().cloned());
        }
    }
    let order = calculate_order(registry.graph(&constraints)?)
        .map_err(|error| Error::new(error.message))?;
    Ok(order.iter().map(key_string).collect())
}

fn key_string(key: &Key) -> String {
    typo3_page_renderer::util::to_string(&key.to_value())
}
