//! `LabelFileResolver`: where the label files of a reference and locale are, including the
//! labels path ("l10n" folder), "de.locallang.xlf" next to the source and resource overrides.

use indexmap::IndexMap;
use typo3_core::path::get_file_abs_file_name;
use typo3_php::array::array_merge;
use typo3_php::format::{FormatArguments, sprintf};
use typo3_php::standard::{array_unique, basename, dirname};
use typo3_php::{Array, Key, Value, Warnings, string};

use crate::factory::{FILE_NOT_FOUND, Localization};
use crate::util::{rev_explode_2, trim_explode};
use crate::{Error, domain};

/// `LABEL_DIRECTORIES`.
const LABEL_DIRECTORIES: [&str; 2] = ["Resources/Private/Language/", "Configuration/Sets/"];

fn is_extension_path(path: &str) -> bool {
    path.starts_with("EXT:")
}

impl Localization {
    /// `getSupportedExtensions()`.
    fn supported_extensions(&self) -> Vec<String> {
        match &self.configuration.format_priority {
            Some(priority) if !string::trim(priority.as_bytes()).is_empty() => {
                trim_explode(",", priority)
            }
            _ => vec!["xlf".to_string()],
        }
    }

    fn abs_file_name(&self, file_name: &str) -> String {
        get_file_abs_file_name(&self.environment, &self.packages, file_name)
    }

    /// `resolveFileReference()`: the file to load for a locale, `None` when there is no
    /// localized file. Fails with `FileNotFoundException` when the source file is missing.
    pub fn resolve_file_reference(
        &self,
        file_reference: &str,
        locale: &str,
    ) -> Result<Option<String>, Error> {
        let mut source_path = self.absolute_file_reference(file_reference)?;
        if is_extension_path(file_reference) {
            source_path =
                self.resolve_extension_resource_path(source_path, locale, file_reference)?;
        }
        if locale == "default" {
            return Ok(Some(source_path));
        }
        Ok(self.resolve_localized_file_path(&source_path, locale))
    }

    fn absolute_file_reference(&self, file_reference: &str) -> Result<String, Error> {
        let without_extension = domain::file_reference_without_extension(file_reference);
        for extension in self.supported_extensions() {
            let full_path = self.abs_file_name(&format!("{without_extension}.{extension}"));
            if !full_path.is_empty() && self.environment.is_file(&full_path) {
                return Ok(full_path);
            }
        }
        Err(Error::exception(
            FILE_NOT_FOUND,
            1306410755,
            format!("Source localization file ({file_reference}) not found"),
        ))
    }

    fn resolve_extension_resource_path(
        &self,
        source_path: String,
        locale: &str,
        file_reference: &str,
    ) -> Result<String, Error> {
        let Some(package_key) = self
            .packages
            .extract_package_key_from_package_path(file_reference)
        else {
            return Err(Error::exception(
                "TYPO3\\CMS\\Core\\Package\\Exception\\UnknownPackagePathException",
                1631630087,
                format!("Package path \"{file_reference}\" is not available."),
            ));
        };
        let relative = &file_reference[package_key.len() + 5..];
        let directory = dirname(relative);
        let pattern = format!(
            "/%1$s/{package_key}/{}%1$s.{}",
            if directory != "." {
                format!("{directory}/")
            } else {
                String::new()
            },
            basename(relative)
        );
        let mut warnings = Vec::new();
        let locale_value = Value::String(locale.as_bytes().to_vec());
        let localized = sprintf(
            pattern.as_bytes(),
            &[locale_value],
            FormatArguments::Variadic,
            &mut Warnings(&mut warnings),
        )
        .map_err(Error::Php)?;
        let file_name = format!(
            "{}{}",
            self.labels_path,
            String::from_utf8_lossy(&localized)
        );
        Ok(if self.environment.is_file(&file_name) {
            file_name
        } else {
            source_path
        })
    }

    fn resolve_localized_file_path(&self, source_path: &str, locale: &str) -> Option<String> {
        let mut prefixes = vec![locale.to_string()];
        if locale.contains('_') {
            prefixes.push(locale.replace('_', "-"));
        } else if locale.contains('-') {
            prefixes.push(locale.replace('-', "_"));
        }
        for prefix in prefixes {
            let file_name = basename(source_path);
            if file_name.starts_with(&format!("{prefix}.")) {
                return Some(source_path.to_string());
            }
            let same_location = if file_name.is_empty() {
                source_path.to_string()
            } else {
                source_path.replace(file_name, &format!("{prefix}.{file_name}"))
            };
            if self.environment.is_file(&same_location) {
                return Some(same_location);
            }
            let Some((extension_key, relative)) = self
                .packages
                .active
                .iter()
                .find(|package| source_path.starts_with(&package.path))
                .map(|package| (&package.key, &source_path[package.path.len()..]))
            else {
                continue;
            };
            if relative.is_empty() {
                continue;
            }
            let parts = rev_explode_2("/", relative);
            let (directory, base_name) = match parts[..] {
                [directory, base_name] => (directory, base_name),
                _ => {
                    self.warn("Undefined array key 1");
                    (parts[0], "")
                }
            };
            let directory = if directory.is_empty() || directory == "0" {
                String::new()
            } else {
                format!("{directory}/")
            };
            let localized = format!(
                "{}/{prefix}/{extension_key}/{directory}{prefix}.{base_name}",
                self.labels_path
            );
            if self.environment.is_file(&localized) {
                return Some(localized);
            }
        }
        None
    }

    /// `getOverrideFilePaths()`: the files of `LANG.resourceOverrides` for a file reference or
    /// domain, locale-specific ones taking precedence per key.
    pub fn override_file_paths(&self, file_reference: &str, locale: &str) -> Vec<String> {
        let overrides = &self.configuration.resource_overrides;
        let without_extension = domain::file_reference_without_extension(file_reference);
        let mut keys: Vec<String> = self
            .supported_extensions()
            .iter()
            .map(|e| format!("{without_extension}.{e}"))
            .collect();
        let domain_name = domain::map_file_name_to_domain(file_reference);
        if domain_name != file_reference && domain::is_valid_domain_name(&domain_name) {
            keys.push(domain_name);
        }
        let list = |array: Option<&Value>, key: &str| -> Option<Array> {
            match array {
                Some(Value::Array(array)) => match array.get(&Key::from(key)) {
                    Some(Value::Array(files)) => Some(files.clone()),
                    _ => None,
                },
                _ => None,
            }
        };
        let mut merged = Array::new();
        for key in keys {
            let selected = list(overrides.get(&Key::from(locale)), &key)
                .or_else(|| list(Some(&Value::Array(overrides.clone())), &key));
            if let Some(files) = selected {
                merged = array_merge(&[&merged, &files]);
            }
        }
        let mut absolute: Vec<String> = Vec::new();
        for file in array_unique(&merged).values() {
            let Value::String(file) = file else { continue };
            let file = String::from_utf8_lossy(file).into_owned();
            let resolved = if is_extension_path(&file) {
                file
            } else {
                self.abs_file_name(&file)
            };
            if !resolved.is_empty() && !absolute.contains(&resolved) {
                absolute.push(resolved);
            }
        }
        absolute
    }

    /// `getAllLabelFilesOfPackage()`: the label files of a package by locale, each followed by
    /// its overrides.
    pub fn all_label_files_of_package(
        &self,
        package_key: &str,
        default_locale_only: bool,
    ) -> Result<IndexMap<String, Vec<String>>, Error> {
        let Some(package) = self.packages.get(package_key) else {
            return Err(Error::exception(
                "InvalidArgumentException",
                1760479988,
                format!("Package with key \"{package_key}\" not found"),
            ));
        };
        let package_path = package.path.clone();
        let extensions = self.supported_extensions().join(",");
        let mut result: IndexMap<String, Vec<String>> = IndexMap::new();
        for directory in LABEL_DIRECTORIES {
            let mut files = Vec::new();
            self.all_files_in_path(
                &format!("{package_path}{directory}"),
                &extensions,
                99,
                &mut files,
            );
            for file in files {
                let locale = domain::locale_from_language_file(basename(&file))
                    .unwrap_or_else(|| "default".into());
                if default_locale_only && locale != "default" {
                    continue;
                }
                let file_reference = format!(
                    "EXT:{package_key}/{}",
                    &file[package_path.len().min(file.len())..]
                );
                if default_locale_only {
                    result.entry(locale).or_default().push(file_reference);
                    continue;
                }
                let mut ordered = Vec::new();
                match self.resolve_file_reference(&file_reference, &locale) {
                    Ok(Some(base)) => ordered.push(base),
                    Ok(None) => {}
                    Err(Error::Exception { class, .. }) if class == FILE_NOT_FOUND => {}
                    Err(error) => return Err(error),
                }
                ordered.extend(self.override_file_paths(&file_reference, &locale));
                if !ordered.is_empty() {
                    result.entry(locale).or_default().extend(ordered);
                }
            }
        }
        Ok(result)
    }

    /// `GeneralUtility::getAllFilesAndFoldersInPath()` without directories and exclude pattern.
    fn all_files_in_path(
        &self,
        path: &str,
        extension_list: &str,
        levels: i32,
        files: &mut Vec<String>,
    ) {
        let directory = path.trim_end_matches('/');
        if self.environment.is_dir(directory) {
            let extensions: Vec<Vec<u8>> = trim_explode(",", extension_list)
                .iter()
                .map(|extension| string::mb_strtolower(format!(".{extension}").as_bytes()))
                .collect();
            let all = extension_list.replace(' ', "").is_empty();
            for entry in self.environment.scandir(directory) {
                let full = format!("{directory}/{entry}");
                if !self.environment.is_file(&full) {
                    continue;
                }
                let lower = string::mb_strtolower(entry.as_bytes());
                if (all
                    || extensions
                        .iter()
                        .any(|extension| lower.ends_with(extension)))
                    && !files.contains(&full)
                {
                    files.push(full);
                }
            }
        }
        if levels > 0 && !path.is_empty() && self.environment.is_dir(path) {
            for entry in self.environment.scandir(path) {
                if entry != "."
                    && entry != ".."
                    && self.environment.is_dir(&format!("{path}/{entry}"))
                {
                    self.all_files_in_path(
                        &format!("{path}{entry}/"),
                        extension_list,
                        levels - 1,
                        files,
                    );
                }
            }
        }
    }
}
