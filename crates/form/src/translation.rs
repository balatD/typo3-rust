//! `Service\TranslationService`, as far as the backend uses it.

use typo3_extbase::{Error, Extbase, Result};
use typo3_fluid_typo3::php::{php_empty, value_to_string};
use typo3_localization::{LanguageService, LocaleArgument};
use typo3_php::{Array, Key, Value};

use crate::array::{flatten_plain, key_string, set_value_by_path};
use crate::class;

/// The label files of a configuration, the last one first.
pub(crate) struct Translator<'e> {
    extbase: &'e Extbase,
    files: Vec<String>,
}

/// `sortArrayWithIntegerKeysDescending()`.
pub(crate) fn sorted_files(files: &Array) -> Result<Vec<String>> {
    let mut entries: Vec<_> = files.iter().collect();
    if entries.iter().all(|(key, _)| matches!(key, Key::Int(_))) {
        entries.sort_by_key(|(key, _)| match key {
            Key::Int(index) => std::cmp::Reverse(*index),
            Key::String(_) => std::cmp::Reverse(0),
        });
    }
    let files = entries.into_iter().map(|(_, file)| value_to_string(file));
    Ok(files.collect::<std::result::Result<_, _>>()?)
}

/// The file and the key `translate()` looks up.
pub(crate) fn label_reference(key: &str, file: Option<&str>) -> Result<(String, String)> {
    let file = file.filter(|file| !php_empty(file));
    let key = match file {
        Some(file) => format!("{file}:{key}"),
        None => key.to_owned(),
    };
    let parts: Vec<&str> = key.split(':').collect();
    let part = |index: usize| parts.get(index).copied().unwrap_or_default();
    let (file, key) = if key.starts_with("LLL:") {
        (Some(format!("{}:{}", part(1), part(2))), part(3))
    } else if key.starts_with("EXT:") {
        (Some(format!("{}:{}", part(0), part(1))), part(2))
    } else if parts.len() == 2 {
        (Some(part(0).to_owned()), part(1))
    } else {
        (file.map(str::to_owned), key.as_str())
    };
    let Some(file) = file else {
        return Err(Error::new(
            typo3_php::Error::TYPE_ERROR,
            0,
            "TYPO3\\CMS\\Core\\Localization\\LanguageService::translate(): Argument #2 ($domain) must be of type string, null given",
        ));
    };
    Ok((file, key.to_owned()))
}

/// `translate()` without the labels TypoScript overrides, which only the frontend has.
fn translate(service: &LanguageService, key: &str, file: Option<&str>) -> Result<Option<String>> {
    let (file, key) = label_reference(key, file)?;
    Ok(service.translate(&key, &file, &Array::new(), None)?)
}

impl<'e> Translator<'e> {
    pub(crate) fn new(extbase: &'e Extbase, files: &Array) -> Result<Self> {
        if extbase.services().request().is_frontend() {
            return Err(Error::unsupported(concat!(
                class!("Service\\TranslationService"),
                " with the labels of the TypoScript of a page"
            )));
        }
        Ok(Self {
            extbase,
            files: sorted_files(files)?,
        })
    }

    fn with_service<T>(&self, action: impl FnOnce(&LanguageService) -> Result<T>) -> Result<T> {
        let fluid = self.extbase.services().fluid();
        action(&fluid.services().backend_language_service())
    }

    /// `translateSingleValue()`.
    pub(crate) fn value(&self, value: &Value) -> Result<Value> {
        self.with_service(|service| self.value_with(service, value))
    }

    fn value_with(&self, service: &LanguageService, value: &Value) -> Result<Value> {
        let key = value_to_string(value)?;
        if self.files.is_empty() {
            let label = translate(service, &key, None)?;
            return Ok(label.map_or_else(|| value.clone(), Value::from));
        }
        for file in &self.files {
            let label = translate(service, &key, Some(file))?;
            if let Some(label) = label.filter(|label| !php_empty(label)) {
                return Ok(label.into());
            }
        }
        Ok(value.clone())
    }

    /// `translateValuesRecursive()`.
    pub(crate) fn values(&self, array: &Array) -> Result<Array> {
        self.with_service(|service| self.values_with(service, array))
    }

    fn values_with(&self, service: &LanguageService, array: &Array) -> Result<Array> {
        let entries = array.iter().map(|(key, value)| {
            let value = match value {
                Value::Array(nested) => self.values_with(service, nested)?.into(),
                value => self.value_with(service, value)?,
            };
            Ok((key.clone(), value))
        });
        entries.collect::<Result<Vec<_>>>().map(Array::from_iter)
    }

    /// `translateFormEditorDefinitions()`: the values of options stay.
    pub(crate) fn editor_definitions(&self, array: &Array) -> Result<Array> {
        self.with_service(|service| self.definitions_with(service, array))
    }

    fn definitions_with(&self, service: &LanguageService, array: &Array) -> Result<Array> {
        let mut result = array.clone();
        for (key, value) in array.iter() {
            let translated = match value {
                Value::Array(options) if key_string(key) == "selectOptions" => {
                    let mut translated = options.clone();
                    for (option_key, option) in options.iter() {
                        let Value::Array(option) = option else {
                            continue;
                        };
                        let mut entry = self.definitions_with(service, option)?;
                        if let Some(value) = crate::array::isset(option, "value") {
                            entry.insert("value", value.clone());
                        }
                        translated.insert(option_key.clone(), entry);
                    }
                    translated.into()
                }
                Value::Array(nested) => self.definitions_with(service, nested)?.into(),
                value => self.value_with(service, value)?,
            };
            result.insert(key.clone(), translated);
        }
        Ok(result)
    }

    /// `translateFormEngineFinisherOptions()`.
    pub(crate) fn finisher_options(&self, elements: &Array) -> Result<Array> {
        const PATTERN: &[u8] = br"/\.label$|\.description$|\.config\.placeholder$|\.title$|\.items\.\d+\.0$|\.config\.itemGroups\.[^.]+$/";
        let mut result = elements.clone();
        for (path, value) in flatten_plain(elements).iter() {
            let path = key_string(path);
            if let Ok(Some(_)) = typo3_php::pcre::preg_match(PATTERN, path.as_bytes()) {
                set_value_by_path(&mut result, &path, self.value(value)?)?;
            }
        }
        Ok(result)
    }

    /// `translateToAllBackendLanguages()`: the labels by language.
    pub(crate) fn all_languages(&self, key: &str) -> Result<Array> {
        let fluid = self.extbase.services().fluid();
        let localization = &fluid.services().localization;
        let mut labels = Array::new();
        for language in localization.locales.active_languages() {
            let service = localization.create_language_service(LocaleArgument::Key(&language));
            let mut result = key.to_owned();
            for file in &self.files {
                let label = translate(&service, key, Some(file))?;
                if let Some(label) = label.filter(|label| label != key) {
                    result = label;
                    break;
                }
            }
            labels.insert(language, result);
        }
        Ok(labels)
    }
}
