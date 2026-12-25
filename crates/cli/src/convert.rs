//! `typo3-rust convert`: translates the PHP configuration of an extension to YAML. The translation
//! is PHP code (`crates/configuration/converter`), as it needs the classes and constants of the
//! extension. It runs in a container without network that can write nothing.

use std::io::{ErrorKind, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path};
use std::process::{Command, Stdio};

use serde_json::Value as Json;
use typo3_configuration::listeners::{self, Listener};
use typo3_configuration::uncalled::registrations_of;
use typo3_configuration::{Value, from_json};

use typo3_project::files::{canonical, failed};
use typo3_project::project::{PROJECT_FILE, extension_paths};

const IMAGE: &str = "php:8.3-cli";

/// Writes a YAML file next to each PHP file of the configuration. `project` may have a
/// `typo3-rust.json` with the extensions this one needs.
pub fn run(directory: &Path, project: &Path, repository: &Path, force: bool) -> Result<(), String> {
    let directory = canonical(directory)?;
    if !directory.join("composer.json").is_file() {
        return Err(format!(
            "{} is no extension, it has no composer.json",
            directory.display()
        ));
    }
    let mut extensions = vec![directory.clone()];
    if project.join(PROJECT_FILE).is_file() {
        for path in extension_paths(project)? {
            let path = canonical(&project.join(path))?;
            if path != directory {
                extensions.push(path);
            }
        }
    }
    let result = translate(&extensions, repository)?;
    let files = result["files"]
        .as_array()
        .ok_or("The converter returned no files")?;
    // Everything is checked before the first file is written
    for file in files {
        let path = text(&file["path"]);
        let is_inside = Path::new(path)
            .components()
            .all(|part| matches!(part, Component::Normal(_)));
        if !is_inside || !path.ends_with(".yaml") {
            return Err(format!("The converter returned an invalid path: {path}"));
        }
        if !typo3_configuration::yaml_has_value(text(&file["yaml"]), &file["value"]) {
            return Err(format!("{path}: the YAML file would have another value"));
        }
    }
    let mut unfinished = 0;
    for file in files {
        let path = text(&file["path"]);
        if !write(&directory.join(path), text(&file["yaml"]), force)? {
            println!("{path}: exists, not changed");
            continue;
        }
        println!("{path}: written");
        for entry in list(&file["unfinished"]) {
            unfinished += 1;
            println!(
                "  {}.php:{}: {}",
                path.trim_end_matches(".yaml"),
                entry["line"],
                text(&entry["reason"])
            );
            for line in text(&entry["source"]).lines() {
                println!("    {line}");
            }
        }
    }
    report(&result, unfinished);
    report_uncalled(&directory, files);
    report_listeners(&directory, list(&result["listeners"]));
    Ok(())
}

fn report_listeners(directory: &Path, found: &[Json]) {
    let extension = extension_key(directory);
    let mut listeners: Vec<Listener> = found
        .iter()
        .map(|listener| Listener {
            extension: extension.clone(),
            event: text(&listener["event"]).to_string(),
            class: text(&listener["class"]).to_string(),
            method: text(&listener["method"]).to_string(),
            before: text(&listener["before"]).to_string(),
            after: text(&listener["after"]).to_string(),
        })
        .collect();
    if listeners.is_empty() {
        return;
    }
    listeners::sort(&mut listeners);
    println!("\nEvent listeners, which no Rust code calls until they are written in Rust:");
    for listener in listeners {
        println!("- {listener}");
    }
}

/// What the extension registers in vain.
fn report_uncalled(directory: &Path, files: &[Json]) {
    let named = |is_named: &dyn Fn(&str) -> bool| -> Vec<Value> {
        files
            .iter()
            .filter(|file| is_named(text(&file["path"])))
            .map(|file| from_json(&file["value"]))
            .collect()
    };
    let localconf = named(&|path| path == "ext_localconf.yaml");
    let middlewares = named(&|path| path == "Configuration/RequestMiddlewares.yaml");
    let overrides = named(&|path| path.starts_with("Configuration/TCA/Overrides/"));
    let registrations = registrations_of(
        &extension_key(directory),
        localconf.first(),
        middlewares.first(),
        &overrides,
    );
    if registrations.is_empty() {
        return;
    }
    println!(
        "\nRegistered, but no Rust code calls it. Statements without a counterpart are not checked:"
    );
    for registration in registrations {
        println!("- {registration}");
    }
}

/// The key in the composer.json, else the name of the directory.
fn extension_key(directory: &Path) -> String {
    let composer = std::fs::read(directory.join("composer.json")).unwrap_or_default();
    let composer: Json = serde_json::from_slice(&composer).unwrap_or_default();
    match composer["extra"]["typo3/cms"]["extension-key"].as_str() {
        Some(key) => key.to_string(),
        None => directory
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
    }
}

fn report(result: &Json, unfinished: usize) {
    let print = |title: &str, name: &str| {
        let messages = list(&result[name]);
        if !messages.is_empty() {
            println!("\n{title}");
        }
        for message in messages {
            println!("- {}", text(message));
        }
    };
    print(
        "Outdated TCA, migrated in the files written now:",
        "migrations",
    );
    if result["hasOverrides"] == true {
        println!(
            "\nConfiguration/TCA/Overrides is not migrated, and TYPO3 Rust does not report outdated TCA there.\n\
             Only columns with their type were checked, not single options, palettes and types."
        );
        print("Outdated, to be changed by hand:", "overrideMigrations");
    }
    print("Not translated:", "notes");
    if unfinished > 0 {
        println!(
            "\n{unfinished} statements have no counterpart in YAML. They are marked with $unfinished, and the files \
             cannot be loaded until you have replaced these entries."
        );
    }
}

/// Runs the converter for the first extension; the others only provide classes.
fn translate(extensions: &[std::path::PathBuf], repository: &Path) -> Result<Json, String> {
    if !repository.join("vendor/autoload.php").is_file() {
        return Err(format!(
            "The PHP packages are missing. Run this once in {}:\n  Build/Scripts/runTests.sh -b docker -s composer -- install",
            repository.display()
        ));
    }
    let is_unsafe = |path: &&Path| path.to_string_lossy().contains(',');
    if let Some(path) = extensions
        .iter()
        .map(|path| path.as_path())
        .chain([repository])
        .find(is_unsafe)
    {
        return Err(format!(
            "{}: Docker cannot use a directory with a comma in its name",
            path.display()
        ));
    }
    let owner = extensions[0].metadata().map_err(failed(&extensions[0]))?;
    let mut docker = Command::new(std::env::var_os("DOCKER").unwrap_or_else(|| "docker".into()));
    docker
        .args(["run", "--rm", "--network", "none", "--read-only"])
        .args(["--cap-drop", "ALL", "--security-opt", "no-new-privileges"])
        .args(["--user", &format!("{}:{}", owner.uid(), owner.gid())]);
    let mut mount = |from: &Path, to: &str| {
        let source = from.display();
        docker.arg("--mount");
        docker.arg(format!("type=bind,source={source},target={to},readonly"));
    };
    for path in ["vendor", "typo3/sysext", "crates/configuration/converter"] {
        mount(&repository.join(path), &format!("/app/{path}"));
    }
    let targets: Vec<String> = (0..extensions.len())
        .map(|index| format!("/extensions/{index}"))
        .collect();
    for (extension, target) in extensions.iter().zip(&targets) {
        mount(extension, target);
    }
    let output = docker
        .args([
            IMAGE,
            "php",
            "/app/crates/configuration/converter/convert.php",
        ])
        .args(&targets)
        .stderr(Stdio::inherit())
        .output()
        .map_err(|error| format!("docker: {error}"))?;
    if !output.status.success() {
        return Err(format!("The converter failed ({})", output.status));
    }
    serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("The converter returned no JSON: {error}"))
}

/// Writes a file, false if there is one that must not be replaced.
fn write(path: &Path, content: &str, force: bool) -> Result<bool, String> {
    if let Some(directory) = path.parent() {
        std::fs::create_dir_all(directory).map_err(failed(directory))?;
    }
    if force && path.symlink_metadata().is_ok() {
        std::fs::remove_file(path).map_err(failed(path))?;
    }
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path);
    match file {
        Ok(mut file) => file
            .write_all(content.as_bytes())
            .map(|()| true)
            .map_err(failed(path)),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => Ok(false),
        Err(error) => Err(failed(path)(error)),
    }
}

fn text(json: &Json) -> &str {
    json.as_str().unwrap_or_default()
}

fn list(json: &Json) -> &[Json] {
    json.as_array().map_or(&[], Vec::as_slice)
}
