//! `typo3-rust make`: adds files to a project.

use std::path::{Path, PathBuf};

use clap::Subcommand;
use serde_json::json;
use typo3_project::Error;

use crate::command::Context;
use crate::{new_extension, ui};

#[derive(Subcommand)]
pub enum Make {
    /// Create an extension with a plugin and add it to the project
    Extension {
        /// The new directory; its name becomes the extension key
        directory: PathBuf,
    },
}

pub fn run(make: Make, context: &Context) -> Result<(), Error> {
    match make {
        Make::Extension { directory } => {
            let project = context.root().unwrap_or_else(|| Path::new(".").into());
            new_extension::create(&directory, &project, &context.repository()?)?;
            ui::done(&format!(
                "Created `{}` and listed it in typo3-rust.json",
                directory.display()
            ));
            ui::next("`typo3-rust dev` starts the project.");
            ui::result(json!({"directory": directory}), "");
            Ok(())
        }
    }
}
