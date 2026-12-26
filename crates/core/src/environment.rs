//! `TYPO3\CMS\Core\Core\Environment`, plus file system access through mounts.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::UNIX_EPOCH;

/// Paths as TYPO3 reports them. File access goes through `mounts`, which map path
/// prefixes to real directories, so paths of another instance can be reproduced exactly.
#[derive(Debug, Clone, Default)]
pub struct Environment {
    pub project_path: String,
    pub public_path: String,
    /// Path prefix ending with "/" → real directory. The longest matching prefix wins.
    pub mounts: Vec<(String, PathBuf)>,
    /// Modification times by real path that stand for those of the file system. The replay of
    /// a recording names the times its files had, so that no test has to change a file.
    pub mtimes: Arc<HashMap<PathBuf, u64>>,
}

impl Environment {
    pub fn real_path(&self, path: &str) -> PathBuf {
        self.mounts
            .iter()
            .filter(|(prefix, _)| path.starts_with(prefix.as_str()) || path == prefix.trim_end_matches('/'))
            .max_by_key(|(prefix, _)| prefix.len())
            .map(|(prefix, directory)| directory.join(path.get(prefix.len()..).unwrap_or("")))
            .unwrap_or_else(|| PathBuf::from(path))
    }

    /// `filemtime()`.
    pub fn mtime(&self, path: &str) -> Option<u64> {
        let path = self.real_path(path);
        if let Some(mtime) = self.mtimes.get(&path) {
            return Some(*mtime);
        }
        let modified = fs::metadata(path).ok()?.modified().ok()?;
        Some(modified.duration_since(UNIX_EPOCH).ok()?.as_secs())
    }

    pub fn is_file(&self, path: &str) -> bool {
        self.real_path(path).is_file()
    }

    pub fn is_dir(&self, path: &str) -> bool {
        self.real_path(path).is_dir()
    }

    pub fn file_exists(&self, path: &str) -> bool {
        self.real_path(path).exists()
    }

    /// `file_get_contents()`; invalid UTF-8 is replaced.
    pub fn read(&self, path: &str) -> Option<String> {
        fs::read(self.real_path(path)).ok().map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
    }

    /// `scandir()`: all entries including "." and "..", sorted bytewise.
    pub fn scandir(&self, path: &str) -> Vec<String> {
        let Ok(entries) = fs::read_dir(self.real_path(path)) else {
            return Vec::new();
        };
        let mut names: Vec<String> = entries
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .chain([".".to_string(), "..".to_string()])
            .collect();
        names.sort();
        names
    }
}
