//! `typo3-rust convert`: translates the PHP configuration of an extension to YAML.

use std::path::Path;

use typo3_configuration::listeners;
use typo3_configuration::yaml_has_value;
use typo3_project::convert::{Conversion, convert, write_file};
use typo3_project::files::canonical;
use typo3_project::project::{PROJECT_FILE, extension_paths};
use typo3_server::environment::to_json;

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
    let mut others = Vec::new();
    if project.join(PROJECT_FILE).is_file() {
        for path in extension_paths(project)? {
            let path = canonical(&project.join(path))?;
            if path != directory {
                others.push(path);
            }
        }
    }
    let conversion = convert(&directory, &others, repository, true)?;
    // Everything is checked before the first file is written
    for file in &conversion.files {
        if !yaml_has_value(&file.yaml(), &to_json(&file.value)) {
            return Err(format!(
                "{}.yaml: the YAML file would have another value",
                file.name
            ));
        }
    }
    let mut unfinished = 0;
    for file in &conversion.files {
        let path = format!("{}.yaml", file.name);
        if !write_file(&directory.join(&path), &file.yaml(), force)? {
            println!("{path}: exists, not changed");
            continue;
        }
        println!("{path}: written");
        for entry in &file.unfinished {
            unfinished += 1;
            println!("  {}.php:{}: {}", file.name, entry.line, entry.message());
            for line in entry.source.lines() {
                println!("    {line}");
            }
        }
    }
    report(&conversion, unfinished);
    report_uncalled(&conversion);
    report_listeners(&conversion);
    Ok(())
}

fn print(title: &str, entries: impl IntoIterator<Item = String>) {
    let entries: Vec<String> = entries.into_iter().collect();
    if entries.is_empty() {
        return;
    }
    println!("\n{title}");
    for entry in entries {
        println!("- {entry}");
    }
}

fn report(conversion: &Conversion, unfinished: usize) {
    print(
        "Outdated TCA, migrated in the files written now:",
        conversion.migrations.iter().cloned(),
    );
    print(
        "Outdated TCA, to be changed by hand. Only columns with their type were checked in Overrides:",
        conversion
            .outdated
            .iter()
            .map(|(file, message)| format!("{file}.yaml: {message}")),
    );
    print("Not translated:", conversion.notes.iter().cloned());
    print(
        "Not looked at completely:",
        conversion.code.notes.iter().cloned(),
    );
    if let Some(error) = &conversion.container_error {
        println!("\nThe converter in PHP could not help with the rest: {error}");
    }
    if unfinished > 0 {
        println!(
            "\n{unfinished} statements have no counterpart in YAML. They are marked with $unfinished, and the files \
             cannot be loaded until you have replaced these entries."
        );
    }
}

/// What the extension registers in vain.
fn report_uncalled(conversion: &Conversion) {
    print(
        "Registered, but no Rust code calls it. Statements without a counterpart are not checked:",
        conversion
            .registrations()
            .iter()
            .map(|registration| registration.to_string()),
    );
}

fn report_listeners(conversion: &Conversion) {
    let mut listeners = conversion.code.listeners.clone();
    listeners::sort(&mut listeners);
    print(
        "Event listeners, which no Rust code calls until they are written in Rust:",
        listeners.iter().map(|listener| listener.to_string()),
    );
}
