//! `CleanupFormUploadsService` and the command `form:cleanup:uploads`: the folders of old uploads.

use typo3_console::{Argument, Input, Opt, Output, Style, confirm};
use typo3_extbase::command::{Command, CommandContext};
use typo3_fluid_typo3::php::to_int;
use typo3_php::format::{RoundingMode, round};
use typo3_php::php::float_to_string;
use typo3_resource::{Error, Fal, FilterMode, Folder, class, factory};

/// `/^form_[a-f0-9]{40}$/`.
fn is_upload_folder(name: &str) -> bool {
    name.strip_prefix("form_").is_some_and(|hash| {
        let is_hexadecimal = |c: u8| matches!(c, b'0'..=b'9' | b'a'..=b'f');
        hash.len() == 40 && hash.bytes().all(is_hexadecimal)
    })
}

/// `getExpiredFolders()`: the upload folders in these folders that were not changed for `maximum_age`
/// seconds. Folders that cannot be read are left out.
pub fn expired_upload_folders(
    fal: &Fal,
    maximum_age: i64,
    parents: &[&str],
) -> Result<Vec<Folder>, Error> {
    let latest = (fal.clock)() - maximum_age;
    let mut expired = Vec::new();
    for parent in parents {
        let parent = match factory::get_folder_object_from_combined_identifier(fal, parent) {
            Err(error)
                if [
                    class::FOLDER_DOES_NOT_EXIST,
                    class::INSUFFICIENT_FOLDER_ACCESS_PERMISSIONS,
                    class::INVALID_ARGUMENT,
                ]
                .contains(&error.class().unwrap_or_default()) =>
            {
                continue;
            }
            parent => parent?,
        };
        let folders = parent.subfolders(fal, 0, 0, FilterMode::UseOwnAndStorageFilters, false)?;
        for folder in folders.into_values() {
            if is_upload_folder(folder.name()) && folder.modification_time(fal)? < latest {
                expired.push(folder);
            }
        }
    }
    Ok(expired)
}

const HELP: &str = "\
Removes old form upload folders (form_<hash>) that were created by file uploads in ext:form.

Since uploaded files are not moved when a form is submitted, the command cannot \n\
distinguish between folders from completed and abandoned submissions. It uses \n\
the folder modification time and a configurable retention period to decide \n\
which folders to remove.

You must specify at least one upload folder to scan. Each form element can configure \n\
a different saveToFileMount; pass all relevant folders as arguments.

Use --verbose for detailed output about each folder found.";

pub(crate) fn command() -> Command {
    let command = Command::new(
        "form:cleanup:uploads",
        "Removes old form file upload folders based on retention period.",
        clean_up,
    );
    let folders = "Combined folder identifier(s) to scan (e.g. \"1:/user_upload/\").";
    let period = "Minimum age in hours before a form upload folder is considered for removal.";
    command
        .help(HELP)
        .argument(Argument::required("upload-folder", folders).array())
        .option(Opt::required("retention-period", Some("r"), period).default("336"))
        .option(Opt::flag(
            "dry-run",
            None,
            "Only list expired folders without deleting them.",
        ))
        .option(Opt::flag(
            "force",
            Some("f"),
            "Skip the confirmation question. Automatically set when using --no-interaction.",
        ))
}

fn clean_up(
    context: &CommandContext,
    input: &mut Input,
    output: &Output,
) -> typo3_extbase::Result<i64> {
    let style = Style::new(output);
    let hours = to_int(&input.option("retention-period"));
    if hours < 1 {
        style.error("The retention period must be at least 1 hour.")?;
        return Ok(1);
    }
    let parents = input.argument_list("upload-folder");
    style.section(&format!(
        "Scanning folders: {} for form upload folders older than {hours} hour(s)",
        parents.join(", ")
    ))?;
    let files = context.extbase.services().files()?;
    let fal = files.fal();
    let parents: Vec<&str> = parents.iter().map(String::as_str).collect();
    let expired = expired_upload_folders(&fal, hours * 3600, &parents)?;
    if expired.is_empty() {
        style.success("No expired form upload folders found. Nothing to do.")?;
        return Ok(0);
    }
    let mut count = 0;
    for folder in &expired {
        let own = folder.file_count(&fal, false)?;
        count += own;
        if output.is_verbose() {
            let age = (fal.clock)() - folder.modification_time(&fal)?;
            let age = round(age as f64 / 3600.0, 1, RoundingMode::HalfUp);
            let name = folder.combined_identifier();
            style.writeln(&format!(
                "  [FOLDER] {name} (age: {} hours, files: {own})",
                float_to_string(age)
            ))?;
        }
    }
    let folders = expired.len();
    style.writeln(&format!(
        "Found <options=bold>{folders} folder(s)</> containing <options=bold>{count} file(s)</>."
    ))?;
    if input.has_flag("dry-run") {
        style.note("Dry-run mode: no folders were deleted.")?;
        return Ok(0);
    }
    let question = format!(
        "Are you sure you want to delete {folders} folder(s) with {count} file(s)? [default: no] "
    );
    if input.is_interactive && !input.has_flag("force") && !confirm(input, output, &question)? {
        style.note("Aborted by user.")?;
        return Ok(0);
    }
    let mut errors = Vec::new();
    for folder in &expired {
        match folder
            .delete(&fal, true)
            .map_err(typo3_extbase::Error::from)
        {
            Ok(_) => {}
            Err(typo3_extbase::Error::Exception(error))
                if !typo3_extbase::is_php_error(&error.class) =>
            {
                errors.push((folder.combined_identifier(), error.message));
            }
            Err(error) => return Err(error),
        }
    }
    let deleted = folders - errors.len();
    if deleted > 0 {
        style.success(&format!(
            "Successfully deleted {deleted} form upload folder(s)."
        ))?;
    }
    if errors.is_empty() {
        return Ok(0);
    }
    style.warning(&format!("Failed to delete {} folder(s).", errors.len()))?;
    if output.is_verbose() {
        for (folder, message) in errors {
            style.writeln(&format!("  [ERROR] {folder}: {message}"))?;
        }
    }
    Ok(1)
}
