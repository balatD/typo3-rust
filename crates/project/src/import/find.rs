//! Finds a project of TYPO3 in a directory and reads what describes it. Everything in it is
//! data from elsewhere: no path leaves the project, and no file is read without a limit.

use std::io::Read;
use std::path::{Component, Path, PathBuf};

use serde_json::Value as Json;
use typo3_configuration::{Array, Value, php};

use super::{Area, Finding, Findings, Found, FoundLanguage, FoundPackage, FoundSite};
use super::{Mode, PackageKind, Severity};
use crate::Error;
use crate::files::{canonical, failed};
use crate::project::is_extension_key;

/// The largest file with settings or data that is read.
pub const LARGEST_FILE: u64 = 4 << 20;
/// `vendor/composer/installed.json` of large projects has some megabytes.
const LARGEST_LIST: u64 = 64 << 20;

/// Reads a file inside of `root` as a whole. A link that leaves the directory is refused.
pub fn read_inside(root: &Path, path: &Path, largest: u64) -> Result<Vec<u8>, Error> {
    let real = inside(root, path)?;
    let file = std::fs::File::open(&real).map_err(failed(path))?;
    let mut content = Vec::new();
    file.take(largest + 1)
        .read_to_end(&mut content)
        .map_err(failed(path))?;
    match content.len() as u64 > largest {
        true => Err(Error::new(format!(
            "{} is larger than {} MB, which no file of this kind is.",
            path.display(),
            largest >> 20
        ))),
        false => Ok(content),
    }
}

/// The canonical path of something that has to lie in `root`.
pub fn inside(root: &Path, path: &Path) -> Result<PathBuf, Error> {
    let real = canonical(path)?;
    match real.starts_with(root) {
        true => Ok(real),
        false => Err(Error::new(format!(
            "{} leads out of the project, to {}. It is not read.",
            path.display(),
            real.display()
        ))),
    }
}

/// A path of a file of the project, which has to be relative and without `..`.
fn below(root: &Path, relative: &str) -> Result<PathBuf, Error> {
    let is_below = Path::new(relative)
        .components()
        .all(|part| matches!(part, Component::Normal(_) | Component::CurDir));
    match is_below {
        true => Ok(root.join(relative)),
        false => Err(Error::new(format!(
            "composer.json names the directory \"{relative}\", which is not inside of the project."
        ))),
    }
}

/// `path` as a path below the project, for messages.
pub fn relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .display()
        .to_string()
}

fn json(root: &Path, path: &Path) -> Result<Json, Error> {
    let content = read_inside(root, path, LARGEST_LIST)?;
    serde_json::from_slice(&content)
        .map_err(|error| Error::new(format!("{}: {error}", path.display())))
}

/// The project in a directory.
pub fn find(directory: &Path, findings: &mut Findings) -> Result<Found, Error> {
    let root = canonical(directory)?;
    if !root.is_dir() {
        return Err(Error::new(format!("{} is no directory.", root.display())));
    }
    let nothing = || {
        let error = Error::new(format!("There is no TYPO3 in {}.", root.display()));
        let above = root.parent().filter(|above| {
            above.join("vendor/typo3").is_dir() || above.join("composer.json").is_file()
        });
        match above {
            Some(above) => error.next(format!(
                "Name the directory with composer.json, perhaps {}.",
                above.display()
            )),
            None => error.next("Name the directory with composer.json and vendor/, or in classic mode the one with typo3/ and typo3conf/."),
        }
    };
    let is_classic = root.join("typo3/sysext/core").is_dir() && root.join("typo3conf").is_dir();
    if is_classic {
        return classic(root, findings);
    }
    if !root.join("composer.json").is_file() {
        return Err(nothing());
    }
    let composer = json(&root, &root.join("composer.json"))?;
    let extra = &composer["extra"]["typo3/cms"];
    let web = below(&root, extra["web-dir"].as_str().unwrap_or("public"))?;
    let vendor = composer["config"]["vendor-dir"]
        .as_str()
        .unwrap_or("vendor");
    let vendor = below(&root, vendor)?;
    let installed = vendor.join("composer/installed.json");
    if !installed.is_file() {
        return Err(match vendor.is_dir() {
            true => nothing(),
            false => Error::new(format!("{} is missing.", vendor.display()))
                .next("Run `composer install` in the project, so that its packages can be read."),
        });
    }
    let (packages, version) = composer_packages(&root, &vendor, &installed, findings)?;
    let version = version.ok_or_else(nothing)?;
    let web = inside(&root, &web)?;
    // Until TYPO3 11 `typo3conf/`, which a later version still reads
    let config = match root.join("config/system/settings.php").is_file() {
        true => root.join("config"),
        false if web.join("typo3conf/LocalConfiguration.php").is_file() => web.join("typo3conf"),
        false => root.join("config"),
    };
    complete(
        Found {
            mode: Mode::Composer,
            version,
            web,
            vendor: Some(inside(&root, &vendor)?),
            config,
            packages,
            sites: Vec::new(),
            settings: Array::new(),
            root,
        },
        findings,
    )
}

fn classic(root: PathBuf, findings: &mut Findings) -> Result<Found, Error> {
    // The core is often a link to a directory beside the project. Only its version is read.
    let file = root.join("typo3/sysext/core/Classes/Information/Typo3Version.php");
    let source = std::fs::read(&file).map_err(failed(&file))?;
    let source = String::from_utf8_lossy(&source);
    let version = source
        .split_once("VERSION = '")
        .and_then(|(_, rest)| rest.split_once('\''))
        .map(|(version, _)| version.to_string())
        .filter(|version| is_version(version))
        .ok_or_else(|| Error::new(format!("{} names no version.", file.display())))?;
    let packages = classic_packages(&root, findings)?;
    let config = root.join("typo3conf");
    complete(
        Found {
            mode: Mode::Classic,
            version,
            web: root.clone(),
            vendor: None,
            config: inside(&root, &config)?,
            packages,
            sites: Vec::new(),
            settings: Array::new(),
            root,
        },
        findings,
    )
}

fn is_version(version: &str) -> bool {
    version.starts_with(|c: char| c.is_ascii_digit())
        && version.len() < 40
        && version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ".-+".contains(c))
}

fn complete(mut found: Found, findings: &mut Findings) -> Result<Found, Error> {
    found.settings = settings(&found)?;
    found.sites = sites(&found, findings)?;
    Ok(found)
}

/// The file with the settings TYPO3 writes.
pub fn settings_file(found: &Found) -> PathBuf {
    let present = found.config.join("system/settings.php");
    match present.is_file() {
        true => present,
        false => found.config.join("LocalConfiguration.php"),
    }
}

/// The file with settings people write.
pub fn additional_file(found: &Found) -> PathBuf {
    match settings_file(found).ends_with("LocalConfiguration.php") {
        true => found.config.join("AdditionalConfiguration.php"),
        false => found.config.join("system/additional.php"),
    }
}

fn settings(found: &Found) -> Result<Array, Error> {
    let path = settings_file(found);
    if !path.is_file() {
        return Err(Error::new(format!("{} is missing.", path.display()))
            .next("The project has to be set up: TYPO3 writes this file."));
    }
    let source = read_inside(&found.root, &path, LARGEST_FILE)?;
    match php::read_settings(&source) {
        Ok(Value::Array(settings)) => Ok(settings),
        Ok(_) => Err(Error::new(format!("{} returns no array.", path.display()))),
        Err(error) => Err(Error::new(format!(
            "{}:{}: {}",
            path.display(),
            error.line,
            error.reason
        ))
        .next("TYPO3 writes only values into this file. Move code to additional.php.")),
    }
}

/// The packages of Composer: all of them are active. Also the version of TYPO3.
fn composer_packages(
    root: &Path,
    vendor: &Path,
    file: &Path,
    findings: &mut Findings,
) -> Result<(Vec<FoundPackage>, Option<String>), Error> {
    let installed = json(root, file)?;
    // Composer 1 wrote the list alone
    let list = installed["packages"]
        .as_array()
        .or(installed.as_array())
        .ok_or_else(|| Error::new(format!("{} has no list of packages.", file.display())))?;
    let mut version = None;
    let mut packages = Vec::new();
    for package in list {
        let Some(name) = package["name"].as_str() else {
            continue;
        };
        let number = package["version"].as_str().unwrap_or_default();
        let number = number.strip_prefix('v').unwrap_or(number).to_string();
        let kind = package["type"].as_str().unwrap_or_default();
        if name == "typo3/cms-core" {
            version = Some(number.clone()).filter(|version| is_version(version));
        }
        let kind = match kind {
            "typo3-cms-framework" => PackageKind::System,
            _ if kind.starts_with("typo3-cms-") => PackageKind::Extension,
            _ => PackageKind::Library,
        };
        let key = package["extra"]["typo3/cms"]["extension-key"].as_str();
        let key = key.filter(|key| is_extension_key(key)).unwrap_or_default();
        let place = match package["install-path"].as_str() {
            Some(path) => vendor.join("composer").join(path),
            None => vendor.join(name),
        };
        packages.push(FoundPackage {
            key: match kind {
                PackageKind::Library => String::new(),
                _ => key.to_string(),
            },
            path: package_path(root, &place, name, kind, findings),
            composer_name: Some(name.to_string()),
            version: Some(number).filter(|number| !number.is_empty()),
            kind,
            is_active: true,
        });
    }
    // TYPO3 loads the system extensions first
    packages.sort_by_key(|package| package.kind != PackageKind::System);
    Ok((packages, version))
}

/// Where a package lies, if that is inside of the project. Only an extension that is not there is
/// worth a word: the rest of TYPO3 comes with the port.
fn package_path(
    root: &Path,
    place: &Path,
    name: &str,
    kind: PackageKind,
    findings: &mut Findings,
) -> Option<PathBuf> {
    let real = place.canonicalize().ok();
    if let Some(real) = &real
        && real.starts_with(root)
    {
        return Some(real.clone());
    }
    if kind == PackageKind::Extension {
        let detail = match real {
            Some(real) => format!(
                "lies outside of the project, in {}, and is not taken over",
                real.display()
            ),
            None => "is listed, but its directory is missing".into(),
        };
        findings.push(
            Finding::new(Area::Extensions, Severity::Decision, name, detail)
                .action("Copy the extension into the project and run the import again."),
        );
    }
    None
}

/// The packages of `PackageStates.php`.
fn classic_packages(root: &Path, findings: &mut Findings) -> Result<Vec<FoundPackage>, Error> {
    let file = root.join("typo3conf/PackageStates.php");
    let source = read_inside(root, &file, LARGEST_FILE)?;
    let states = php::read_array(&source).map_err(|error| {
        Error::new(format!(
            "{}:{}: {}",
            file.display(),
            error.line,
            error.reason
        ))
    })?;
    let Some(Value::Array(list)) = states.get("packages") else {
        return Err(Error::new(format!("{} lists no packages.", file.display())));
    };
    let mut packages = Vec::new();
    for (key, package) in list.iter() {
        let key = key.to_php_string();
        let path = package.get("packagePath").and_then(Value::as_str);
        let Some(path) = path.filter(|_| is_extension_key(&key)) else {
            continue;
        };
        let kind = match path.starts_with("typo3/sysext/") {
            true => PackageKind::System,
            false => PackageKind::Extension,
        };
        // Until TYPO3 11 inactive packages are listed, too
        let is_active = package
            .get("state")
            .is_none_or(|state| state.as_str() == Some("active"));
        let place = root.join(path);
        let real = package_path(root, &place, &key, kind, findings);
        let composer = real
            .as_ref()
            .and_then(|real| json(root, &real.join("composer.json")).ok())
            .unwrap_or_default();
        let version = composer["extra"]["typo3/cms"]["version"]
            .as_str()
            .or(composer["version"].as_str());
        packages.push(FoundPackage {
            composer_name: composer["name"].as_str().map(str::to_string),
            version: version.map(str::to_string),
            path: real,
            key,
            kind,
            is_active,
        });
    }
    Ok(packages)
}

/// Reads YAML with limits for what a small file can become: references that repeat other
/// references grow without end, and deep nesting exhausts the stack.
pub fn yaml(source: &[u8]) -> Result<Value, String> {
    let source = std::str::from_utf8(source).map_err(|_| "is no UTF-8")?;
    typo3_site::yaml::parse_limited(source, 100, 200_000).map_err(|error| error.message)
}

fn sites(found: &Found, findings: &mut Findings) -> Result<Vec<FoundSite>, Error> {
    let mut directory = found.config.join("sites");
    if !directory.is_dir() {
        // Composer mode before TYPO3 12 has the settings in typo3conf/ and the sites in config/
        directory = found.root.join("config/sites");
    }
    let Ok(entries) = std::fs::read_dir(&directory) else {
        findings.push(Finding::new(
            Area::Sites,
            Severity::Decision,
            "Sites",
            "The project has no site configuration, so no page has an address",
        ));
        return Ok(Vec::new());
    };
    let mut names: Vec<_> = entries.flatten().map(|entry| entry.file_name()).collect();
    names.sort();
    let mut sites = Vec::new();
    for name in names {
        let path = directory.join(&name).join("config.yaml");
        if !path.is_file() {
            continue;
        }
        let place = relative(&found.root, &path);
        let mut problem = |detail: String| {
            findings.push(Finding::new(
                Area::Sites,
                Severity::Unsupported,
                place.clone(),
                detail,
            ));
        };
        let site = read_inside(&found.root, &path, LARGEST_FILE)
            .map_err(|error| error.message)
            .and_then(|source| yaml(&source));
        let site = match site {
            Ok(site) => site,
            Err(message) => {
                problem(format!("cannot be read, the site is left out: {message}"));
                continue;
            }
        };
        let Some(identifier) = name.to_str().map(str::to_string) else {
            problem("has a name that is no UTF-8, the site is left out".into());
            continue;
        };
        let text = |value: &Value, name: &str| {
            value
                .get(name)
                .map(Value::to_php_string)
                .unwrap_or_default()
        };
        let number = |value: &Value, name: &str| text(value, name).parse().unwrap_or(0);
        let languages = match site.get("languages") {
            Some(Value::Array(languages)) => languages
                .values()
                .map(|language| FoundLanguage {
                    id: number(language, "languageId"),
                    title: text(language, "title"),
                    base: text(language, "base"),
                    is_enabled: language.get("enabled").is_none_or(Value::truthy),
                })
                .collect(),
            _ => Vec::new(),
        };
        if let Some(Value::Array(handlers)) = site.get("errorHandling") {
            for handler in handlers.values() {
                let class = text(handler, "errorPhpClassFQCN");
                let is_own = !class.starts_with("TYPO3\\CMS\\Core\\Error\\PageErrorHandler\\");
                if text(handler, "errorHandler") == "PHP" && is_own {
                    findings.push(
                        Finding::new(
                            Area::Sites,
                            Severity::Unsupported,
                            format!("Site \"{identifier}\""),
                            format!(
                                "the PHP class {class} handles errors with status {} and has no Rust code: such requests are answered with status 501",
                                text(handler, "errorCode")
                            ),
                        )
                        .action("Remove the entry from `errorHandling` in the new project to get the error page of TYPO3."),
                    );
                }
            }
        }
        sites.push(FoundSite {
            identifier,
            directory: inside(&found.root, &directory.join(&name))?,
            base: text(&site, "base"),
            root_page: number(&site, "rootPageId"),
            languages,
        });
    }
    Ok(sites)
}

/// Whether the content of this version can be taken over: `None`, or the reason why not.
pub fn refusal(version: &str) -> Option<Error> {
    let major: u32 = version
        .split('.')
        .next()
        .and_then(|major| major.parse().ok())
        .unwrap_or(0);
    match major {
        14 => None,
        ..14 => Some(
            Error::new(format!(
                "The project has TYPO3 {version}, and only 14 can be taken over: the upgrade changes the database, which TYPO3 itself has to do."
            ))
            .next(match major {
                13 => "Upgrade a copy of the project: raise all `typo3/cms-*` to `^14.3` with Composer, run `vendor/bin/typo3 extension:setup` and `vendor/bin/typo3 upgrade:run`, then import the copy. `--check` shows now what will be taken over.",
                _ => "Upgrade a copy of the project, one major version after the other up to 14, each with its upgrade wizards, then import the copy. `--check` shows now what can be read.",
            }),
        ),
        _ => Some(Error::new(format!(
            "The project has TYPO3 {version}, which is newer than this version of TYPO3 Rust."
        ))
        .next("`typo3-rust self update` gets the latest version.")),
    }
}
