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

/// `PathUtility::isAllowedAdditionalPath()` with the paths of `BE/lockRootPath`.
pub fn is_allowed_additional_path(path: &str, lock_root_paths: &[String]) -> bool {
    let path = format!("{}/", path.trim_end_matches('/'));
    is_absolute_path(&path)
        && valid_path_str(&path)
        && lock_root_paths.iter().map(|allowed| allowed.trim()).any(|allowed| {
            !allowed.is_empty()
                && path.starts_with(&format!("{}/", allowed.trim_end_matches('/')))
        })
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

/// `PathUtility::getCanonicalPath()` on a non-Windows system.
pub fn canonical_path(path: &str) -> String {
    let mut path = path.replace('\\', "/").trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B']).to_string();
    let mut protocol = String::new();
    if let Some(position) = path.find("://") {
        protocol = format!("{}://", &path[..position]);
        let rest = path[position + 3..].to_string();
        path = rest.split("://").next().unwrap_or_default().to_string();
    }
    let mut absolute_prefix = "";
    if path.starts_with('/') {
        path = path.trim_start_matches('/').to_string();
        absolute_prefix = "/";
    }
    let mut parts: Vec<&str> = path.split('/').collect();
    let at = |parts: &[&str], index: i64| -> Option<String> {
        usize::try_from(index).ok().and_then(|index| parts.get(index).map(|part| part.to_string()))
    };
    let mut count = parts.len() as i64;
    let mut index: i64 = 0;
    // A literal port: the index arithmetic of the upstream loop decides which parts survive.
    while index < count {
        if at(&parts, index).as_deref() == Some("") {
            parts.remove(index as usize);
            index -= 1;
            count -= 1;
        }
        if at(&parts, index).as_deref() == Some(".") {
            parts.remove(index as usize);
            index -= 1;
            count -= 1;
        }
        if at(&parts, index).as_deref() == Some("..") {
            if index >= 1 {
                parts.drain(index as usize - 1..=index as usize);
                index -= 2;
                count -= 2;
            } else if !absolute_prefix.is_empty() {
                parts.remove(index as usize);
                index -= 1;
                count -= 1;
            }
        }
        index += 1;
    }
    format!("{protocol}{absolute_prefix}{}", parts.join("/"))
}

/// `PathUtility::getCommonPrefix()`: the longest common directory of the paths, with a trailing
/// slash.
pub fn common_prefix(paths: &[&str]) -> Option<String> {
    let paths: Vec<String> = paths.iter().map(|path| path.replace('\\', "/")).collect();
    let common = match paths.len() {
        0 => None,
        1 => Some(paths[0].clone()),
        _ => {
            let mut common = None;
            let mut compare = String::new();
            for part in paths[0].split('/') {
                compare.push_str(part);
                compare.push('/');
                if paths[1..].iter().any(|path| !format!("{path}/").starts_with(&compare)) {
                    break;
                }
                common = Some(compare.clone());
            }
            common
        }
    };
    common.map(|path| format!("{}/", path.trim_end_matches('/')))
}

/// `PathUtility::stripPathSitePrefix()`.
pub fn strip_path_site_prefix(environment: &Environment, path: &str) -> String {
    path.get(environment.public_path.len() + 1..).unwrap_or_default().to_string()
}

/// `FileNameValidator`.
#[derive(Debug, Clone)]
pub struct FileNameValidator {
    deny: Option<Regex>,
    pattern: String,
}

impl FileNameValidator {
    /// `deny_pattern` is `$GLOBALS['TYPO3_CONF_VARS']['BE']['fileDenyPattern']`.
    pub fn new(deny_pattern: &str) -> Self {
        let deny = (!deny_pattern.is_empty())
            .then(|| Regex::new(&format!("(?iu)(?:[[:cntrl:]]|{deny_pattern})")).expect("valid fileDenyPattern"));
        Self { deny, pattern: deny_pattern.to_string() }
    }

    /// `customFileDenyPatternConfigured()`.
    pub fn custom_file_deny_pattern_configured(&self) -> bool {
        self.pattern != DEFAULT_FILE_DENY_PATTERN
    }

    /// `missingImportantPatterns()`: parts of the default pattern the configured one lacks.
    pub fn missing_important_patterns(&self) -> bool {
        let given: Vec<&str> = self.pattern.split('|').collect();
        DEFAULT_FILE_DENY_PATTERN.split('|').any(|part| !given.contains(&part))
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

    #[test]
    fn additional_paths_are_allowed_as_whole_folders() {
        let allowed = |path: &str, paths: &[&str]| {
            let paths: Vec<String> = paths.iter().map(ToString::to_string).collect();
            is_allowed_additional_path(path, &paths)
        };
        assert!(allowed("/srv/files/images", &["/other", " /srv/files/ "]));
        assert!(allowed("/srv/files", &["/srv/files"]));
        assert!(!allowed("/srv/files-of-others", &["/srv/files"]));
        assert!(!allowed("/srv/files/../secret", &["/srv/files"]));
        assert!(!allowed("srv/files", &["srv"]));
        assert!(!allowed("/srv/files", &["", " "]));
    }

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
        let environment = Environment { project_path: "/proj".into(), public_path: "/proj/public".into(), ..Default::default() };
        let packages = packages();
        assert_eq!(get_file_abs_file_name(&environment, &packages, "a/b"), "/proj/public/a/b");
        assert_eq!(get_file_abs_file_name(&environment, &packages, "/proj/x"), "/proj/x");
        assert_eq!(get_file_abs_file_name(&environment, &packages, "/etc/passwd"), "");
        assert_eq!(get_file_abs_file_name(&environment, &packages, "../x"), "");
    }

    #[test]
    fn canonical_paths_and_prefixes() {
        assert_eq!(canonical_path("/a//b/./c/../d"), "/a/b/d");
        assert_eq!(canonical_path("../a"), "../a");
        assert_eq!(canonical_path("/../a"), "/a");
        assert_eq!(common_prefix(&["/a/b/", "/a/b/c.png"]).as_deref(), Some("/a/b/"));
        assert_eq!(common_prefix(&["/a/b/", "/x"]).as_deref(), Some("/"));
        assert_eq!(common_prefix(&["a/b/", "x"]), None);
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
