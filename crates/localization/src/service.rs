//! `LanguageService` and `LanguageServiceFactory`.

use typo3_php::format::{FormatArguments, sprintf};
use typo3_php::standard::{array_is_list, array_replace_recursive, array_unique};
use typo3_php::{Array, Key, Value, Warnings, string};

use crate::factory::{LocaleArgument, Localization, labels_to_array};
use crate::{Error, Locale};

/// `LanguageService`: labels of one locale, with optional overrides per file (TypoScript
/// `_LOCAL_LANG`). Its caches live in the shared runtime cache of the [`Localization`].
pub struct LanguageService<'a> {
    localization: &'a Localization,
    /// `$lang`: the name of the locale.
    pub lang: String,
    locale: Locale,
    override_labels: Vec<(String, Array)>,
}

fn php_trim(s: &str) -> &str {
    let trimmed = string::trim(s.as_bytes());
    let start = trimmed.as_ptr() as usize - s.as_ptr() as usize;
    &s[start..start + trimmed.len()]
}

fn get<'v>(array: &'v Array, key: &str) -> Option<&'v Value> {
    array.get(&Key::from(key))
}

impl Localization {
    /// `LanguageServiceFactory::create()`: a locale without resolved dependencies (like the one
    /// of a site language) or a language key gets the dependencies `Locales` knows.
    /// `LocaleArgument::None`, which PHP does not accept here, means "en".
    pub fn create_language_service(&self, locale: LocaleArgument) -> LanguageService<'_> {
        let locale = match locale {
            LocaleArgument::Locale(locale) if locale.has_resolved_dependencies() => locale.clone(),
            LocaleArgument::Locale(locale) => self.locales.create_locale(locale.name(), None),
            LocaleArgument::Key(key) => self.locales.create_locale(key, None),
            LocaleArgument::None => self.locales.create_locale("en", None),
        };
        LanguageService {
            localization: self,
            lang: locale.name().to_string(),
            locale,
            override_labels: Vec::new(),
        }
    }

    /// `LanguageServiceFactory::createFromSiteLanguage()` with the locale of the site language.
    pub fn create_language_service_from_site_language(
        &self,
        locale: &Locale,
    ) -> LanguageService<'_> {
        self.create_language_service(LocaleArgument::Locale(locale))
    }

    /// `LanguageServiceFactory::createFromUserPreferences()` with the user's "lang" field.
    pub fn create_language_service_from_user_preferences(
        &self,
        lang: Option<&str>,
    ) -> LanguageService<'_> {
        let locale = self.locales.create_locale_from_user_preferences(lang);
        self.create_language_service(LocaleArgument::Locale(&locale))
    }
}

impl<'a> LanguageService<'a> {
    /// `LanguageServiceFactory::create('en')`.
    pub fn in_english(&self) -> LanguageService<'a> {
        let english = LocaleArgument::Key("en");
        self.localization.create_language_service(english)
    }

    pub fn locale(&self) -> &Locale {
        &self.locale
    }

    /// `getLLL()`.
    fn get_lll(&self, index: &str, labels: &Array, null_if_not_set: bool) -> Option<String> {
        let label = match get(labels, &self.lang) {
            Some(Value::Array(language)) => get(language, index).filter(|value| !value.is_null()),
            _ => None,
        };
        match label {
            Some(Value::String(text)) => Some(String::from_utf8_lossy(text).into_owned()),
            Some(Value::Array(forms)) => match forms.get(&Key::Int(0)) {
                Some(Value::String(text)) => Some(String::from_utf8_lossy(text).into_owned()),
                _ => {
                    self.localization.warn("Undefined array key 0");
                    None
                }
            },
            Some(_) => None,
            None if null_if_not_set => None,
            None => Some(String::new()),
        }
    }

    /// `sL()`: resolves "LLL:EXT:ext/…/file.xlf:key", "LLL:domain:key" and "domain:key";
    /// other strings are returned as they are, "LLL:" references without key as "".
    pub fn sl(&self, input: &str) -> Result<String, Error> {
        if input.is_empty() {
            return Ok(String::new());
        }
        let trimmed = php_trim(input);
        let has_lll_prefix = trimmed.starts_with("LLL:");
        let mut rest = if has_lll_prefix {
            &trimmed[4..]
        } else {
            trimmed
        };
        let mut extension_prefix = "";
        if php_trim(rest).starts_with("EXT:") {
            rest = &php_trim(rest)[4..];
            extension_prefix = "EXT:";
        }
        if let Some((file, key)) = php_trim(rest).split_once(':') {
            let file_reference = format!("{extension_prefix}{file}");
            let result = self
                .translate(key, &file_reference, &Array::new(), None)?
                .unwrap_or_default();
            if has_lll_prefix || !result.is_empty() {
                return Ok(result);
            }
            return Ok(input.to_string());
        }
        Ok(if has_lll_prefix {
            String::new()
        } else {
            input.to_string()
        })
    }

    /// `label()`: like `sL()` with arguments and a default, `None` for unknown labels.
    pub fn label(
        &self,
        reference: &str,
        arguments: &Array,
        default: Option<&str>,
    ) -> Result<Option<String>, Error> {
        let mut reference = php_trim(reference);
        if reference.is_empty() {
            return Ok(default.map(str::to_string));
        }
        reference = reference.strip_prefix("LLL:").unwrap_or(reference);
        let mut extension_prefix = "";
        if let Some(rest) = reference.strip_prefix("EXT:") {
            reference = rest;
            extension_prefix = "EXT:";
        }
        let Some((file, key)) = reference.split_once(':') else {
            return Ok(default.map(str::to_string));
        };
        self.translate(
            key,
            &format!("{extension_prefix}{file}"),
            arguments,
            default,
        )
    }

    /// `translate()`: the label `id` of a domain or file reference, formatted with `vsprintf()`
    /// for positional arguments; `None` when it is not found and there is no default.
    /// Named arguments are formatted as ICU MessageFormat (the subset [`crate::icu`] knows).
    pub fn translate(
        &self,
        id: &str,
        domain: &str,
        arguments: &Array,
        default: Option<&str>,
    ) -> Result<Option<String>, Error> {
        let cache_identifier = format!("{}_{domain}:{id}", self.locale.name());
        let cached = self
            .localization
            .state
            .borrow()
            .labels
            .get(&cache_identifier)
            .cloned();
        let result = match cached {
            Some(result) => Some(result),
            None => {
                if id.ends_with(".x-unused") {
                    self.localization.deprecate(format!(
                        "Label reference {id} in domain {domain} is deprecated."
                    ));
                }
                let mut labels = self.read_ll_file(domain)?;
                let overrides = self
                    .override_labels
                    .iter()
                    .find(|(file, _)| file == domain)
                    .map(|(_, labels)| labels.clone());
                if let Some(overrides) = &overrides {
                    labels = array_replace_recursive(&labels, overrides);
                }
                let mut result = self.get_lll(id, &labels, true);
                if result.is_none() {
                    result = self.get_lll(&format!("{id}.x-unused"), &labels, true);
                    if result.is_some() {
                        self.localization.deprecate(format!(
                            "Label reference {id} in domain {domain} is deprecated."
                        ));
                    }
                }
                if let Some(overrides) = &overrides
                    && matches!(get(overrides, id), Some(Value::String(s)) if s.is_empty())
                {
                    result = Some(String::new());
                }
                if let Some(result) = &result {
                    self.localization
                        .state
                        .borrow_mut()
                        .labels
                        .insert(cache_identifier, result.clone());
                }
                result
            }
        };
        let result = match result {
            Some(result) if !result.is_empty() => result,
            other => return Ok(default.map(str::to_string).or(other)),
        };
        if !arguments.is_empty() {
            if !array_is_list(arguments) {
                // formatIcuMessage(): the message itself where the pattern is invalid
                return Ok(Some(
                    crate::icu::format_message(self.locale.language_code(), &result, arguments)?
                        .unwrap_or(result),
                ));
            }
            let values: Vec<Value> = arguments.values().cloned().collect();
            let mut warnings = Vec::new();
            let formatted = sprintf(
                result.as_bytes(),
                &values,
                FormatArguments::Array,
                &mut Warnings(&mut warnings),
            );
            for warning in warnings {
                self.localization.warn(warning.message);
            }
            return match formatted {
                Ok(formatted) => Ok(Some(String::from_utf8_lossy(&formatted).into_owned())),
                Err(error) if error.class == typo3_php::Error::VALUE_ERROR => {
                    Err(Error::exception("ValueError", 1765396511, result))
                }
                Err(error) => Err(Error::Php(error)),
            };
        }
        Ok(Some(result))
    }

    /// `translateLabel()`: the label for `$lang` of an array of labels per language, a label
    /// reference, or the fallback.
    pub fn translate_label(&self, input: &Value, fallback: &str) -> Result<String, Error> {
        match input {
            Value::Array(labels) => match get(labels, &self.lang) {
                Some(value) if !value.is_null() => {
                    let mut warnings = Vec::new();
                    let text = typo3_php::php::to_string(value, &mut Warnings(&mut warnings))
                        .map_err(Error::Php)?;
                    self.sl(&String::from_utf8_lossy(&text))
                }
                _ => self.sl(fallback),
            },
            Value::String(text) => self.sl(&String::from_utf8_lossy(text)),
            _ => self.sl(fallback),
        }
    }

    /// `getLabelsFromResource()`: every label of the default language, translated.
    pub fn labels_from_resource(
        &self,
        file_reference_or_domain: &str,
    ) -> Result<Vec<(String, Option<String>)>, Error> {
        let labels = self.read_ll_file(file_reference_or_domain)?;
        let keys: Vec<String> = match get(&labels, "default") {
            Some(Value::Array(default)) => default
                .iter()
                .map(|(key, _)| match key {
                    Key::Int(i) => i.to_string(),
                    Key::String(s) => String::from_utf8_lossy(s).into_owned(),
                })
                .collect(),
            _ => Vec::new(),
        };
        Ok(keys
            .into_iter()
            .map(|key| {
                let label = self.get_lll(&key, &labels, false);
                (key, label)
            })
            .collect())
    }

    /// `readLLfile()`: the labels of the locale and of "default", cached per locale.
    fn read_ll_file(&self, file_reference_or_domain: &str) -> Result<Array, Error> {
        let cache_identifier = format!("{file_reference_or_domain}{}", self.locale.name());
        if let Some(labels) = self
            .localization
            .state
            .borrow()
            .label_files
            .get(&cache_identifier)
        {
            return Ok(labels.clone());
        }
        let main = self.localization.get_parsed_data(
            file_reference_or_domain,
            LocaleArgument::Locale(&self.locale),
            false,
        )?;
        let mut all = Array::new();
        all.insert(self.lang.as_str(), Value::Array(labels_to_array(&main)));
        if get(&all, "default").is_none() {
            let default = self.localization.get_parsed_data(
                file_reference_or_domain,
                LocaleArgument::Key("default"),
                false,
            )?;
            all.insert("default", Value::Array(labels_to_array(&default)));
        }
        self.localization
            .state
            .borrow_mut()
            .label_files
            .insert(cache_identifier, all.clone());
        Ok(all)
    }

    /// `overrideLabels()`: labels per language (like TypoScript `_LOCAL_LANG`) that take
    /// precedence over the file's labels of this locale and its dependencies.
    pub fn override_labels(&mut self, file_reference: &str, labels: &Array) {
        let english = get(labels, "en")
            .or_else(|| get(labels, "default"))
            .cloned()
            .unwrap_or(Value::Array(Array::new()));
        let mut local_language = Array::new();
        local_language.insert("en", english.clone());
        let main = self.lang.clone();
        if main.starts_with("en") && get(labels, &main).is_none() {
            local_language.insert(main.as_str(), english);
        }
        if main != "default" {
            let all: Array = std::iter::once(main.clone())
                .chain(self.locale.dependencies().iter().cloned())
                .map(|l| Value::String(l.into_bytes()))
                .collect();
            let languages: Vec<Value> = array_unique(&all).values().cloned().collect();
            for language in languages.iter().rev() {
                let Value::String(language) = language else {
                    continue;
                };
                if let Some(Value::Array(replacement)) = labels.get(&Key::from(language.as_slice()))
                {
                    let current = match get(&local_language, &main) {
                        Some(Value::Array(current)) => current.clone(),
                        _ => Array::new(),
                    };
                    local_language.insert(
                        main.as_str(),
                        Value::Array(array_replace_recursive(&current, replacement)),
                    );
                }
            }
        }
        match self
            .override_labels
            .iter_mut()
            .find(|(file, _)| file == file_reference)
        {
            Some((_, existing)) => *existing = local_language,
            None => self
                .override_labels
                .push((file_reference.to_string(), local_language)),
        }
    }
}
