//! `typo3-rust command`: the console commands of the extensions of a project.

use std::process::Command;

use typo3_project::Error;
use typo3_project::event::Event;
use typo3_project::project::Binary;
use typo3_server::command;

use crate::command::Context;

/// Runs a command of the project, or lists all without a name. Returns its exit code.
pub fn run(context: &Context, arguments: &[String]) -> Result<u8, Error> {
    let project = context.project(None)?;
    project.check_exists()?;
    project.link_extensions()?;
    let config = project.config();
    if !project.has_code() {
        return Ok(command::run(&config, arguments));
    }
    // The commands of the extensions are only in the server of the project
    let binary = project.build(Binary::Site, false, &|event| {
        if let Event::Note { text } = event {
            crate::ui::note(&text);
        }
    })?;
    let status = Command::new(binary)
        .arg(command::COMMAND)
        .arg("--instance")
        .arg(&config.instance)
        .arg("--repository")
        .arg(&config.repository)
        .arg("--extensions")
        .arg(&config.extensions)
        .args(arguments)
        .status()
        .map_err(|error| Error::new(error.to_string()))?;
    let code = status.code().and_then(|code| u8::try_from(code).ok());
    Ok(code.unwrap_or(1))
}
