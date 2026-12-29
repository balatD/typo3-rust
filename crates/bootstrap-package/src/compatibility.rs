//! Whether the code fits to the extension of a project.

use std::fmt::Write;
use std::path::Path;

use sha2::{Digest, Sha256};

pub const COMPOSER_NAME: &str = "bk2k/bootstrap-package";
const MAJOR: &str = "16.";

/// The versions the code was compared with, and the hash of their PHP files.
const VERSIONS: [(&str, &str); 1] = [(
    "16.0.1",
    "19b2cc740dad61b8e7c6039e34cf9000841d330094a0af84cf747da8b40b5e7a",
)];

/// The directories in `Classes/` the code stands for.
const DIRECTORIES: [&str; 8] = [
    "DataProcessing",
    "ExpressionLanguage",
    "Hooks",
    "Icons",
    "Parser",
    "Service",
    "Utility",
    "ViewHelpers",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Support {
    /// As it was compared.
    Compared,
    /// Active, but something may be different.
    Similar(String),
    /// Not active.
    None(String),
}

/// `directory` is that of the extension.
pub fn support(version: &str, directory: &Path) -> Support {
    let version = version.trim_start_matches('v');
    let known = VERSIONS.iter().map(|(version, _)| *version);
    let known = known.collect::<Vec<_>>().join(", ");
    if !version.starts_with(MAJOR) {
        return Support::None(format!(
            "its Rust code is for version {known}, this is {version}: the PHP code of the extension has no counterpart"
        ));
    }
    let Some((_, hash)) = VERSIONS.iter().find(|(known, _)| *known == version) else {
        return Support::Similar(format!(
            "its Rust code was compared with version {known}, this is {version}: compare the pages with the original"
        ));
    };
    match hash_of(directory) == *hash {
        true => Support::Compared,
        false => Support::Similar(format!(
            "its PHP code is not that of version {version}: changes in it have no effect, because Rust code runs in its place"
        )),
    }
}

/// The part of Bootstrap that an import with TYPO3 Rust 0.2.0 left out, for the warning.
pub fn missing_files(directory: &Path) -> Option<String> {
    let scss = directory.join("Resources/Public/Contrib/bootstrap5/scss");
    (scss.is_dir() && !scss.join("vendor/_rfs.scss").is_file()).then(|| {
        format!(
            "the directory {}/vendor is missing, so that its SCSS cannot be compiled. {VENDOR}",
            scss.display()
        )
    })
}

pub const VENDOR: &str = "An import with TYPO3 Rust 0.2.0 left out directories named vendor: import the project again, or copy the directory from the original";

/// The hash of the names and contents of the PHP files.
fn hash_of(directory: &Path) -> String {
    let classes = directory.join("Classes");
    let mut files = Vec::new();
    for name in DIRECTORIES {
        collect(&classes.join(name), name, &mut files);
    }
    files.sort();
    let mut hash = Sha256::new();
    for (name, content) in files {
        hash.update(format!("{name}\0{}\0", content.len()));
        hash.update(content);
    }
    let mut text = String::new();
    for byte in hash.finalize() {
        let _ = write!(text, "{byte:02x}");
    }
    text
}

fn collect(directory: &Path, name: &str, files: &mut Vec<(String, Vec<u8>)>) {
    for entry in std::fs::read_dir(directory).into_iter().flatten().flatten() {
        let name = format!("{name}/{}", entry.file_name().to_string_lossy());
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => collect(&entry.path(), &name, files),
            _ if name.ends_with(".php") => {
                files.push((name, std::fs::read(entry.path()).unwrap_or_default()));
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn other_versions_and_changed_files_are_named() {
        let nowhere = Path::new("/nonexistent");
        for (version, expected) in [("15.0.5", false), ("17.0.0", false), ("1.6.0", false)] {
            let is_active = !matches!(support(version, nowhere), Support::None(_));
            assert_eq!(is_active, expected, "{version}");
        }
        let similar = |version| match support(version, nowhere) {
            Support::Similar(why) => why,
            other => panic!("{version}: {other:?}"),
        };
        assert!(similar("16.1.0").contains("16.0.1, this is 16.1.0"));
        // Without the files of the original
        assert!(similar("v16.0.1").contains("its PHP code is not that of version 16.0.1"));
    }

    #[test]
    fn the_hash_depends_on_names_and_contents() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("Classes/ViewHelpers/Data/A.php");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let mut hashes = Vec::new();
        for content in ["<?php", "<?php //"] {
            std::fs::write(&file, content).unwrap();
            hashes.push(hash_of(directory.path()));
        }
        std::fs::rename(&file, file.with_file_name("B.php")).unwrap();
        hashes.push(hash_of(directory.path()));
        // What the code does not stand for
        std::fs::create_dir_all(directory.path().join("Classes/Updates")).unwrap();
        std::fs::write(directory.path().join("Classes/Updates/C.php"), "<?php").unwrap();
        std::fs::write(file.with_file_name("notes.txt"), "").unwrap();
        assert_eq!(hash_of(directory.path()), hashes[2]);
        hashes.sort();
        hashes.dedup();
        assert_eq!(hashes.len(), 3);
    }
}
