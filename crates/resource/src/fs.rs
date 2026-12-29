//! File system access with the paths TYPO3 sees (mapped to real directories through
//! `Environment::mounts`), PHP's file functions and the file helpers of `GeneralUtility`
//! (`mkdir()`, `mkdir_deep()`, `rmdir()`, `fixPermissions()`, `tempnam()`).

use std::ffi::CString;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use typo3_core::Environment;

use crate::config::Configuration;
use crate::{Error, class};

#[derive(Clone, Copy)]
pub struct Fs<'a> {
    pub environment: &'a Environment,
    pub case_sensitive: bool,
}

/// An entry of a directory listing.
#[derive(Debug, Clone)]
pub struct Entry {
    pub name: String,
    pub is_file: bool,
    pub is_dir: bool,
}

impl<'a> Fs<'a> {
    pub fn real(&self, path: &str) -> PathBuf {
        self.environment.real_path(path)
    }

    /// Whether the components below the mount have exactly the given names, for a case
    /// sensitive view of a case insensitive volume.
    fn exact(&self, path: &str) -> bool {
        if !self.case_sensitive {
            return true;
        }
        let Some((prefix, directory)) = self
            .environment
            .mounts
            .iter()
            .filter(|(prefix, _)| path.starts_with(prefix.as_str()))
            .max_by_key(|(prefix, _)| prefix.len())
        else {
            return true;
        };
        let mut current = directory.clone();
        for component in path[prefix.len()..].split('/').filter(|c| !c.is_empty()) {
            if component == "." || component == ".." {
                current.push(component);
                continue;
            }
            let Ok(entries) = fs::read_dir(&current) else {
                return false;
            };
            if !entries
                .filter_map(Result::ok)
                .any(|entry| entry.file_name().as_bytes() == component.as_bytes())
            {
                return false;
            }
            current.push(component);
        }
        true
    }

    pub fn is_file(&self, path: &str) -> bool {
        self.real(path).is_file() && self.exact(path)
    }

    pub fn is_dir(&self, path: &str) -> bool {
        self.real(path).is_dir() && self.exact(path)
    }

    pub fn file_exists(&self, path: &str) -> bool {
        self.real(path).exists() && self.exact(path)
    }

    pub fn is_link(&self, path: &str) -> bool {
        fs::symlink_metadata(self.real(path)).is_ok_and(|m| m.file_type().is_symlink())
    }

    fn access(&self, path: &str, mode: libc::c_int) -> bool {
        let Ok(c_path) = CString::new(self.real(path).as_os_str().as_bytes()) else {
            return false;
        };
        self.exact(path) && unsafe { libc::access(c_path.as_ptr(), mode) } == 0
    }

    pub fn is_readable(&self, path: &str) -> bool {
        self.access(path, libc::R_OK)
    }

    pub fn is_writable(&self, path: &str) -> bool {
        self.access(path, libc::W_OK)
    }

    pub fn metadata(&self, path: &str) -> io::Result<fs::Metadata> {
        if !self.exact(path) {
            return Err(io::Error::from(io::ErrorKind::NotFound));
        }
        fs::metadata(self.real(path))
    }

    pub fn size(&self, path: &str) -> Option<i64> {
        self.metadata(path).ok().map(|m| m.len() as i64)
    }

    pub fn mtime(&self, path: &str) -> Option<i64> {
        let metadata = self.metadata(path).ok()?;
        let recorded = self.environment.mtimes.get(&self.real(path));
        Some(recorded.map_or_else(|| metadata.mtime(), |mtime| *mtime as i64))
    }

    pub fn ctime(&self, path: &str) -> Option<i64> {
        self.metadata(path).ok().map(|m| m.ctime())
    }

    pub fn atime(&self, path: &str) -> Option<i64> {
        self.metadata(path).ok().map(|m| m.atime())
    }

    /// `fileperms()`.
    pub fn perms(&self, path: &str) -> Option<u32> {
        self.metadata(path).ok().map(|m| m.mode())
    }

    pub fn read(&self, path: &str) -> io::Result<Vec<u8>> {
        if !self.exact(path) {
            return Err(io::Error::from(io::ErrorKind::NotFound));
        }
        fs::read(self.real(path))
    }

    /// `file_put_contents()`.
    pub fn write(&self, path: &str, contents: &[u8]) -> io::Result<usize> {
        fs::write(self.real(path), contents).map(|_| contents.len())
    }

    pub fn rename(&self, from: &str, to: &str) -> bool {
        self.file_exists(from) && fs::rename(self.real(from), self.real(to)).is_ok()
    }

    /// `copy()`: the target gets the mode of a new file.
    pub fn copy(&self, from: &str, to: &str) -> bool {
        if !self.is_file(from) {
            return false;
        }
        let Ok(contents) = fs::read(self.real(from)) else {
            return false;
        };
        fs::write(self.real(to), contents).is_ok()
    }

    pub fn unlink(&self, path: &str) -> bool {
        self.file_exists(path) && fs::remove_file(self.real(path)).is_ok()
    }

    /// `mkdir($path, $mode)` (not recursive); the umask applies.
    pub fn mkdir(&self, path: &str, mode: u32) -> bool {
        let real = self.real(path);
        if fs::create_dir(&real).is_err() {
            return false;
        }
        let umask = current_umask();
        let _ = fs::set_permissions(&real, fs::Permissions::from_mode(mode & !umask & 0o7777));
        true
    }

    /// `mkdir($path, $mode, true)`.
    pub fn mkdir_recursive(&self, path: &str, mode: u32) -> bool {
        let real = self.real(path);
        let mut missing = Vec::new();
        let mut current: &Path = &real;
        while !current.exists() {
            missing.push(current.to_path_buf());
            match current.parent() {
                Some(parent) => current = parent,
                None => break,
            }
        }
        let umask = current_umask();
        for directory in missing.iter().rev() {
            if fs::create_dir(directory).is_err() {
                return false;
            }
            let _ = fs::set_permissions(
                directory,
                fs::Permissions::from_mode(mode & !umask & 0o7777),
            );
        }
        true
    }

    /// `rmdir()` of an empty directory.
    pub fn rmdir_empty(&self, path: &str) -> bool {
        fs::remove_dir(self.real(path)).is_ok()
    }

    pub fn chmod(&self, path: &str, mode: u32) -> bool {
        fs::set_permissions(self.real(path), fs::Permissions::from_mode(mode)).is_ok()
    }

    /// `touch($path)` or `touch($path, $mtime)`; creates the file if missing.
    pub fn touch(&self, path: &str, mtime: Option<i64>) -> bool {
        let real = self.real(path);
        if !real.exists() && fs::write(&real, b"").is_err() {
            return false;
        }
        let Ok(c_path) = CString::new(real.as_os_str().as_bytes()) else {
            return false;
        };
        let times = match mtime {
            Some(mtime) => [
                libc::timespec {
                    tv_sec: mtime as libc::time_t,
                    tv_nsec: 0,
                },
                libc::timespec {
                    tv_sec: mtime as libc::time_t,
                    tv_nsec: 0,
                },
            ],
            None => [
                libc::timespec {
                    tv_sec: 0,
                    tv_nsec: libc::UTIME_NOW,
                },
                libc::timespec {
                    tv_sec: 0,
                    tv_nsec: libc::UTIME_NOW,
                },
            ],
        };
        unsafe { libc::utimensat(libc::AT_FDCWD, c_path.as_ptr(), times.as_ptr(), 0) == 0 }
    }

    /// The entries of a directory without "." and "..", in a stable order (by name).
    pub fn read_dir(&self, path: &str) -> Option<Vec<Entry>> {
        if !self.is_dir(path) {
            return None;
        }
        let entries = fs::read_dir(self.real(path)).ok()?;
        let mut list: Vec<Entry> = entries
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let name = entry.file_name().to_str()?.to_string();
                let metadata = fs::metadata(entry.path()).ok();
                Some(Entry {
                    name,
                    is_file: metadata.as_ref().is_some_and(fs::Metadata::is_file),
                    is_dir: metadata.as_ref().is_some_and(fs::Metadata::is_dir),
                })
            })
            .collect();
        list.sort_by(|a, b| a.name.as_bytes().cmp(b.name.as_bytes()));
        Some(list)
    }

    /// `GeneralUtility::mkdir()`.
    pub fn general_mkdir(&self, configuration: &Configuration, path: &str) -> bool {
        let mode = octal(&configuration.folder_create_mask);
        let result = self.mkdir(path, mode);
        if result {
            self.fix_permissions(configuration, path, false);
        }
        result
    }

    /// `GeneralUtility::mkdir_deep()`.
    pub fn mkdir_deep(&self, configuration: &Configuration, directory: &str) -> Result<(), Error> {
        let full_path = format!("{}/", directory.trim_end_matches('/'));
        if full_path != "/" && !self.is_dir(&full_path) {
            let first_created = self.create_directory_path(configuration, &full_path)?;
            if !first_created.is_empty() {
                self.fix_permissions(configuration, &first_created, true);
            }
        }
        Ok(())
    }

    fn create_directory_path(
        &self,
        configuration: &Configuration,
        full_path: &str,
    ) -> Result<String, Error> {
        let mut current = full_path.to_string();
        let mut first_created = String::new();
        let mask = octal(&configuration.folder_create_mask);
        if !self.is_dir(&current) {
            loop {
                first_created = current.clone();
                let separator = current.rfind('/').unwrap_or(0);
                current.truncate(separator);
                if self.is_dir(&current) || separator == 0 {
                    break;
                }
            }
            let result = self.mkdir_recursive(full_path, mask);
            if !result && !self.is_dir(full_path) {
                return Err(Error::exception(
                    class::RUNTIME,
                    1170251401,
                    format!("Could not create directory \"{full_path}\"!"),
                ));
            }
        }
        Ok(first_created)
    }

    /// `GeneralUtility::rmdir()`.
    pub fn general_rmdir(&self, path: &str, remove_non_empty: bool) -> bool {
        let path = path.strip_suffix('/').unwrap_or(path);
        if self.file_exists(path) {
            let mut ok = true;
            if !self.is_link(path) && self.is_dir(path) {
                if remove_non_empty && let Some(entries) = self.read_dir(path) {
                    for entry in entries {
                        if !self.general_rmdir(&format!("{path}/{}", entry.name), true) {
                            ok = false;
                        }
                    }
                }
                if ok {
                    ok = self.rmdir_empty(path);
                }
            } else {
                ok = fs::remove_file(self.real(path)).is_ok();
            }
            ok
        } else if self.is_link(path) {
            fs::remove_file(self.real(path)).is_ok()
        } else {
            false
        }
    }

    /// `GeneralUtility::fixPermissions()`.
    pub fn fix_permissions(
        &self,
        configuration: &Configuration,
        path: &str,
        recursive: bool,
    ) -> bool {
        let mut result = false;
        if !configuration.is_allowed_abs_path(self.environment, path) {
            return false;
        }
        let target = if self.is_file(path) {
            Some(&configuration.file_create_mask)
        } else if self.is_dir(path) {
            Some(&configuration.folder_create_mask)
        } else {
            None
        };
        if let Some(target) = target.filter(|target| !target.is_empty()) {
            result = self.chmod(path, octal(target));
        }
        if !configuration.create_group.is_empty() {
            result = false;
        }
        if recursive && self.is_dir(path) {
            for entry in self.read_dir(path).unwrap_or_default() {
                let child = format!("{path}/{}", entry.name);
                let child_result = if entry.is_file {
                    Some(self.fix_permissions(configuration, &child, false))
                } else if entry.is_dir {
                    Some(self.fix_permissions(configuration, &child, true))
                } else {
                    None
                };
                if child_result == Some(false) {
                    result = false;
                }
            }
        }
        result
    }

    /// `GeneralUtility::tempnam($prefix, $suffix)` in `var/transient/`.
    pub fn tempnam(
        &self,
        configuration: &Configuration,
        var_path: &str,
        prefix: &str,
        suffix: &str,
    ) -> Result<String, Error> {
        let directory = format!("{var_path}/transient/");
        if !self.is_dir(&directory) {
            self.mkdir_deep(configuration, &directory)?;
        }
        loop {
            let mut bytes = [0u8; 8];
            random_bytes(&mut bytes);
            let number = u64::from_le_bytes(bytes) & (i64::MAX as u64);
            let name = if suffix.is_empty() {
                let alphabet = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
                let random: String = bytes
                    .iter()
                    .take(6)
                    .map(|b| alphabet[*b as usize % alphabet.len()] as char)
                    .collect();
                format!("{directory}{prefix}{random}")
            } else {
                format!("{directory}{prefix}{}{suffix}", number.max(1))
            };
            if !self.file_exists(&name) {
                self.touch(&name, None);
                if suffix.is_empty() {
                    self.chmod(&name, 0o600);
                }
                return Ok(name);
            }
        }
    }
}

/// `octdec()` of a permission mask string padded to four digits.
pub fn octal(mask: &str) -> u32 {
    let digits: String = mask.chars().filter(|c| ('0'..='7').contains(c)).collect();
    u32::from_str_radix(if digits.is_empty() { "0" } else { &digits }, 8).unwrap_or(0)
}

fn current_umask() -> u32 {
    unsafe {
        let mask = libc::umask(0o022);
        libc::umask(mask);
        u32::from(mask)
    }
}

fn random_bytes(bytes: &mut [u8]) {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    for chunk in bytes.chunks_mut(8) {
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u64(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos() as u64),
        );
        let value = hasher.finish().to_le_bytes();
        chunk.copy_from_slice(&value[..chunk.len()]);
    }
}
