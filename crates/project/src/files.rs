//! Files and directories, with their path in every error.

use std::path::{Path, PathBuf};

use crate::Notes;

pub fn canonical(path: &Path) -> Result<PathBuf, String> {
    path.canonicalize().map_err(failed(path))
}

pub fn failed(path: &Path) -> impl Fn(std::io::Error) -> String {
    move |error| format!("{}: {error}", path.display())
}

/// Copies a directory without the entries `skip` names by their path below it. Symbolic links are
/// followed as long as they stay below `from`, so that nothing else ends up in a copy.
pub fn copy_directory(
    from: &Path,
    to: &Path,
    skip: &dyn Fn(&Path) -> bool,
    notes: Notes<'_>,
) -> Result<(), String> {
    fn copy(
        root: &Path,
        relative: &Path,
        to: &Path,
        skip: &dyn Fn(&Path) -> bool,
        notes: Notes<'_>,
    ) -> Result<(), String> {
        let from = root.join(relative);
        std::fs::create_dir_all(to).map_err(failed(to))?;
        for entry in std::fs::read_dir(&from).map_err(failed(&from))? {
            let name = entry.map_err(failed(&from))?.file_name();
            let relative = relative.join(&name);
            if skip(&relative) {
                continue;
            }
            let source = root.join(&relative);
            if !source
                .canonicalize()
                .is_ok_and(|path| path.starts_with(root))
            {
                notes(&format!(
                    "{}: link to another directory, left out",
                    source.display()
                ));
                continue;
            }
            let target = to.join(&name);
            if source.is_dir() {
                copy(root, &relative, &target, skip, notes)?;
            } else {
                std::fs::copy(&source, &target).map_err(failed(&source))?;
            }
        }
        Ok(())
    }
    copy(&canonical(from)?, Path::new(""), to, skip, notes)
}
