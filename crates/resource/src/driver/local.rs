//! `Driver\LocalDriver` with `AbstractHierarchicalFilesystemDriver` and `AbstractDriver`.

use std::cell::{Cell, RefCell};

use md5::Md5;
use sha1::{Digest, Sha1};
use typo3_core::path::{canonical_path, strip_path_site_prefix, valid_path_str};
use typo3_php::standard::{basename, dirname, pathinfo, strnatcasecmp};
use typo3_php::{Array, Value};

use super::{Capabilities, Driver};
use crate::filter::{FilterResult, NameFilter};
use crate::values::{get, string, truthy_at};
use crate::{Error, Fal, class, folder_role};

const UNSAFE_CHARACTERS: &[(u32, u32)] = &[
    (0x00, 0x2C),
    (0x2F, 0x2F),
    (0x3A, 0x3F),
    (0x5B, 0x60),
    (0x7B, 0xBF),
];

/// An entry of `retrieveFileAndFoldersInPath()`.
#[derive(Debug, Clone)]
pub(crate) struct DirectoryEntry {
    pub identifier: String,
    pub name: String,
    pub is_dir: bool,
}

pub struct LocalDriver {
    configuration: Array,
    capabilities: RefCell<Capabilities>,
    storage_uid: Cell<Option<i64>>,
    absolute_base_path: RefCell<String>,
    base_uri: RefCell<Option<String>>,
}

pub(crate) fn sha1_hex(data: &[u8]) -> String {
    hex(&Sha1::digest(data))
}

pub(crate) fn md5_hex(data: &[u8]) -> String {
    hex(&Md5::digest(data))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn invalid_path(path: &str) -> Error {
    Error::exception(
        class::INVALID_PATH,
        1320286857,
        format!("File {path} is not valid (\"..\" and \"//\" is not allowed in path)."),
    )
}

impl LocalDriver {
    pub fn new(configuration: Array) -> Self {
        Self {
            configuration,
            capabilities: RefCell::new(Capabilities::new(
                Capabilities::BROWSABLE
                    | Capabilities::PUBLIC
                    | Capabilities::WRITABLE
                    | Capabilities::HIERARCHICAL_IDENTIFIERS,
            )),
            storage_uid: Cell::new(None),
            absolute_base_path: RefCell::new("/".into()),
            base_uri: RefCell::new(None),
        }
    }

    pub fn configuration(&self) -> &Array {
        &self.configuration
    }

    pub fn base_uri(&self) -> Option<String> {
        self.base_uri.borrow().clone()
    }

    /// `canonicalizeAndCheckFilePath()`.
    pub fn canonicalize_and_check_file_path(&self, path: &str) -> Result<String, Error> {
        let path = canonical_path(path);
        if !valid_path_str(&path) {
            return Err(invalid_path(&path));
        }
        Ok(path)
    }

    /// `canonicalizeAndCheckFileIdentifier()`.
    pub fn canonicalize_and_check_file_identifier(
        &self,
        identifier: &str,
    ) -> Result<String, Error> {
        if identifier.is_empty() {
            return Ok(String::new());
        }
        let identifier = self.canonicalize_and_check_file_path(identifier)?;
        let identifier = format!("/{}", identifier.trim_start_matches('/'));
        if !self.is_case_sensitive_file_system() {
            return Ok(String::from_utf8_lossy(&typo3_php::string::mb_strtolower(
                identifier.as_bytes(),
            ))
            .into_owned());
        }
        Ok(identifier)
    }

    /// `canonicalizeAndCheckFolderIdentifier()`.
    pub fn canonicalize_and_check_folder_identifier(
        &self,
        identifier: &str,
    ) -> Result<String, Error> {
        if identifier == "/" {
            return Ok("/".into());
        }
        Ok(format!(
            "{}/",
            self.canonicalize_and_check_file_identifier(identifier)?
                .trim_end_matches('/')
        ))
    }

    /// `calculateBasePath()`.
    pub fn calculate_base_path(&self, fal: &Fal, configuration: &Array) -> Result<String, Error> {
        let base_path = get(configuration, "basePath");
        if base_path.is_none_or(|value| !value.to_bool()) {
            return Err(Error::exception(
                class::INVALID_CONFIGURATION,
                1346510477,
                "Configuration must contain base path.",
            ));
        }
        let base_path = string(base_path.unwrap_or(&Value::Null));
        let absolute = if truthy_at(configuration, "pathType")
            && get(configuration, "pathType").map(string).as_deref() == Some("relative")
        {
            format!("{}/{base_path}", fal.public_path())
        } else {
            base_path
        };
        let absolute = self.canonicalize_and_check_file_path(&absolute)?;
        let absolute = format!("{}/", absolute.trim_end_matches('/'));
        if !typo3_core::path::is_allowed_abs_path(fal.environment, &absolute) {
            return Err(Error::exception(
                class::INVALID_CONFIGURATION,
                1704807715,
                format!(
                    "Base path \"{absolute}\" is not within the allowed project root path or allowed lockRootPath."
                ),
            ));
        }
        if !fal.fs().is_dir(&absolute) {
            return Err(Error::exception(
                class::INVALID_CONFIGURATION,
                1299233097,
                format!("Base path \"{absolute}\" does not exist or is no directory."),
            ));
        }
        Ok(absolute)
    }

    /// `determineBaseUrl()`.
    pub fn determine_base_url(&self, fal: &Fal) {
        if !self.has_capability(Capabilities::PUBLIC) {
            return;
        }
        let configured = get(&self.configuration, "baseUri").filter(|value| value.to_bool());
        if let Some(base_uri) = configured {
            *self.base_uri.borrow_mut() =
                Some(format!("{}/", string(base_uri).trim_end_matches('/')));
            return;
        }
        let absolute = self.absolute_base_path.borrow().clone();
        if absolute.starts_with(fal.public_path()) {
            let mut base_uri = strip_path_site_prefix(fal.environment, &absolute)
                .trim_end_matches('/')
                .to_string();
            if !base_uri.is_empty() {
                base_uri = format!("{}/", rawurlencode_parts(&base_uri));
            }
            *self.base_uri.borrow_mut() = Some(base_uri);
        }
    }

    /// `getAbsoluteBasePath()`.
    pub fn absolute_base_path_value(&self) -> String {
        self.absolute_base_path.borrow().clone()
    }

    /// `getAbsolutePath()`.
    pub fn absolute_path(&self, identifier: &str) -> Result<String, Error> {
        let relative = self.canonicalize_and_check_file_identifier(identifier)?;
        Ok(format!(
            "{}{}",
            self.absolute_base_path.borrow(),
            relative.trim_start_matches('/')
        ))
    }

    /// `getSpecificFileInformation()`.
    pub fn specific_file_information(
        &self,
        fal: &Fal,
        path: &str,
        container: &str,
        property: &str,
    ) -> Result<Value, Error> {
        let fs = fal.fs();
        let stat_failed = |function: &str| {
            Error::exception(
                class::RUNTIME,
                0,
                format!("SplFileInfo::{function}(): stat failed for {path}"),
            )
        };
        Ok(match property {
            "size" => Value::Int(fs.size(path).ok_or_else(|| stat_failed("getSize"))?),
            "atime" => Value::Int(fs.atime(path).ok_or_else(|| stat_failed("getATime"))?),
            "mtime" => Value::Int(fs.mtime(path).ok_or_else(|| stat_failed("getMTime"))?),
            "ctime" => Value::Int(fs.ctime(path).ok_or_else(|| stat_failed("getCTime"))?),
            "name" => Value::from(basename(path)),
            "extension" => Value::from(pathinfo(path).extension.unwrap_or_default()),
            "mimetype" => {
                Value::from(crate::mime::file_info_mime_type(fal, path, "")?.unwrap_or_default())
            }
            "identifier" => Value::from(self.canonicalize_and_check_file_identifier(&format!(
                "{container}{}",
                basename(path)
            ))?),
            "storage" => self.storage_uid.get().map_or(Value::Null, Value::Int),
            "identifier_hash" => {
                let identifier = self.canonicalize_and_check_file_identifier(&format!(
                    "{container}{}",
                    basename(path)
                ))?;
                Value::from(self.hash_identifier(&identifier)?)
            }
            "folder_hash" => {
                let identifier = self.canonicalize_and_check_file_identifier(&format!(
                    "{container}{}",
                    basename(path)
                ))?;
                let parent = self.parent_folder_identifier_of_identifier(&identifier)?;
                Value::from(self.hash_identifier(&parent)?)
            }
            _ => {
                return Err(Error::exception(
                    class::INVALID_ARGUMENT,
                    1476047422,
                    format!("The information \"{property}\" is not available."),
                ));
            }
        })
    }

    /// `extractFileInformation()`.
    fn extract_file_information(
        &self,
        fal: &Fal,
        path: &str,
        container: &str,
        properties: &[&str],
    ) -> Result<Array, Error> {
        let all = [
            "size",
            "atime",
            "mtime",
            "ctime",
            "mimetype",
            "name",
            "extension",
            "identifier",
            "identifier_hash",
            "storage",
            "folder_hash",
        ];
        let properties = if properties.is_empty() {
            &all[..]
        } else {
            properties
        };
        let mut information = Array::new();
        for property in properties {
            information.insert(
                *property,
                self.specific_file_information(fal, path, container, property)?,
            );
        }
        Ok(information)
    }

    /// `retrieveFileAndFoldersInPath()`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn retrieve_file_and_folders_in_path(
        &self,
        fal: &Fal,
        path: &str,
        recursive: bool,
        include_files: bool,
        include_dirs: bool,
        sort: &str,
        sort_rev: bool,
    ) -> Result<Vec<DirectoryEntry>, Error> {
        let base_length = self.absolute_base_path.borrow().len();
        let mut entries = Vec::new();
        let fs = fal.fs();
        fn walk(
            fs: &crate::fs::Fs<'_>,
            directory: &str,
            recursive: bool,
            include_files: bool,
            include_dirs: bool,
            base_length: usize,
            entries: &mut Vec<DirectoryEntry>,
        ) {
            let directory = if directory.len() > 1 {
                directory.strip_suffix('/').unwrap_or(directory)
            } else {
                directory
            };
            for entry in fs.read_dir(directory).unwrap_or_default() {
                let pathname = format!("{directory}/{}", entry.name);
                let is_file = entry.is_file;
                let is_dir = !is_file && entry.is_dir;
                let skip = (!is_file && !is_dir)
                    || (is_file && !include_files)
                    || (is_dir && !include_dirs)
                    || entry.name.is_empty()
                    || !fs.is_readable(&pathname);
                if !skip {
                    let mut identifier =
                        format!("/{}", pathname.get(base_length..).unwrap_or_default());
                    let name = basename(&identifier).to_string();
                    if is_dir {
                        identifier.push('/');
                    }
                    entries.push(DirectoryEntry {
                        identifier,
                        name,
                        is_dir,
                    });
                }
                if recursive && is_dir && fs.is_readable(&pathname) {
                    walk(
                        fs,
                        &pathname,
                        recursive,
                        include_files,
                        include_dirs,
                        base_length,
                        entries,
                    );
                }
            }
        }
        walk(
            &fs,
            path,
            recursive,
            include_files,
            include_dirs,
            base_length,
            &mut entries,
        );
        // Later entries with the same identifier replace earlier ones in PHP's keyed array.
        let mut unique: Vec<DirectoryEntry> = Vec::with_capacity(entries.len());
        for entry in entries {
            match unique
                .iter_mut()
                .find(|existing| existing.identifier == entry.identifier)
            {
                Some(existing) => *existing = entry,
                None => unique.push(entry),
            }
        }
        self.sort_directory_entries(fal, unique, sort, sort_rev)
    }

    /// `sortDirectoryEntries()`.
    fn sort_directory_entries(
        &self,
        fal: &Fal,
        entries: Vec<DirectoryEntry>,
        sort: &str,
        sort_rev: bool,
    ) -> Result<Vec<DirectoryEntry>, Error> {
        if entries.len() < 2 {
            return Ok(entries);
        }
        let mut keyed: Vec<(String, DirectoryEntry)> = Vec::with_capacity(entries.len());
        for entry in entries {
            let directory = format!("{}/", pathinfo(&entry.name).dirname.unwrap_or_default());
            let full_path = format!("{}{}", self.absolute_base_path.borrow(), entry.identifier);
            let key = match sort {
                "size" => {
                    let mut key = "0".to_string();
                    if !entry.is_dir {
                        key = string(
                            &self.specific_file_information(fal, &full_path, &directory, "size")?,
                        );
                    }
                    key + "s"
                }
                "rw" => {
                    let (read, write) = self.permissions(fal, &entry.identifier)?;
                    format!(
                        "{}{}",
                        if read { "R" } else { "" },
                        if write { "W" } else { "" }
                    )
                }
                "fileext" => pathinfo(&entry.name).extension.unwrap_or_default(),
                "tstamp" => {
                    string(&self.specific_file_information(fal, &full_path, &directory, "mtime")?)
                        + "t"
                }
                "crdate" => {
                    string(&self.specific_file_information(fal, &full_path, &directory, "ctime")?)
                        + "c"
                }
                _ => entry.name.clone(),
            };
            let mut index = 0;
            while keyed
                .iter()
                .any(|(existing, _)| *existing == format!("{key}{index}"))
            {
                index += 1;
            }
            keyed.push((format!("{key}{index}"), entry));
        }
        let multiplier = if sort_rev { -1 } else { 1 };
        keyed.sort_by(|(a, _), (b, _)| {
            (strnatcasecmp(a.as_bytes(), b.as_bytes()) * multiplier).cmp(&0)
        });
        Ok(keyed.into_iter().map(|(_, entry)| entry).collect())
    }

    /// `getDirectoryItemList()`.
    #[allow(clippy::too_many_arguments)]
    fn directory_item_list(
        &self,
        fal: &Fal,
        folder: &str,
        mut start: i64,
        count: i64,
        filters: &[NameFilter],
        include_files: bool,
        include_dirs: bool,
        recursive: bool,
        sort: &str,
        sort_rev: bool,
    ) -> Result<Vec<String>, Error> {
        let folder = self.canonicalize_and_check_folder_identifier(folder)?;
        let real_path = self.absolute_path(&folder)?;
        if !fal.fs().is_dir(&real_path) {
            return Err(Error::exception(
                class::INVALID_ARGUMENT,
                1314349666,
                format!(
                    "Cannot list items in directory {folder} - does not exist or is no directory"
                ),
            ));
        }
        let entries = self.retrieve_file_and_folders_in_path(
            fal,
            &real_path,
            recursive,
            include_files,
            include_dirs,
            sort,
            sort_rev,
        )?;
        let mut remaining = if count > 0 { count } else { -1 };
        let mut items: Vec<String> = Vec::new();
        for entry in entries {
            if !(count == 0 || remaining > 0) {
                break;
            }
            let parent = match self.parent_folder_identifier_of_identifier(&entry.identifier) {
                Ok(parent) => parent,
                Err(error) if error.is(class::INVALID_PATH) => continue,
                Err(error) => return Err(error),
            };
            match self.apply_filter_methods_to_directory_item(
                fal,
                filters,
                &entry.name,
                &entry.identifier,
                &parent,
            ) {
                Ok(false) => continue,
                Ok(true) => {}
                Err(error) if error.is(class::INVALID_PATH) => continue,
                Err(error) => return Err(error),
            }
            if start > 0 {
                start -= 1;
            } else {
                if !items.contains(&entry.identifier) {
                    items.push(entry.identifier.clone());
                }
                remaining -= 1;
            }
        }
        Ok(items)
    }

    /// `applyFilterMethodsToDirectoryItem()`.
    pub fn apply_filter_methods_to_directory_item(
        &self,
        fal: &Fal,
        filters: &[NameFilter],
        name: &str,
        identifier: &str,
        parent: &str,
    ) -> Result<bool, Error> {
        for filter in filters {
            match filter.apply(fal, name, identifier, parent, self)? {
                FilterResult::Exclude => return Ok(false),
                FilterResult::False => {
                    return Err(Error::exception(
                        class::RUNTIME,
                        1476046425,
                        format!(
                            "Could not apply file/folder name filter {}",
                            filter.callable_name()
                        ),
                    ));
                }
                FilterResult::Keep => {}
            }
        }
        Ok(true)
    }

    /// `copyFileToTemporaryPath()`.
    pub fn copy_file_to_temporary_path(
        &self,
        fal: &Fal,
        identifier: &str,
    ) -> Result<String, Error> {
        let source = self.absolute_path(identifier)?;
        let extension = pathinfo(identifier).extension.unwrap_or_default();
        let temporary = fal.fs().tempnam(
            &fal.configuration,
            &fal.var_path(),
            "fal-tempfile-",
            &format!(".{extension}"),
        )?;
        if !fal.fs().copy(&source, &temporary) {
            return Err(Error::exception(
                class::RUNTIME,
                1320577649,
                format!("Copying file \"{identifier}\" to temporary path \"{temporary}\" failed."),
            ));
        }
        fal.fs()
            .touch(&temporary, Some(fal.fs().mtime(&source).unwrap_or(0)));
        Ok(temporary)
    }

    /// `createIdentifierMap()`.
    fn create_identifier_map(
        &self,
        fal: &Fal,
        entries: &[DirectoryEntry],
        source: &str,
        target: &str,
    ) -> Result<Vec<(String, String)>, Error> {
        let mut map = vec![(source.to_string(), target.to_string())];
        for entry in entries {
            let replaced = entry.identifier.replace(source, target);
            let new_identifier = if entry.is_dir {
                self.canonicalize_and_check_folder_identifier(&replaced)?
            } else {
                self.canonicalize_and_check_file_identifier(&replaced)?
            };
            if !fal.fs().file_exists(&self.absolute_path(&new_identifier)?) {
                return Err(Error::exception(
                    class::FILE_OPERATION_ERROR,
                    1330119453,
                    format!(
                        "File \"{new_identifier}\" was not found (should have been copied/moved from \"{}\").",
                        entry.identifier
                    ),
                ));
            }
            match map.iter_mut().find(|(old, _)| *old == entry.identifier) {
                Some(existing) => existing.1 = new_identifier,
                None => map.push((entry.identifier.clone(), new_identifier)),
            }
        }
        Ok(map)
    }
}

/// `implode('/', array_map(rawurlencode(...), explode('/', $path)))`.
fn rawurlencode_parts(path: &str) -> String {
    path.split('/')
        .map(|part| {
            String::from_utf8_lossy(&typo3_php::string::rawurlencode(part.as_bytes())).into_owned()
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// `preg_replace('/[...]/(u)', '_', $name)` with the unsafe characters of `sanitizeFileName()`.
fn replace_unsafe(name: &str, utf8: bool) -> String {
    if utf8 {
        name.chars()
            .map(|c| {
                if UNSAFE_CHARACTERS
                    .iter()
                    .any(|(from, to)| (*from..=*to).contains(&u32::from(c)))
                {
                    '_'
                } else {
                    c
                }
            })
            .collect()
    } else {
        let bytes: Vec<u8> = name
            .bytes()
            .map(|b| {
                let code = u32::from(b);
                if code >= 0xC0
                    || UNSAFE_CHARACTERS
                        .iter()
                        .any(|(from, to)| (*from..=*to).contains(&code))
                {
                    b'_'
                } else {
                    b
                }
            })
            .collect();
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

fn php_trim(value: &str) -> &str {
    value.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B'])
}

impl Driver for LocalDriver {
    fn process_configuration(&self, fal: &Fal) -> Result<(), Error> {
        match self.calculate_base_path(fal, &self.configuration) {
            Ok(path) => *self.absolute_base_path.borrow_mut() = path,
            Err(error) => {
                if error.is(class::INVALID_CONFIGURATION) {
                    *self.absolute_base_path.borrow_mut() = "/".into();
                }
                return Err(error);
            }
        }
        self.determine_base_url(fal);
        if self.base_uri.borrow().is_none() {
            self.capabilities
                .borrow()
                .remove_capability(Capabilities::PUBLIC);
        }
        Ok(())
    }

    fn merge_configuration_capabilities(&self, capabilities: &Capabilities) -> Capabilities {
        let own = self.capabilities.borrow().clone();
        own.and(capabilities);
        own
    }

    fn capabilities(&self) -> Capabilities {
        self.capabilities.borrow().clone()
    }

    fn is_case_sensitive_file_system(&self) -> bool {
        match get(&self.configuration, "caseSensitive") {
            Some(Value::Null) | None => true,
            Some(value) => value.to_bool(),
        }
    }

    fn set_storage_uid(&self, uid: i64) {
        self.storage_uid.set(Some(uid));
    }

    fn sanitize_file_name(&self, fal: &Fal, file_name: &str) -> Result<String, Error> {
        let normalized = typo3_php::normalizer::normalize(file_name);
        let mut file_name = if normalized.is_empty() {
            file_name.to_string()
        } else {
            normalized
        };
        let mut clean = if fal.configuration.utf8_filesystem {
            let clean = replace_unsafe(php_trim(&file_name), true);
            if self.is_case_sensitive_file_system() {
                clean
            } else {
                String::from_utf8_lossy(&typo3_php::string::mb_strtolower(clean.as_bytes()))
                    .into_owned()
            }
        } else {
            file_name = String::from_utf8_lossy(&typo3_core::charset::utf8_char_mapping(
                file_name.as_bytes(),
            ))
            .into_owned();
            let clean = replace_unsafe(php_trim(&file_name), false);
            if self.is_case_sensitive_file_system() {
                clean
            } else {
                clean.to_ascii_lowercase()
            }
        };
        clean = clean.trim_end_matches('.').to_string();
        if clean.is_empty() {
            return Err(Error::exception(
                class::INVALID_FILE_NAME,
                1320288991,
                format!("File name {file_name} is invalid."),
            ));
        }
        Ok(clean)
    }

    fn hash_identifier(&self, identifier: &str) -> Result<String, Error> {
        let identifier = self.canonicalize_and_check_file_identifier(identifier)?;
        Ok(sha1_hex(identifier.as_bytes()))
    }

    fn root_level_folder(&self) -> String {
        "/".into()
    }

    fn default_folder(&self, fal: &Fal) -> Result<String, Error> {
        let identifier = "/user_upload/".to_string();
        if !self.folder_exists(fal, &identifier)? {
            return self.create_folder(fal, "user_upload", "", false);
        }
        Ok(identifier)
    }

    fn parent_folder_identifier_of_identifier(&self, identifier: &str) -> Result<String, Error> {
        let identifier = self.canonicalize_and_check_file_identifier(identifier)?;
        Ok(format!("{}/", dirname(&identifier).trim_end_matches('/')))
    }

    fn public_url(&self, identifier: &str) -> Option<String> {
        let base_uri = self.base_uri.borrow();
        base_uri.as_ref().map(|base_uri| {
            format!(
                "{base_uri}{}",
                rawurlencode_parts(identifier.trim_start_matches('/'))
            )
        })
    }

    fn create_folder(
        &self,
        fal: &Fal,
        name: &str,
        parent: &str,
        recursive: bool,
    ) -> Result<String, Error> {
        let parent = self.canonicalize_and_check_folder_identifier(parent)?;
        let name = name.trim_matches('/');
        let new_identifier = if !recursive {
            let name = self.sanitize_file_name(fal, name)?;
            let identifier =
                self.canonicalize_and_check_folder_identifier(&format!("{parent}{name}/"))?;
            fal.fs()
                .general_mkdir(&fal.configuration, &self.absolute_path(&identifier)?);
            identifier
        } else {
            let parts: Vec<String> = name
                .split('/')
                .map(|part| self.sanitize_file_name(fal, php_trim(part)))
                .collect::<Result<_, _>>()?;
            let identifier = self.canonicalize_and_check_folder_identifier(&format!(
                "{parent}{}/",
                parts.join("/")
            ))?;
            fal.fs()
                .mkdir_deep(&fal.configuration, &self.absolute_path(&identifier)?)?;
            identifier
        };
        Ok(new_identifier)
    }

    fn rename_folder(
        &self,
        fal: &Fal,
        identifier: &str,
        new_name: &str,
    ) -> Result<Vec<(String, String)>, Error> {
        let identifier = self.canonicalize_and_check_folder_identifier(identifier)?;
        let new_name = self.sanitize_file_name(fal, new_name)?;
        let new_identifier = self.canonicalize_and_check_folder_identifier(&format!(
            "{}/{new_name}",
            dirname(&identifier)
        ))?;
        let source = self.absolute_path(&identifier)?;
        let target = self.absolute_path(&new_identifier)?;
        let entries =
            self.retrieve_file_and_folders_in_path(fal, &source, true, true, true, "", false)?;
        if !fal.fs().rename(&source, &target) {
            return Err(Error::exception(
                class::RUNTIME,
                1320375116,
                format!("Renaming folder \"{source}\" to \"{target}\" failed.\""),
            ));
        }
        match self.create_identifier_map(fal, &entries, &identifier, &new_identifier) {
            Ok(map) => Ok(map),
            Err(error) => {
                fal.fs().rename(&target, &source);
                Err(Error::exception(
                    class::RUNTIME,
                    1334160746,
                    format!(
                        "Creating filename mapping after renaming \"{source}\" to \"{target}\" failed. Reverted rename operation.\\n\\nOriginal error: {}\"",
                        error.message()
                    ),
                ))
            }
        }
    }

    fn delete_folder(&self, fal: &Fal, identifier: &str, recursively: bool) -> Result<bool, Error> {
        let path = self.absolute_path(identifier)?;
        if !fal.fs().general_rmdir(&path, recursively) {
            return Err(Error::exception(
                class::FILE_OPERATION_ERROR,
                1330119451,
                format!("Deleting folder \"{identifier}\" failed."),
            ));
        }
        Ok(true)
    }

    fn file_exists(&self, fal: &Fal, identifier: &str) -> Result<bool, Error> {
        Ok(fal.fs().is_file(&self.absolute_path(identifier)?))
    }

    fn folder_exists(&self, fal: &Fal, identifier: &str) -> Result<bool, Error> {
        Ok(fal.fs().is_dir(&self.absolute_path(identifier)?))
    }

    fn is_folder_empty(&self, fal: &Fal, identifier: &str) -> Result<bool, Error> {
        let path = self.absolute_path(identifier)?;
        Ok(fal
            .fs()
            .read_dir(&path)
            .is_none_or(|entries| entries.is_empty()))
    }

    fn add_file(
        &self,
        fal: &Fal,
        local_path: &str,
        target_folder: &str,
        new_name: &str,
        remove_original: bool,
    ) -> Result<String, Error> {
        let local_path = self.canonicalize_and_check_file_path(local_path)?;
        if local_path.starts_with(self.absolute_base_path.borrow().as_str())
            && self.storage_uid.get().unwrap_or(0) > 0
        {
            return Err(Error::exception(
                class::INVALID_ARGUMENT,
                1314778269,
                "Cannot add a file that is already part of this storage.",
            ));
        }
        let new_name = self.sanitize_file_name(
            fal,
            if new_name.is_empty() {
                basename(&local_path)
            } else {
                new_name
            },
        )?;
        let new_identifier = format!(
            "{}{new_name}",
            self.canonicalize_and_check_folder_identifier(target_folder)?
        );
        let target = self.absolute_path(&new_identifier)?;
        let fs = fal.fs();
        let result = if remove_original {
            fs.rename(&local_path, &target)
        } else {
            fs.copy(&local_path, &target)
        };
        if !result || !fs.file_exists(&target) {
            return Err(Error::exception(
                class::RUNTIME,
                1476046453,
                format!("Adding file {local_path} at {new_identifier} failed."),
            ));
        }
        fs.fix_permissions(&fal.configuration, &target, false);
        Ok(new_identifier)
    }

    fn create_file(&self, fal: &Fal, name: &str, parent: &str) -> Result<String, Error> {
        let name = self.sanitize_file_name(fal, name.trim_start_matches('/'))?;
        let parent = self.canonicalize_and_check_folder_identifier(parent)?;
        let identifier = self.canonicalize_and_check_file_identifier(&format!("{parent}{name}"))?;
        let path = self.absolute_path(&identifier)?;
        if !fal.fs().touch(&path, None) {
            return Err(Error::exception(
                class::RUNTIME,
                1320569854,
                format!("Creating file {identifier} failed."),
            ));
        }
        fal.fs().fix_permissions(&fal.configuration, &path, false);
        Ok(identifier)
    }

    fn copy_file_within_storage(
        &self,
        fal: &Fal,
        identifier: &str,
        target_folder: &str,
        name: &str,
    ) -> Result<String, Error> {
        let source = self.absolute_path(identifier)?;
        let new_identifier =
            self.canonicalize_and_check_file_identifier(&format!("{target_folder}/{name}"))?;
        let target = self.absolute_path(&new_identifier)?;
        fal.fs().copy(&source, &target);
        fal.fs().fix_permissions(&fal.configuration, &target, false);
        Ok(new_identifier)
    }

    fn rename_file(&self, fal: &Fal, identifier: &str, new_name: &str) -> Result<String, Error> {
        let new_name = self.sanitize_file_name(fal, new_name)?;
        let new_identifier = format!("{}/{new_name}", dirname(identifier).trim_end_matches('/'));
        let new_identifier = self.canonicalize_and_check_file_identifier(&new_identifier)?;
        if self.file_exists(fal, &new_identifier)? {
            return Err(Error::exception(
                class::EXISTING_TARGET_FILE_NAME,
                1320291063,
                format!("The target file \"{new_identifier}\" already exists."),
            ));
        }
        let source = self.absolute_path(identifier)?;
        let target = self.absolute_path(&new_identifier)?;
        if !fal.fs().rename(&source, &target) {
            return Err(Error::exception(
                class::RUNTIME,
                1320375115,
                format!("Renaming file {source} to {target} failed."),
            ));
        }
        Ok(new_identifier)
    }

    fn replace_file(&self, fal: &Fal, identifier: &str, local_path: &str) -> Result<bool, Error> {
        let path = self.absolute_path(identifier)?;
        let result = fal.fs().rename(local_path, &path);
        fal.fs().fix_permissions(&fal.configuration, &path, false);
        if !result {
            return Err(Error::exception(
                class::RUNTIME,
                1315314711,
                format!("Replacing file {identifier} with {local_path} failed."),
            ));
        }
        Ok(true)
    }

    fn delete_file(&self, fal: &Fal, identifier: &str) -> Result<bool, Error> {
        let path = self.absolute_path(identifier)?;
        if !fal.fs().unlink(&path) {
            return Err(Error::exception(
                class::RUNTIME,
                1320855304,
                format!("Deletion of file {identifier} failed."),
            ));
        }
        Ok(true)
    }

    fn hash(&self, fal: &Fal, identifier: &str, algorithm: &str) -> Result<String, Error> {
        let contents = fal
            .fs()
            .read(&self.absolute_path(identifier)?)
            .unwrap_or_default();
        match algorithm {
            "sha1" => Ok(sha1_hex(&contents)),
            "md5" => Ok(md5_hex(&contents)),
            "sha256" => Ok(hex(&sha2::Sha256::digest(&contents))),
            other => Err(Error::unsupported(format!("hash algorithm \"{other}\""))),
        }
    }

    fn move_file_within_storage(
        &self,
        fal: &Fal,
        identifier: &str,
        target_folder: &str,
        new_name: &str,
    ) -> Result<String, Error> {
        let source = self.absolute_path(identifier)?;
        let target_identifier =
            self.canonicalize_and_check_file_identifier(&format!("{target_folder}/{new_name}"))?;
        if !fal
            .fs()
            .rename(&source, &self.absolute_path(&target_identifier)?)
        {
            return Err(Error::exception(
                class::RUNTIME,
                1315314712,
                format!("Moving file {source} to {target_identifier} failed."),
            ));
        }
        Ok(target_identifier)
    }

    fn move_folder_within_storage(
        &self,
        fal: &Fal,
        identifier: &str,
        target_folder: &str,
        new_name: &str,
    ) -> Result<Vec<(String, String)>, Error> {
        let source = self.absolute_path(identifier)?;
        let relative_target =
            self.canonicalize_and_check_folder_identifier(&format!("{target_folder}/{new_name}"))?;
        let target = self.absolute_path(&relative_target)?;
        let entries =
            self.retrieve_file_and_folders_in_path(fal, &source, true, true, true, "", false)?;
        if !fal.fs().rename(&source, &target) {
            return Err(Error::exception(
                class::RUNTIME,
                1320711817,
                format!("Moving folder {source} to {target} failed."),
            ));
        }
        self.create_identifier_map(fal, &entries, identifier, &relative_target)
    }

    fn copy_folder_within_storage(
        &self,
        fal: &Fal,
        identifier: &str,
        target_folder: &str,
        new_name: &str,
    ) -> Result<bool, Error> {
        let new_identifier =
            self.canonicalize_and_check_folder_identifier(&format!("{target_folder}/{new_name}"))?;
        let source = self.absolute_path(identifier)?;
        let target = self.absolute_path(&new_identifier)?;
        let fs = fal.fs();
        fs.general_mkdir(&fal.configuration, &target);
        fn copy(
            fal: &Fal,
            source_root: &str,
            target_root: &str,
            sub_path: &str,
            target_folder: &str,
        ) -> Result<(), Error> {
            let fs = fal.fs();
            let directory = if sub_path.is_empty() {
                source_root.to_string()
            } else {
                format!("{source_root}/{sub_path}")
            };
            for entry in fs.read_dir(&directory).unwrap_or_default() {
                let item = if sub_path.is_empty() {
                    entry.name.clone()
                } else {
                    format!("{sub_path}/{}", entry.name)
                };
                if entry.is_dir {
                    fs.general_mkdir(&fal.configuration, &format!("{target_root}/{item}"));
                    copy(fal, source_root, target_root, &item, target_folder)?;
                } else if entry.is_file {
                    let from = format!("{source_root}/{item}");
                    let to = format!("{target_root}/{item}");
                    if !fs.copy(&from, &to) {
                        fs.general_rmdir(target_folder, true);
                        return Err(Error::exception(
                            class::FILE_OPERATION_ERROR,
                            1330119452,
                            format!("Copying resource \"{from}\" to \"{to}\" failed."),
                        ));
                    }
                }
            }
            Ok(())
        }
        copy(fal, &source, &target, "", target_folder)?;
        fs.fix_permissions(&fal.configuration, &target, true);
        Ok(true)
    }

    fn file_contents(&self, fal: &Fal, identifier: &str) -> Result<Vec<u8>, Error> {
        let path = self.absolute_path(identifier)?;
        if fal.fs().is_readable(&path) {
            return Ok(fal.fs().read(&path).unwrap_or_default());
        }
        Ok(Vec::new())
    }

    fn set_file_contents(
        &self,
        fal: &Fal,
        identifier: &str,
        contents: &[u8],
    ) -> Result<i64, Error> {
        let path = self.absolute_path(identifier)?;
        match fal.fs().write(&path, contents) {
            Ok(written) => Ok(written as i64),
            Err(_) => Err(Error::exception(
                class::RUNTIME,
                1325419305,
                format!("Setting contents of file \"{identifier}\" failed."),
            )),
        }
    }

    fn file_exists_in_folder(&self, fal: &Fal, name: &str, folder: &str) -> Result<bool, Error> {
        let identifier =
            self.canonicalize_and_check_file_identifier(&format!("{folder}/{name}"))?;
        self.file_exists(fal, &identifier)
    }

    fn folder_exists_in_folder(&self, fal: &Fal, name: &str, folder: &str) -> Result<bool, Error> {
        let identifier =
            self.canonicalize_and_check_folder_identifier(&format!("{folder}/{name}"))?;
        self.folder_exists(fal, &identifier)
    }

    fn file_for_local_processing(
        &self,
        fal: &Fal,
        identifier: &str,
        writable: bool,
    ) -> Result<String, Error> {
        if !writable {
            return self.absolute_path(identifier);
        }
        self.copy_file_to_temporary_path(fal, identifier)
    }

    fn permissions(&self, fal: &Fal, identifier: &str) -> Result<(bool, bool), Error> {
        let path = self.absolute_path(identifier)?;
        if fal.fs().perms(&path).is_none() {
            return Err(Error::exception(
                class::RESOURCE_PERMISSIONS_UNAVAILABLE,
                1319455097,
                format!("Error while fetching permissions for {path}"),
            ));
        }
        Ok((fal.fs().is_readable(&path), fal.fs().is_writable(&path)))
    }

    fn is_within(&self, folder: &str, identifier: &str) -> Result<bool, Error> {
        let mut folder = self.canonicalize_and_check_file_identifier(folder)?;
        let entry = self.canonicalize_and_check_file_identifier(identifier)?;
        if folder == entry {
            return Ok(true);
        }
        if folder != "/" {
            folder.push('/');
        }
        Ok(entry.starts_with(&folder))
    }

    fn file_info_by_identifier(
        &self,
        fal: &Fal,
        identifier: &str,
        properties: &[&str],
    ) -> Result<Array, Error> {
        let path = self.absolute_path(identifier)?;
        if !fal.fs().file_exists(&path) || !fal.fs().is_file(&path) {
            return Err(Error::exception(
                class::INVALID_ARGUMENT,
                1314516809,
                format!("File {identifier} does not exist."),
            ));
        }
        let container = self.canonicalize_and_check_folder_identifier(dirname(identifier))?;
        self.extract_file_information(fal, &path, &container, properties)
    }

    fn folder_info_by_identifier(&self, fal: &Fal, identifier: &str) -> Result<Array, Error> {
        let identifier = self.canonicalize_and_check_folder_identifier(identifier)?;
        if !self.folder_exists(fal, &identifier)? {
            return Err(Error::exception(
                class::FOLDER_DOES_NOT_EXIST,
                1314516810,
                format!("Folder \"{identifier}\" does not exist."),
            ));
        }
        let path = self.absolute_path(&identifier)?;
        let mut info = Array::new();
        info.insert("identifier", Value::from(identifier.as_str()));
        info.insert("name", Value::from(basename(&identifier)));
        info.insert(
            "mtime",
            fal.fs().mtime(&path).map_or(Value::Bool(false), Value::Int),
        );
        info.insert(
            "ctime",
            fal.fs().ctime(&path).map_or(Value::Bool(false), Value::Int),
        );
        info.insert(
            "storage",
            self.storage_uid.get().map_or(Value::Null, Value::Int),
        );
        Ok(info)
    }

    fn file_in_folder(&self, name: &str, folder: &str) -> Result<String, Error> {
        self.canonicalize_and_check_file_identifier(&format!("{folder}/{name}"))
    }

    fn files_in_folder(
        &self,
        fal: &Fal,
        folder: &str,
        start: i64,
        count: i64,
        recursive: bool,
        filters: &[NameFilter],
        sort: &str,
        sort_rev: bool,
    ) -> Result<Vec<String>, Error> {
        self.directory_item_list(
            fal, folder, start, count, filters, true, false, recursive, sort, sort_rev,
        )
    }

    fn folder_in_folder(&self, name: &str, folder: &str) -> Result<String, Error> {
        self.canonicalize_and_check_folder_identifier(&format!("{folder}/{name}"))
    }

    fn folders_in_folder(
        &self,
        fal: &Fal,
        folder: &str,
        start: i64,
        count: i64,
        recursive: bool,
        filters: &[NameFilter],
        sort: &str,
        sort_rev: bool,
    ) -> Result<Vec<String>, Error> {
        self.directory_item_list(
            fal, folder, start, count, filters, false, true, recursive, sort, sort_rev,
        )
    }

    fn role(&self, identifier: &str) -> Option<String> {
        Some(
            match basename(identifier) {
                "_recycler_" => folder_role::RECYCLER,
                "_temp_" => folder_role::TEMPORARY,
                "user_upload" => folder_role::USERUPLOAD,
                _ => folder_role::DEFAULT,
            }
            .to_string(),
        )
    }

    fn absolute_base_path(&self) -> Option<String> {
        Some(self.absolute_base_path.borrow().clone())
    }
}
