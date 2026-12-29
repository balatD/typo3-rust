//! `typo3-rust self update`: a new version of the installed tool.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use clap::Subcommand;
use serde_json::json;
use typo3_project::event::Event;
use typo3_project::project::compile;
use typo3_project::{Error, control, home, installed_source, projects, repository};

use crate::ui::{self, Step};

#[derive(Subcommand)]
pub enum Itself {
    /// Get the latest version: the newest release, or the source where the tool was built
    Update {
        /// Go back to the version before the last update
        #[arg(long)]
        previous: bool,
    },
}

/// The status of install.sh when there is no release for this system.
const NO_RELEASE: i32 = 3;
const PREVIOUS: &str = "--previous";
const ORIGIN: &str = "https://github.com/balatD/typo3-rust.git";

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
    let Itself::Update { previous } = itself;
    let files = repository(None)?;
    let versions = home()?.join("versions").canonicalize().ok();
    if versions.is_some_and(|versions| files.starts_with(versions)) {
        let options = [if previous { PREVIOUS } else { "--no-build" }];
        return match install(&files, &options)? {
            true => Ok(()),
            false => Err(Error::new("There is no release for this system.")
                .next("`install.sh --from-source` builds the tool.")),
        };
    }
    if previous {
        return Err(
            Error::new("This tool was built from source and has no previous version.")
                .next("Only installed releases keep one."),
        );
    }
    let source = installed_source().filter(|source| source.join(".git").is_dir());
    let source = source.ok_or_else(|| {
        Error::new("This tool was not installed by install.sh.").next(
            "Update your checkout with git and build it with `cargo build --release -p typo3-cli`.",
        )
    })?;
    if may_use_release(&source)? && install(&source, &["--no-build"])? {
        return Ok(());
    }
    build(&source)
}

/// Whether nobody chose to build the source. Before there were releases every installation did.
fn may_use_release(source: &Path) -> Result<bool, Error> {
    let chosen = std::fs::read_to_string(home()?.join("installed-from")).unwrap_or_default();
    Ok(chosen.trim() != "source"
        && git(source, &["config", "remote.origin.url"])
            .ok()
            .as_deref()
            == Some(ORIGIN)
        && git(source, &["rev-parse", "--abbrev-ref", "HEAD"])? == "main")
}

/// The version `current` leads to.
fn installed_version() -> Result<Option<PathBuf>, Error> {
    let version = std::fs::read_link(home()?.join("current")).ok();
    Ok(version.and_then(|link| Some(link.file_name()?.into())))
}

/// Runs the script that is part of the installation, false if there is no release for this system.
/// It has every check of a download, so that there is only one place for them.
fn install(files: &Path, options: &[&str]) -> Result<bool, Error> {
    let before = installed_version()?;
    let failed = |error: std::io::Error| Error::new(format!("install.sh: {error}"));
    let mut script = Command::new("sh")
        .arg(files.join("install.sh"))
        .args(options)
        // Standard output is for the result
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(failed)?;
    for line in script
        .stdout
        .take()
        .into_iter()
        .flat_map(|out| BufReader::new(out).lines())
    {
        if let Some(text) = line.map_err(failed)?.trim().strip_prefix("· ") {
            ui::note(text);
        }
    }
    let output = script.wait_with_output().map_err(failed)?;
    if output.status.code() == Some(NO_RELEASE) {
        return Ok(false);
    }
    if !output.status.success() {
        let text = String::from_utf8_lossy(&output.stderr).into_owned();
        let part = |mark: &str| {
            let mut lines = text.lines().map(str::trim);
            lines
                .find_map(|line| line.strip_prefix(mark))
                .map(str::to_string)
        };
        let error = Error::new(part("✖ ").unwrap_or_else(|| text.trim().to_string()));
        return Err(match part("→ ") {
            Some(next) => error.next(next),
            None => error,
        });
    }
    let after = installed_version()?;
    let is_new = after != before;
    if is_new {
        remind_running()?;
        ui::done(&format!(
            "Installed {}",
            after.as_deref().unwrap_or(Path::new("")).display()
        ));
    } else if options.contains(&PREVIOUS) {
        ui::done("Back to the tool that was built from source");
    } else {
        ui::done("This is the latest version");
    }
    ui::result(
        json!({"isNew": is_new, "version": after, "before": before}),
        "",
    );
    Ok(true)
}

/// Servers in the background go on with the program and the files they started with.
fn remind_running() -> Result<(), Error> {
    for entry in projects::list()? {
        if control::status(&entry.name)?.is_some() {
            ui::next(&format!(
                "`{0}` still runs with the old version. `typo3-rust restart {0}` changes that.",
                entry.name
            ));
        }
    }
    Ok(())
}

fn build(source: &Path) -> Result<(), Error> {
    if !git(source, &["status", "--porcelain"])?.is_empty() {
        return Err(
            Error::new(format!("There are changes in {}.", source.display()))
                .next("Save them elsewhere first, the update replaces the files."),
        );
    }
    let branch = git(source, &["rev-parse", "--abbrev-ref", "HEAD"])?;
    let before = git(source, &["rev-parse", "HEAD"])?;
    let remote = format!("refs/remotes/origin/{branch}");
    if git(source, &["rev-parse", &remote]).ok().as_deref() != Some(&before) {
        return Err(
            Error::new(format!("{} has commits of its own.", source.display()))
                .next("Work in another checkout, this one belongs to the tool."),
        );
    }
    let step = Step::start("Looking for a new version");
    let refspec = format!("+refs/heads/{branch}:{remote}");
    git(
        source,
        &["fetch", "--quiet", "--depth", "1", "origin", &refspec],
    )?;
    let after = git(source, &["rev-parse", &remote])?;
    if after == before {
        step.done("This is the latest version");
        ui::result(json!({"isNew": false, "commit": before}), "");
        return Ok(());
    }
    step.done("There is a new version");
    git(source, &["reset", "--quiet", "--hard", &after])?;
    let step = Step::start("Building it");
    let mut cargo = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    cargo
        .current_dir(source)
        .args(["build", "--release", "--locked", "-p", "typo3-cli"]);
    let built = compile(&mut cargo, &|event| {
        if let Event::Compiling { name, done, total } = event {
            step.update(&format!("{} `{name}`", ui::bar(done, total)));
        }
    });
    if let Err(output) = built {
        // The old program reads the files of its own version
        git(source, &["reset", "--quiet", "--hard", &before])?;
        git(source, &["update-ref", &remote, &before])?;
        return Err(
            Error::new(format!("The new version cannot be built.\n{output}"))
                .next("The old one is still there. `typo3-rust doctor` checks Rust."),
        );
    }
    step.done("Built the new version");
    remind_running()?;
    ui::result(
        json!({"isNew": true, "commit": after, "before": before}),
        "",
    );
    Ok(())
}
