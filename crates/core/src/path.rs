//! Path helpers of `GeneralUtility`, `PathUtility`, `ExtensionManagementUtility` and
//! `Resource\Security\FileNameValidator`.

use regex::Regex;

use crate::{Environment, PackageManager};

pub const DEFAULT_FILE_DENY_PATTERN: &str =
    r"\.(php[3-8]?|phpsh|phtml|pht|phar|shtml|cgi)(\..*)?$|\.pl$|^\.htaccess$";

/// `GeneralUtility::validPathStr()`: no "//", "\", leading "..", "/../" or control characters.
pub fn valid_path_str(path: &str) -> bool {
    !path.contains("//")
        && !path.contains('\\')
        && !path.starts_with("..")
        && !path.contains("/../")
        && !path.chars().any(|c| c.is_ascii_control())
}

/// `PathUtility::isAbsolutePath()` on a non-Windows system.
pub fn is_absolute_path(path: &str) -> bool {
    path.starts_with('/')
}

/// `GeneralUtility::isAllowedAbsPath()` without `lockRootPath`.
pub fn is_allowed_abs_path(environment: &Environment, path: &str) -> bool {
    let path = format!("{}/", path.trim_end_matches('/'));
    is_absolute_path(&path)
        && valid_path_str(&path)
        && path.starts_with(&format!("{}/", environment.project_path))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolveError {
    /// Not an "EXT:" or "PKG:" identifier (`CanNotResolveSystemResourceIdentifierException`).
    NotAPackagePath,
    /// `InvalidSystemResourceIdentifierException`.
    Invalid,
}

/// `ExtensionManagementUtility::resolvePackagePath()` for "EXT:key/path" and "PKG:name:path".
pub fn resolve_package_path(packages: &PackageManager, path: &str) -> Result<String, ResolveError> {
    let identifier = if path.starts_with("EXT:") {
        let key = packages.extract_package_key_from_package_path(path).ok_or(ResolveError::Invalid)?;
        format!("PKG:{key}:{}", &path[key.len() + 5..])
    } else if path.starts_with("PKG:") {
        path.to_string()
    } else {
        return Err(ResolveError::NotAPackagePath);
    };
    let parts: Vec<&str> = identifier.split(':').collect();
    let [_, key, relative_path] = parts[..] else {
        return Err(ResolveError::Invalid);
    };
    if relative_path.is_empty() || relative_path.starts_with('/') || !valid_path_str(relative_path) {
        return Err(ResolveError::Invalid);
    }
    let package = packages.get(key).ok_or(ResolveError::Invalid)?;
    Ok(format!("{}{relative_path}", package.path))
}

/// `GeneralUtility::getFileAbsFileName()`: an absolute path inside the project, or "".
pub fn get_file_abs_file_name(environment: &Environment, packages: &PackageManager, file_name: &str) -> String {
    if file_name.is_empty() {
        return String::new();
    }
    match resolve_package_path(packages, file_name) {
        Ok(path) => return path,
        Err(ResolveError::Invalid) => return String::new(),
        Err(ResolveError::NotAPackagePath) => {}
    }
    let checked = |path: String| if valid_path_str(&path) { path } else { String::new() };
    if is_absolute_path(file_name) {
        if is_allowed_abs_path(environment, file_name) {
            return checked(file_name.to_string());
        }
        return String::new();
    }
    checked(format!("{}/{file_name}", environment.public_path))
}

/// `FileNameValidator`.
#[derive(Debug, Clone)]
pub struct FileNameValidator {
    deny: Option<Regex>,
}

impl FileNameValidator {
    /// `deny_pattern` is `$GLOBALS['TYPO3_CONF_VARS']['BE']['fileDenyPattern']`.
    pub fn new(deny_pattern: &str) -> Self {
        let deny = (!deny_pattern.is_empty())
            .then(|| Regex::new(&format!("(?iu)(?:[[:cntrl:]]|{deny_pattern})")).expect("valid fileDenyPattern"));
        Self { deny }
    }

    pub fn is_valid(&self, file_name: &str) -> bool {
        match &self.deny {
            Some(deny) if !file_name.is_empty() => !deny.is_match(file_name),
            _ => !file_name.chars().any(|c| c.is_ascii_control()),
        }
    }
}

impl Default for FileNameValidator {
    fn default() -> Self {
        Self::new(DEFAULT_FILE_DENY_PATTERN)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Package;

    fn packages() -> PackageManager {
        PackageManager {
            active: vec![
                Package { key: "core".into(), composer_name: Some("typo3/cms-core".into()), path: "/p/core/".into() },
                Package { key: "core_ext".into(), composer_name: None, path: "/p/core_ext/".into() },
            ],
        }
    }

    #[test]
    fn resolves_extension_and_package_paths() {
        let packages = packages();
        assert_eq!(resolve_package_path(&packages, "EXT:core/a.txt"), Ok("/p/core/a.txt".into()));
        assert_eq!(resolve_package_path(&packages, "EXT:core_ext/a.txt"), Ok("/p/core_ext/a.txt".into()));
        assert_eq!(resolve_package_path(&packages, "PKG:typo3/cms-core:a.txt"), Ok("/p/core/a.txt".into()));
        assert_eq!(resolve_package_path(&packages, "EXT:core/../a"), Err(ResolveError::Invalid));
        assert_eq!(resolve_package_path(&packages, "EXT:core/"), Err(ResolveError::Invalid));
        assert_eq!(resolve_package_path(&packages, "EXT:nope/a"), Err(ResolveError::Invalid));
        assert_eq!(resolve_package_path(&packages, "EXT:core/a:b"), Err(ResolveError::Invalid));
        assert_eq!(resolve_package_path(&packages, "fileadmin/a"), Err(ResolveError::NotAPackagePath));
    }

    #[test]
    fn file_abs_file_name_stays_inside_the_project() {
        let environment = Environment { project_path: "/proj".into(), public_path: "/proj/public".into(), mounts: vec![] };
        let packages = packages();
        assert_eq!(get_file_abs_file_name(&environment, &packages, "a/b"), "/proj/public/a/b");
        assert_eq!(get_file_abs_file_name(&environment, &packages, "/proj/x"), "/proj/x");
        assert_eq!(get_file_abs_file_name(&environment, &packages, "/etc/passwd"), "");
        assert_eq!(get_file_abs_file_name(&environment, &packages, "../x"), "");
    }

    #[test]
    fn file_name_validator_denies_executables() {
        let validator = FileNameValidator::default();
        assert!(validator.is_valid("/a/setup.typoscript"));
        assert!(!validator.is_valid("/a/evil.php"));
        assert!(!validator.is_valid("/a/evil.PHP.txt"));
        assert!(!validator.is_valid(".htaccess"));
    }
}
