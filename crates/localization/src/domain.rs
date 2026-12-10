//! `TranslationDomainResolver` (translation domains like "core.messages" from label file
//! references like "EXT:core/Resources/Private/Language/locallang.xlf") and
//! `TranslationDomainMapper` (the way back, through the label files of a package).

use indexmap::IndexMap;
use typo3_core::path::is_allowed_abs_path;
use typo3_php::{pcre, standard};

use crate::Error;
use crate::factory::{BeforeLabelResourceResolvedEvent, Localization};

fn preg_match(regex: &str, subject: &str) -> Option<Vec<String>> {
    let captures = pcre::preg_match(regex.as_bytes(), subject.as_bytes()).ok()??;
    Some(
        (0..captures.len())
            .map(|i| String::from_utf8_lossy(captures.get(i).unwrap_or_default()).into_owned())
            .collect(),
    )
}

fn preg_replace(regex: &str, replacement: &str, subject: &str) -> String {
    match pcre::preg_replace(
        regex.as_bytes(),
        replacement.as_bytes(),
        subject.as_bytes(),
        -1,
    ) {
        Ok(result) => String::from_utf8_lossy(&result).into_owned(),
        Err(_) => subject.to_string(),
    }
}

/// `mapFileNameToDomain()`: "EXT:backend/Resources/Private/Language/locallang_toolbar.xlf" →
/// "backend.toolbar"; anything that is not an "EXT:" reference is returned unchanged.
pub fn map_file_name_to_domain(file_name: &str) -> String {
    let Some(extension_key) = file_name
        .strip_prefix("EXT:")
        .and_then(|rest| rest.find('/').map(|slash| &rest[..slash]))
    else {
        return file_name.to_string();
    };
    format!(
        "{extension_key}.{}",
        transform_file_path_to_resource(file_name, extension_key)
    )
}

/// `isValidDomainName()`: lowercase letters, digits and underscores with at least one dot.
pub fn is_valid_domain_name(domain: &str) -> bool {
    preg_match(r"/^[a-z0-9_]+(\.[a-z0-9_]+)+$/", domain).is_some()
}

/// `getFileReferenceWithoutExtension()`.
pub fn file_reference_without_extension(file_reference: &str) -> String {
    preg_replace(r"/\.[a-z0-9]+$/i", "", file_reference)
}

/// `getLocaleFromLanguageFile()`: "de_AT.locallang.xlf" → "de_AT", "db.xlf" → `None`.
pub fn locale_from_language_file(file_name: &str) -> Option<String> {
    if file_name.matches('.').count() > 1
        && preg_match(r"/^[a-z]{2}([_-][A-z]{2,3})?\./", file_name).is_some()
    {
        return file_name.split('.').next().map(str::to_string);
    }
    None
}

fn transform_file_path_to_resource(file_path: &str, extension_key: &str) -> String {
    let mut is_extension_path = false;
    let mut file_path = file_path.to_string();
    if let Some(rest) = file_path.strip_prefix(&format!("EXT:{extension_key}/")) {
        is_extension_path = true;
        file_path = rest.to_string();
    }
    let file_name = standard::basename(&file_path).to_string();
    if let Some(locale) = locale_from_language_file(&file_name) {
        let file_name = &file_name[locale.len() + 1..];
        file_path = format!("{}/{file_name}", standard::dirname(&file_path));
    }
    if let Some(captures) = preg_match(r"#Configuration/Sets/([^/]+)/labels\.xlf$#", &file_path) {
        return format!("sets.{}", upper_camel_case_to_snake_case(&captures[1]));
    }
    if let Some(rest) = file_path.strip_prefix("Resources/Private/Language/") {
        is_extension_path = true;
        file_path = rest.to_string();
    }
    if is_extension_path {
        let mut parts: Vec<&str> = file_path.split('/').collect();
        let file_name = parts.pop().unwrap_or_default();
        let mut resource_parts: Vec<String> = parts
            .into_iter()
            .map(upper_camel_case_to_snake_case)
            .collect();
        let without_extension = file_reference_without_extension(file_name);
        if without_extension == "locallang" {
            resource_parts.push("messages".to_string());
        } else if let Some(suffix) = without_extension.strip_prefix("locallang_") {
            resource_parts.push(upper_camel_case_to_snake_case(suffix));
        } else {
            resource_parts.push(upper_camel_case_to_snake_case(&without_extension));
        }
        return resource_parts.join(".");
    }
    upper_camel_case_to_snake_case(&file_reference_without_extension(standard::basename(
        &file_path,
    )))
}

fn upper_camel_case_to_snake_case(input: &str) -> String {
    preg_replace("/([a-z0-9])([A-Z])/", "$1_$2", input)
        .to_ascii_lowercase()
        .replace('-', "_")
}

impl Localization {
    /// `TranslationDomainMapper::mapDomainToFileName()`: "backend.toolbar" →
    /// "EXT:backend/Resources/Private/Language/locallang_toolbar.xlf"; file references, absolute
    /// paths, invalid and unknown domains are returned unchanged.
    pub fn map_domain_to_file_name(&self, domain: &str) -> String {
        if domain.starts_with("EXT:")
            || is_allowed_abs_path(&self.environment, domain)
            || !is_valid_domain_name(domain)
        {
            return domain.to_string();
        }
        let extension_key = domain.split('.').next().unwrap_or_default();
        match self.find_label_resources_in_package(extension_key) {
            Ok(domains) => domains
                .get(domain)
                .cloned()
                .unwrap_or_else(|| domain.to_string()),
            Err(_) => domain.to_string(),
        }
    }

    /// `TranslationDomainMapper::isLabelReference()`.
    pub fn is_label_reference(&self, value: &str) -> bool {
        if value.starts_with("LLL:") {
            return true;
        }
        let Some((domain, _)) = value.split_once(':') else {
            return false;
        };
        is_valid_domain_name(domain) && self.map_domain_to_file_name(domain) != domain
    }

    fn package_key_from_composer_name(&self, name: &str) -> String {
        self.packages
            .active
            .iter()
            .find(|package| package.composer_name.as_deref() == Some(name))
            .map_or_else(|| name.to_string(), |package| package.key.clone())
    }

    fn relative_label_path(&self, file: &str, package_key: &str, package_path: &str) -> String {
        if let Some(relative) = file.strip_prefix(package_path) {
            format!("EXT:{package_key}/{relative}")
        } else if file.starts_with(&self.environment.project_path) {
            file.get(self.environment.project_path.len() + 1..)
                .unwrap_or_default()
                .to_string()
        } else {
            file.to_string()
        }
    }

    /// `TranslationDomainMapper::findLabelResourcesInPackage()`: domain → file reference, where
    /// "messages.xlf" beats "locallang_messages.xlf" beats "locallang.xlf".
    pub fn find_label_resources_in_package(
        &self,
        package_key: &str,
    ) -> Result<IndexMap<String, String>, Error> {
        let package_key = self.package_key_from_composer_name(package_key);
        let cache_identifier = format!("translation-domains-of-package-{package_key}");
        if let Some(domains) = self.state.borrow().domains_cache.get(&cache_identifier) {
            return Ok(domains.clone());
        }
        let files = self.all_label_files_of_package(&package_key, false)?;
        let package_path = self
            .packages
            .get(&package_key)
            .map(|package| package.path.clone())
            .unwrap_or_default();
        let mut domains: IndexMap<String, String> = IndexMap::new();
        let mut priorities: IndexMap<String, u8> = IndexMap::new();
        for file in files.get("default").into_iter().flatten() {
            let file = self.relative_label_path(file, &package_key, &package_path);
            let domain = map_file_name_to_domain(&file);
            let priority = file_priority(&file);
            if priorities
                .get(&domain)
                .is_none_or(|known| priority >= *known)
            {
                domains.insert(domain.clone(), file);
                priorities.insert(domain, priority);
            }
        }
        let mut event = BeforeLabelResourceResolvedEvent {
            package_key: package_key.clone(),
            domains,
        };
        self.dispatch(&mut event);
        self.state
            .borrow_mut()
            .domains_cache
            .insert(cache_identifier, event.domains.clone());
        Ok(event.domains)
    }

    /// `TranslationDomainMapper::findLabelResourcesInPackageGroupedByLocale()`.
    pub fn find_label_resources_in_package_grouped_by_locale(
        &self,
        package_key: &str,
    ) -> Result<IndexMap<String, IndexMap<String, String>>, Error> {
        let package_key = self.package_key_from_composer_name(package_key);
        let package_path = match self.packages.get(&package_key) {
            Some(package) => package.path.clone(),
            None => {
                return Err(Error::exception(
                    "TYPO3\\CMS\\Core\\Package\\Exception\\UnknownPackageException",
                    1166546734,
                    format!("Package \"{package_key}\" is not available."),
                ));
            }
        };
        let mut result = IndexMap::new();
        for (locale, files) in self.all_label_files_of_package(&package_key, false)? {
            let mut domains: IndexMap<String, String> = IndexMap::new();
            let mut priorities: IndexMap<String, u8> = IndexMap::new();
            for file in files {
                let file = self.relative_label_path(&file, &package_key, &package_path);
                let domain = map_file_name_to_domain(&file);
                let priority = file_priority(&file);
                if priorities
                    .get(&domain)
                    .is_none_or(|known| priority >= *known)
                {
                    domains.insert(domain.clone(), file);
                    priorities.insert(domain, priority);
                }
            }
            result.insert(locale, domains);
        }
        Ok(result)
    }
}

/// `getFilePriority()`.
fn file_priority(file_path: &str) -> u8 {
    let file_name = standard::basename(file_path);
    let mut without_extension = file_reference_without_extension(file_name);
    if let Some(locale) = locale_from_language_file(file_name) {
        without_extension = without_extension
            .get(locale.len() + 1..)
            .unwrap_or_default()
            .to_string();
    }
    if !without_extension.contains("locallang") {
        3
    } else if without_extension.starts_with("locallang_") {
        2
    } else {
        1
    }
}
