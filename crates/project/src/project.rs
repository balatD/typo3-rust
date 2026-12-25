//! A project: the extensions listed in `typo3-rust.json`, an instance and the crate generated
//! for both.

use std::ffi::OsStr;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use md5::{Digest, Md5};
use serde_json::Value as Json;

use typo3_server::Config;
use typo3_server::environment::{EXTENSIONS_FILE, extension_keys};

use crate::event::Event;
use crate::files::{canonical, failed};
use crate::{Error, Notes};

pub const PROJECT_FILE: &str = "typo3-rust.json";

/// An extension outside of the checkout.
#[derive(Clone)]
pub struct Package {
    pub key: String,
    pub directory: PathBuf,
    /// The name of its Rust crate, if it has one.
    pub crate_name: Option<String>,
}

#[derive(Clone)]
pub struct Project {
    pub directory: PathBuf,
    pub instance: PathBuf,
    pub repository: PathBuf,
    /// The generated crate.
    pub build: PathBuf,
    pub packages: Vec<Package>,
}

/// The binaries of the generated crate.
#[derive(Clone, Copy, PartialEq)]
pub enum Binary {
    Site,
    Dev,
}

impl Project {
    /// The project of a directory with its instance, `instance/` unless another one is given.
    pub fn load(
        directory: &Path,
        instance: Option<&Path>,
        repository: PathBuf,
    ) -> Result<Self, String> {
        let directory = canonical(directory)?;
        let packages = extension_paths(&directory)?
            .iter()
            .map(|path| Package::load(&directory.join(path)))
            .collect::<Result<_, _>>()?;
        Ok(Self {
            instance: instance.map_or(Ok(directory.join("instance")), canonical)?,
            build: directory.join("build"),
            directory,
            repository,
            packages,
        })
    }

    /// The project of a directory `root()` found: one with a project file, or an instance alone.
    pub fn open(root: &Path, repository: PathBuf) -> Result<Self, String> {
        match root.join(PROJECT_FILE).is_file() {
            true => Self::load(root, None, repository),
            false => Self::of_instance(root, repository),
        }
    }

    /// An instance without extensions outside of the checkout.
    pub fn of_instance(instance: &Path, repository: PathBuf) -> Result<Self, String> {
        let instance = canonical(instance)?;
        Ok(Self {
            directory: instance.clone(),
            build: repository.join("var/build").join(hash(&instance)),
            instance,
            repository,
            packages: Vec::new(),
        })
    }

    /// The directory with a link to each extension.
    pub fn extensions(&self) -> PathBuf {
        self.build.join("extensions")
    }

    /// The instance for the server.
    pub fn config(&self) -> Config {
        Config {
            instance: self.instance.clone(),
            repository: self.repository.clone(),
            extensions: self.extensions(),
            register: |_| {},
        }
    }

    pub fn has_instance(&self) -> bool {
        is_instance(&self.instance)
    }

    pub fn check_exists(&self) -> Result<(), Error> {
        if self.has_instance() {
            return Ok(());
        }
        let message = format!("There is no instance in {}.", self.instance.display());
        Err(Error::new(message).next("`typo3-rust update` creates it."))
    }

    /// An error if there is no instance or it does not have the extensions, a message if its
    /// database is out of date.
    pub fn check(&self) -> Result<Option<String>, Error> {
        self.check_exists()?;
        self.link_extensions()?;
        let known = match extension_keys(&self.instance).map_err(|error| error.to_string())? {
            Some(keys) => keys,
            None => {
                let path = self.instance.join("instance.json");
                let environment: Json = serde_json::from_str(&read(&path)?)
                    .map_err(|error| format!("{}: {error}", path.display()))?;
                let packages = environment["packages"].as_array().into_iter().flatten();
                packages
                    .filter_map(|package| Some(package["key"].as_str()?.to_string()))
                    .collect()
            }
        };
        if let Some(package) = self
            .packages
            .iter()
            .find(|package| !known.contains(&package.key))
        {
            let message = format!("The instance does not know the extension {}.", package.key);
            return Err(Error::new(message).next("`typo3-rust update` adds it."));
        }
        Ok(crate::update::check(self)?)
    }

    fn name(&self) -> String {
        format!("typo3-site-{}", &hash(&self.build)[..8])
    }

    /// Writes the directory with a link to each extension.
    pub fn link_extensions(&self) -> Result<(), String> {
        let links = self.extensions();
        std::fs::create_dir_all(&links).map_err(failed(&links))?;
        let target = |name: &OsStr| {
            let mut packages = self.packages.iter();
            packages.find(|package| name == package.key.as_str())
        };
        for entry in std::fs::read_dir(&links).map_err(failed(&links))? {
            let link = entry.map_err(failed(&links))?;
            let current = std::fs::read_link(link.path()).ok();
            if current.as_ref() != target(&link.file_name()).map(|package| &package.directory) {
                std::fs::remove_file(link.path()).map_err(failed(&link.path()))?;
            }
        }
        for package in &self.packages {
            let link = links.join(&package.key);
            if !link.exists() {
                std::os::unix::fs::symlink(&package.directory, &link).map_err(failed(&link))?;
            }
        }
        Ok(())
    }

    /// Writes the generated crate; files that are up to date keep their modification time.
    pub fn generate(&self) -> Result<(), String> {
        self.link_extensions()?;
        let source = self.build.join("src");
        std::fs::create_dir_all(&source).map_err(failed(&source))?;
        let lock = self.build.join("Cargo.lock");
        if !lock.exists() {
            let source = self.repository.join("Cargo.lock");
            std::fs::copy(&source, &lock).map_err(failed(&source))?;
        }
        write(&self.build.join("Cargo.toml"), &self.manifest()?)?;
        for (file, library) in [("main.rs", "typo3_server"), ("dev.rs", "typo3_dev_server")] {
            write(&self.build.join("src").join(file), &self.source(library))?;
        }
        Ok(())
    }

    pub fn crates(&self) -> impl Iterator<Item = (&Package, &str)> {
        self.packages
            .iter()
            .filter_map(|package| Some((package, package.crate_name.as_deref()?)))
    }

    fn manifest(&self) -> Result<String, String> {
        let name = self.name();
        let crates = |name: &str| {
            let path = self.repository.join("crates").join(name);
            Json::from(path.to_string_lossy()).to_string()
        };
        let members: Vec<String> = self
            .crates()
            .map(|(package, _)| format!("\"extensions/{}\"", package.key))
            .collect();
        let dependencies: String = self
            .crates()
            .map(|(package, name)| {
                format!("{name} = {{ path = \"extensions/{}\" }}\n", package.key)
            })
            .collect();
        // Cargo warns about shared dependencies nobody uses
        let manifests = self
            .crates()
            .map(|(package, _)| read(&package.directory.join("Cargo.toml")))
            .collect::<Result<String, _>>()?;
        let mut names: Vec<String> = std::fs::read_dir(self.repository.join("crates"))
            .map_err(failed(&self.repository))?
            .filter_map(|entry| Some(entry.ok()?.file_name().to_string_lossy().into_owned()))
            .filter(|name| {
                let is_used = |line: &str| {
                    line.trim_start()
                        .strip_prefix(&format!("typo3-{name}"))
                        .is_some_and(|rest| rest.starts_with([' ', '=', '.']))
                };
                ["server", "dev-server"].contains(&name.as_str()) || manifests.lines().any(is_used)
            })
            .collect();
        names.sort();
        let shared: String = names
            .iter()
            .map(|name| format!("typo3-{name} = {{ path = {} }}\n", crates(name)))
            .collect();
        let workspace = read(&self.repository.join("Cargo.toml"))?;
        let profiles = workspace
            .find("[profile")
            .map_or("", |start| &workspace[start..]);
        Ok(format!(
            r#"# Written by typo3-rust, changes are lost.
[workspace]
resolver = "3"
members = [{members}]

# For `typo3-extbase.workspace = true` in the extensions
[workspace.dependencies]
{shared}
[package]
name = "{name}"
version = "0.0.0"
edition = "2024"
publish = false

[features]
dev = ["dep:typo3-dev-server"]

[[bin]]
name = "{name}"
path = "src/main.rs"

[[bin]]
name = "{name}-dev"
path = "src/dev.rs"
required-features = ["dev"]

[dependencies]
typo3-server.workspace = true
typo3-dev-server = {{ workspace = true, optional = true }}
{dependencies}
{profiles}"#,
            members = members.join(", "),
        ))
    }

    fn source(&self, library: &str) -> String {
        let calls: String = self
            .crates()
            .map(|(_, name)| format!("    {}::register(registration);\n", name.replace('-', "_")))
            .collect();
        format!(
            "// Written by typo3-rust, changes are lost.\n\
             #[allow(unused_variables)]\n\
             fn register(registration: &mut typo3_server::Registration) {{\n{calls}}}\n\n\
             fn main() -> std::process::ExitCode {{\n    \
             {library}::run(std::env::args().skip(1), register)\n}}\n"
        )
    }

    pub fn cargo(&self, command: &str) -> Command {
        let target = std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from);
        let mut cargo = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
        cargo
            .arg(command)
            .arg("--manifest-path")
            .arg(self.build.join("Cargo.toml"))
            .arg("--target-dir")
            .arg(target.unwrap_or_else(|| self.repository.join("target")))
            // What .cargo/config.toml of the checkout sets
            .env("PCRE2_SYS_STATIC", "1");
        cargo
    }

    /// Whether an extension has Rust code. Without any the server of the tool is enough.
    pub fn has_code(&self) -> bool {
        self.crates().next().is_some()
    }

    /// Generates the crate and builds one of its binaries. An error of the compiler is its output.
    pub fn build(
        &self,
        binary: Binary,
        release: bool,
        progress: &dyn Fn(Event),
    ) -> Result<PathBuf, String> {
        self.generate()?;
        let mut cargo = self.cargo("build");
        let mut name = self.name();
        if binary == Binary::Dev {
            name += "-dev";
            cargo.args(["--features", "dev"]);
        }
        if release {
            cargo.arg("--release");
        }
        cargo.args(["--bin", &name]);
        compile(&mut cargo, progress)?;
        let target = cargo
            .get_args()
            .skip_while(|argument| *argument != "--target-dir")
            .nth(1)
            .map(PathBuf::from)
            .unwrap_or_default();
        canonical(
            &target
                .join(if release { "release" } else { "debug" })
                .join(name),
        )
    }

    /// Runs the tests of the extensions on copies of the instance: the requests of
    /// `tests/requests.yaml`, then the Rust code.
    pub fn test(&self, notes: Notes<'_>) -> Result<(), String> {
        self.link_extensions()?;
        let requests = crate::requests::run(self, notes)?;
        if self.crates().next().is_none() {
            return requests.map(|_| ()).ok_or_else(|| {
                "No extension of the project has Rust code or tests/requests.yaml.".into()
            });
        }
        self.generate()?;
        let mut cargo = self.cargo("test");
        for (_, name) in self.crates() {
            cargo.args(["-p", name]);
        }
        run(cargo
            .env("TYPO3_RUST_INSTANCE", &self.instance)
            .env("TYPO3_RUST_REPOSITORY", &self.repository)
            .env("TYPO3_RUST_EXTENSIONS", self.extensions()))
    }
}

/// The next directory above that is a project, or an instance alone.
pub fn root(directory: &Path) -> Option<PathBuf> {
    let directory = directory.canonicalize().ok()?;
    let is_root = |path: &&Path| path.join(PROJECT_FILE).is_file();
    let mut above = directory.ancestors();
    let root = above.clone().find(is_root);
    let root = root.or_else(|| above.find(|path| is_instance(path)));
    root.map(Path::to_path_buf)
}

/// Whether a directory has the files of an instance.
pub fn is_instance(directory: &Path) -> bool {
    [EXTENSIONS_FILE, "instance.json"]
        .iter()
        .any(|file| directory.join(file).is_file())
        || crate::snapshots::is_interrupted(directory)
}

impl Package {
    pub fn load(directory: &Path) -> Result<Self, String> {
        let directory = canonical(directory)?;
        let path = directory.join("composer.json");
        let composer: Json = serde_json::from_str(&read(&path)?)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        let key = composer["extra"]["typo3/cms"]["extension-key"]
            .as_str()
            .filter(|key| is_extension_key(key))
            .ok_or_else(|| {
                format!(
                    "{}: no valid extension key in extra.typo3/cms.extension-key",
                    path.display()
                )
            })?;
        let manifest = directory.join("Cargo.toml");
        let crate_name = if manifest.is_file() {
            let name = read(&manifest)?.lines().find_map(|line| {
                let value = line.strip_prefix("name")?.trim_start().strip_prefix('=')?;
                Some(value.trim().trim_matches('"').to_string())
            });
            Some(name.ok_or_else(|| format!("{}: no crate name", manifest.display()))?)
        } else {
            None
        };
        Ok(Self {
            key: key.to_string(),
            directory,
            crate_name,
        })
    }
}

pub fn is_extension_key(key: &str) -> bool {
    key.starts_with(|c: char| c.is_ascii_lowercase())
        && key
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// The `extensions` of the project file.
pub fn extension_paths(directory: &Path) -> Result<Vec<String>, String> {
    let path = directory.join(PROJECT_FILE);
    let project: Json = serde_json::from_str(&read(&path)?)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    project["extensions"]
        .as_array()
        .and_then(|list| {
            list.iter()
                .map(|path| path.as_str().map(str::to_string))
                .collect()
        })
        .ok_or_else(|| {
            format!(
                "{}: \"extensions\" must be a list of directories",
                path.display()
            )
        })
}

/// Runs Cargo and reports what it compiles. The rest of its output is the error, or a note if it
/// succeeds.
pub fn compile(cargo: &mut Command, progress: &dyn Fn(Event)) -> Result<(), String> {
    let program = cargo.get_program().to_string_lossy().into_owned();
    let failed = |error: std::io::Error| match error.kind() {
        std::io::ErrorKind::NotFound => format!(
            "{program} is missing. The Rust code of the extensions needs Rust, see https://rustup.rs"
        ),
        _ => format!("{program}: {error}"),
    };
    let mut process = cargo
        .env("CARGO_TERM_COLOR", "never")
        .env("CARGO_TERM_PROGRESS_WHEN", "always")
        .env("CARGO_TERM_PROGRESS_WIDTH", "100")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(failed)?;
    let mut output = String::new();
    let mut part = Vec::new();
    let bytes = process
        .stderr
        .take()
        .map(|stderr| BufReader::new(stderr).bytes());
    for byte in bytes
        .into_iter()
        .flatten()
        .map_while(Result::ok)
        .chain(*b"\n")
    {
        // The bar of the progress ends with a carriage return
        if byte != b'\n' && byte != b'\r' {
            part.push(byte);
            continue;
        }
        let line = String::from_utf8_lossy(&std::mem::take(&mut part)).into_owned();
        let line = line.replace("\x1b[K", "");
        if let Some(event) = compiling(&line) {
            progress(event);
        } else if byte == b'\n' && !is_cargo_status(&line) {
            output += line.trim_end();
            output.push('\n');
        }
    }
    let status = process.wait().map_err(failed)?;
    let output = output.trim().to_string();
    match status.success() {
        true if output.is_empty() => Ok(()),
        true => {
            progress(Event::Note { text: output });
            Ok(())
        }
        false if output.is_empty() => Err(format!("{program} failed ({status})")),
        false => Err(output),
    }
}

/// The progress in a line such as "    Building [====>   ] 12/340: typo3-frontend, typo3-page".
fn compiling(line: &str) -> Option<Event> {
    let (_, rest) = line
        .trim_start()
        .strip_prefix("Building [")?
        .split_once("] ")?;
    let (numbers, names) = rest.split_once(':').unwrap_or((rest, ""));
    let (done, total) = numbers.split_once('/')?;
    Some(Event::Compiling {
        name: names.split(',').next().unwrap_or_default().trim().into(),
        done: done.trim().parse().ok()?,
        total: total.trim().parse().ok()?,
    })
}

/// Cargo aligns what it does at the right of twelve columns.
fn is_cargo_status(line: &str) -> bool {
    let verb = line.get(..12).unwrap_or_default().trim_start();
    line.starts_with(' ')
        && line.as_bytes().get(12) == Some(&b' ')
        && verb.starts_with(|c: char| c.is_ascii_uppercase())
        && verb.bytes().all(|byte| byte.is_ascii_alphabetic())
}

pub fn run(command: &mut Command) -> Result<(), String> {
    let program = command.get_program().to_string_lossy().into_owned();
    let status = command
        .status()
        .map_err(|error| format!("{program}: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{program} failed ({status})"))
    }
}

pub fn read(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(failed(path))
}

fn write(path: &Path, content: &str) -> Result<(), String> {
    if std::fs::read_to_string(path).is_ok_and(|current| current == content) {
        return Ok(());
    }
    std::fs::write(path, content).map_err(failed(path))
}

pub fn hash(path: &Path) -> String {
    Md5::digest(path.as_os_str().as_encoded_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_of_cargo() {
        let event = compiling("    Building [====>     ] 12/340: typo3-page, typo3-html(build)");
        let expected = Event::Compiling {
            name: "typo3-page".into(),
            done: 12,
            total: 340,
        };
        assert_eq!(event, Some(expected));
        assert_eq!(compiling("   Compiling typo3-page v0.1.0"), None);
        for (line, is_status) in [
            ("   Compiling typo3-page v0.1.0 (/a)", true),
            ("    Finished `dev` profile in 1s", true),
            ("error[E0425]: cannot find value", false),
            ("  --> src/lib.rs:12:1", false),
            ("12 |     Something", false),
            ("", false),
        ] {
            assert_eq!(is_cargo_status(line), is_status, "{line}");
        }
    }
}
