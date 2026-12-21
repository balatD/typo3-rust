//! File and folder name filters (`Filter\FileNameFilter`, `ImportExportFilter`,
//! `FileExtensionFilter`) and filter callbacks.

use std::fmt;
use std::rc::Rc;

use crate::driver::Driver;
use crate::{Error, Fal};

/// What a filter callback returns: `-1` excludes, `false` is an error, anything else keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterResult {
    Keep,
    Exclude,
    False,
}

pub type FilterCallback =
    dyn Fn(&Fal, &str, &str, &str, &dyn Driver) -> Result<FilterResult, Error>;

/// A callable of the filter lists of storages and folders.
#[derive(Clone)]
pub enum NameFilter {
    /// `[FileNameFilter::class, 'filterHiddenFilesAndFolders']`.
    HiddenFilesAndFolders,
    /// `[ImportExportFilter::class, 'filterImportExportFilesAndFolders']`.
    ImportExport,
    /// `[$fileExtensionFilter, 'filterFileList']`.
    FileExtension(Rc<FileExtensionFilter>),
    /// Any other callable, with its name for error messages.
    Callback(String, Rc<FilterCallback>),
}

impl fmt::Debug for NameFilter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.callable_name())
    }
}

impl PartialEq for NameFilter {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (NameFilter::HiddenFilesAndFolders, NameFilter::HiddenFilesAndFolders)
            | (NameFilter::ImportExport, NameFilter::ImportExport) => true,
            (NameFilter::FileExtension(a), NameFilter::FileExtension(b)) => Rc::ptr_eq(a, b),
            (NameFilter::Callback(_, a), NameFilter::Callback(_, b)) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }
}

impl NameFilter {
    pub fn callback(
        name: &str,
        function: impl Fn(&Fal, &str, &str, &str, &dyn Driver) -> Result<FilterResult, Error> + 'static,
    ) -> Self {
        NameFilter::Callback(name.to_string(), Rc::new(function))
    }

    /// `$filter[0] . '::' . $filter[1]`.
    pub fn callable_name(&self) -> String {
        match self {
            NameFilter::HiddenFilesAndFolders => {
                "TYPO3\\CMS\\Core\\Resource\\Filter\\FileNameFilter::filterHiddenFilesAndFolders".into()
            }
            NameFilter::ImportExport => {
                "TYPO3\\CMS\\Core\\Resource\\Filter\\ImportExportFilter::filterImportExportFilesAndFolders".into()
            }
            NameFilter::FileExtension(_) => "TYPO3\\CMS\\Core\\Resource\\Filter\\FileExtensionFilter::filterFileList".into(),
            NameFilter::Callback(name, _) => name.clone(),
        }
    }

    pub fn apply(
        &self,
        fal: &Fal,
        name: &str,
        identifier: &str,
        parent: &str,
        driver: &dyn Driver,
    ) -> Result<FilterResult, Error> {
        match self {
            NameFilter::HiddenFilesAndFolders => {
                if !fal.show_hidden_files_and_folders() && identifier.contains("/.") {
                    return Ok(FilterResult::Exclude);
                }
                Ok(FilterResult::Keep)
            }
            NameFilter::ImportExport => {
                let sub_path = "/_temp_/importexport/";
                if (parent.ends_with(sub_path) || identifier.contains(sub_path))
                    && fal.user.as_ref().is_none_or(|user| !user.export_enabled)
                {
                    return Ok(FilterResult::Exclude);
                }
                Ok(FilterResult::Keep)
            }
            NameFilter::FileExtension(filter) => filter.filter_file_list(fal, identifier, driver),
            NameFilter::Callback(_, function) => function(fal, name, identifier, parent, driver),
        }
    }
}

/// `Filter\FileExtensionFilter`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FileExtensionFilter {
    pub allowed_file_extensions: Option<Vec<String>>,
    pub disallowed_file_extensions: Option<Vec<String>>,
}

impl FileExtensionFilter {
    /// `filterFileList()`.
    pub fn filter_file_list(
        &self,
        fal: &Fal,
        identifier: &str,
        driver: &dyn Driver,
    ) -> Result<FilterResult, Error> {
        if self.allowed_file_extensions.is_none() && self.disallowed_file_extensions.is_none() {
            return Ok(FilterResult::Keep);
        }
        if driver.file_exists(fal, identifier)? {
            let extension = match driver.file_info_by_identifier(fal, identifier, &["extension"]) {
                Ok(info) => crate::values::string_at(&info, "extension"),
                Err(error) if error.is(crate::class::INVALID_ARGUMENT) => String::new(),
                Err(error) => return Err(error),
            };
            if !self.is_allowed(&extension) {
                return Ok(FilterResult::Exclude);
            }
        }
        Ok(FilterResult::Keep)
    }

    /// `filter()`: the references (`<uid>` or `<table>_<uid>`) to files with an allowed extension;
    /// empty values and references to missing records are left out.
    pub fn filter(
        &self,
        fal: &Fal,
        references: &[typo3_php::Value],
        allowed: &str,
        disallowed: &str,
    ) -> Result<Vec<typo3_php::Value>, Error> {
        let mut filter = self.clone();
        if !allowed.is_empty() {
            filter.set_allowed_file_extensions(allowed);
        }
        if !disallowed.is_empty() {
            filter.set_disallowed_file_extensions(disallowed);
        }
        let mut clean = Vec::new();
        for reference in references {
            if !reference.to_bool() {
                continue;
            }
            let text = crate::values::string(reference);
            let uid = text
                .rsplit('_')
                .next()
                .map(|part| crate::values::int(&typo3_php::Value::from(part)))
                .unwrap_or(0);
            match crate::factory::get_file_reference_object(fal, uid, None, false) {
                Ok(reference_object) => {
                    if filter.is_allowed(&reference_object.original_file().extension()) {
                        clean.push(reference.clone());
                    }
                }
                Err(error) if error.is(crate::class::RESOURCE_DOES_NOT_EXIST) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(clean)
    }

    /// `isAllowed()`.
    pub fn is_allowed(&self, extension: &str) -> bool {
        let extension = extension.to_ascii_lowercase();
        let mut result = true;
        if let Some(allowed) = self
            .allowed_file_extensions
            .as_ref()
            .filter(|list| !list.is_empty())
            && !allowed.contains(&extension)
        {
            result = false;
        }
        if let Some(disallowed) = self
            .disallowed_file_extensions
            .as_ref()
            .filter(|list| !list.is_empty())
            && disallowed.contains(&extension)
        {
            result = false;
        }
        result
    }

    /// `setAllowedFileExtensions()` with a comma separated list.
    pub fn set_allowed_file_extensions(&mut self, list: &str) {
        self.allowed_file_extensions = lowercase_list(list);
    }

    /// `setDisallowedFileExtensions()` with a comma separated list.
    pub fn set_disallowed_file_extensions(&mut self, list: &str) {
        self.disallowed_file_extensions = lowercase_list(list);
    }

    /// `getFilteredFileExtensions()`: `allowedFileExtensions` or `disallowedFileExtensions`.
    pub fn filtered_file_extensions(&self) -> (&'static str, Vec<String>) {
        match (
            &self.allowed_file_extensions,
            &self.disallowed_file_extensions,
        ) {
            (allowed, None) => (
                "allowedFileExtensions",
                allowed.clone().unwrap_or_else(|| vec!["*".into()]),
            ),
            (None, Some(disallowed)) => ("disallowedFileExtensions", disallowed.clone()),
            (Some(allowed), Some(disallowed)) => (
                "allowedFileExtensions",
                allowed
                    .iter()
                    .filter(|extension| !disallowed.contains(extension))
                    .cloned()
                    .collect(),
            ),
        }
    }
}

/// `convertToLowercaseArray()` of a string.
fn lowercase_list(list: &str) -> Option<Vec<String>> {
    if list.is_empty() {
        return None;
    }
    Some(
        typo3_core::php::trim_explode(",", list, false)
            .into_iter()
            .map(|extension| extension.to_ascii_lowercase())
            .collect(),
    )
}
