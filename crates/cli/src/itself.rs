//! `typo3-rust self update`: a new version of the installed tool.

use std::path::Path;
use std::process::Command;

use clap::Subcommand;
use serde_json::json;
use typo3_project::event::Event;
use typo3_project::project::compile;
use typo3_project::{Error, control, installed_source, projects};

use crate::ui::{self, Step};

#[derive(Subcommand)]
pub enum Itself {
    /// Get the latest version and build it
    Update,
}

fn git(source: &Path, arguments: &[&str]) -> Result<String, Error> {
    let output = Command::new("git")
        .arg("-C")
        .arg(source)
        .args(arguments)
        .output()
        .map_err(|error| Error::new(format!("git: {error}")).next("Install git."))?;
    if !output.status.success() {
        let message = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(Error::new(format!("git {}: {message}", arguments[0])));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

pub fn run(itself: Itself) -> Result<(), Error> {
    let Itself::Update = itself;
    let source = installed_source().filter(|source| source.join(".git").is_dir());
    let source = source.ok_or_else(|| {
        Error::new("This tool was not installed by install.sh.").next(
            "Update your checkout with git and build it with `cargo build --release -p typo3-cli`.",
        )
    })?;
    if !git(&source, &["status", "--porcelain"])?.is_empty() {
        return Err(
            Error::new(format!("There are changes in {}.", source.display()))
                .next("Save them elsewhere first, the update replaces the files."),
        );
    }
    let branch = git(&source, &["rev-parse", "--abbrev-ref", "HEAD"])?;
    let before = git(&source, &["rev-parse", "HEAD"])?;
    let remote = format!("refs/remotes/origin/{branch}");
    if git(&source, &["rev-parse", &remote]).ok().as_deref() != Some(&before) {
        return Err(
            Error::new(format!("{} has commits of its own.", source.display()))
                .next("Work in another checkout, this one belongs to the tool."),
        );
    }
    let step = Step::start("Looking for a new version");
    let refspec = format!("+refs/heads/{branch}:{remote}");
    git(
        &source,
        &["fetch", "--quiet", "--depth", "1", "origin", &refspec],
    )?;
    let after = git(&source, &["rev-parse", &remote])?;
    if after == before {
        step.done("This is the latest version");
        ui::result(json!({"isNew": false, "commit": before}), "");
        return Ok(());
    }
    step.done("There is a new version");
    git(&source, &["reset", "--quiet", "--hard", &after])?;
    let step = Step::start("Building it");
    let mut cargo = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    cargo
        .current_dir(&source)
        .args(["build", "--release", "--locked", "-p", "typo3-cli"]);
    let built = compile(&mut cargo, &|event| {
        if let Event::Compiling { name, done, total } = event {
            step.update(&format!("{} `{name}`", ui::bar(done, total)));
        }
    });
    if let Err(output) = built {
        // The old program reads the files of its own version
        git(&source, &["reset", "--quiet", "--hard", &before])?;
        git(&source, &["update-ref", &remote, &before])?;
        return Err(
            Error::new(format!("The new version cannot be built.\n{output}"))
                .next("The old one is still there. `typo3-rust doctor` checks Rust."),
        );
    }
    step.done("Built the new version");
    for entry in projects::list()? {
        if control::status(&entry.name)?.is_some() {
            ui::next(&format!(
                "`{0}` still runs with the old version. `typo3-rust restart {0}` changes that.",
                entry.name
            ));
        }
    }
    ui::result(
        json!({"isNew": true, "commit": after, "before": before}),
        "",
    );
    Ok(())
}
