//! `typo3-rust check`: requests every page of a project.

use std::io::Write;
use std::process::{Command, Stdio};

use typo3_server::pages::{COMMAND, Options, Report, check as check_instance};

use crate::event::Event;
use crate::project::{Binary, Project};
use crate::{Error, Notes};

/// The project does not have to run. One with Rust code of its own is built first, as only its
/// server has that code.
pub fn check(project: &Project, options: &Options, notes: Notes<'_>) -> Result<Report, Error> {
    project.check_exists()?;
    project.link_extensions()?;
    let config = project.config();
    if !project.has_code() {
        let progress = |count: usize| notes(&format!("{count} pages requested"));
        return check_instance(&config, options, &progress)
            .map_err(|error| Error::new(error.to_string()));
    }
    let binary = project.build(Binary::Site, false, &|event| {
        if let Event::Note { text } = event {
            notes(&text);
        }
    })?;
    let options = serde_json::to_string(options).map_err(|error| error.to_string())?;
    let mut server = Command::new(binary)
        .arg(COMMAND)
        .arg("--instance")
        .arg(&config.instance)
        .arg("--repository")
        .arg(&config.repository)
        .arg("--extensions")
        .arg(&config.extensions)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| error.to_string())?;
    if let Some(mut input) = server.stdin.take() {
        // One that ended before says why
        let _ = input.write_all(options.as_bytes());
    }
    let output = server
        .wait_with_output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        let text = String::from_utf8_lossy(&output.stderr);
        let line = text.lines().last().unwrap_or("The check failed.");
        return Err(Error::new(line));
    }
    Ok(serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?)
}
