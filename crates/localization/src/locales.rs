//! `TYPO3\CMS\Core\Localization\Locales` without the system locale functions
//! (`setSystemLocaleFromSiteLanguage()`, `getAllSystemLocales()`).

use indexmap::IndexMap;
use typo3_core::Environment;
use typo3_php::{Array, Key, Value, Warnings, compare, operators, standard};

use crate::Locale;
use crate::config::Configuration;
use crate::util::trim_explode;

const LANGUAGES: [(&str, &str); 65] = [
    ("en", "English"),
    ("af", "Afrikaans"),
    ("ar", "Arabic"),
    ("bs", "Bosnian"),
    ("bg", "Bulgarian"),
    ("ca", "Catalan"),
    ("ch", "Chinese (Simple)"),
    ("cs", "Czech"),
    ("cy", "Welsh"),
    ("da", "Danish"),
    ("de", "German"),
    ("el", "Greek"),
    ("eo", "Esperanto"),
    ("es", "Spanish"),
    ("et", "Estonian"),
    ("eu", "Basque"),
    ("fa", "Persian"),
    ("fi", "Finnish"),
    ("fo", "Faroese"),
    ("fr", "French"),
    ("fr_CA", "French (Canada)"),
    ("ga", "Irish Gaelic"),
    ("gd", "Scottish Gaelic"),
    ("gl", "Galician"),
    ("he", "Hebrew"),
    ("hi", "Hindi"),
    ("hr", "Croatian"),
    ("hu", "Hungarian"),
    ("is", "Icelandic"),
    ("it", "Italian"),
    ("ja", "Japanese"),
    ("ka", "Georgian"),
    ("kl", "Greenlandic"),
    ("km", "Khmer"),
    ("ko", "Korean"),
    ("lb", "Luxembourgish"),
    ("lo", "Lao"),
    ("lt", "Lithuanian"),
    ("lv", "Latvian"),
    ("mi", "Maori"),
    ("mk", "Macedonian"),
    ("ms", "Malay"),
    ("mt", "Maltese"),
    ("nl", "Dutch"),
    ("no", "Norwegian"),
    ("pl", "Polish"),
    ("pt", "Portuguese"),
    ("pt_BR", "Brazilian Portuguese"),
    ("ro", "Romanian"),
    ("ru", "Russian"),
    ("rw", "Kinyarwanda"),
    ("sk", "Slovak"),
    ("sl", "Slovenian"),
    ("sn", "Shona (Bantu)"),
    ("sq", "Albanian"),
    ("sr", "Serbian"),
    ("sv", "Swedish"),
    ("th", "Thai"),
    ("tr", "Turkish"),
    ("uk", "Ukrainian"),
    ("vi", "Vietnamese"),
    ("zh", "Chinese (Traditional)"),
    ("zh_CN", "Chinese (Simplified)"),
    ("zh_HK", "Chinese (Simplified Hong Kong)"),
    ("zh_Hans_CN", "Chinese (Simplified Han)"),
];

/// `Locales`: the supported languages and their dependencies.
#[derive(Debug, Clone)]
pub struct Locales {
    languages: IndexMap<String, String>,
    dependencies: Array,
    available_locales: Vec<String>,
}

fn strings(value: &Value) -> Vec<String> {
    match value {
        Value::Array(array) => array
            .values()
            .filter_map(|value| match value {
                Value::String(s) => Some(String::from_utf8_lossy(s).into_owned()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

impl Locales {
    pub fn new(configuration: &Configuration) -> Self {
        let mut languages: IndexMap<String, String> = LANGUAGES
            .iter()
            .map(|(key, name)| (key.to_string(), name.to_string()))
            .collect();
        for (locale, name) in &configuration.user_locales {
            // Integer-like keys are integers in PHP and skipped by `is_string()`.
            if locale.is_empty() || matches!(Key::from(locale.as_str()), Key::Int(_)) {
                continue;
            }
            languages
                .entry(locale.clone())
                .or_insert_with(|| name.clone());
        }
        let defaults: Array = [(
            "lb",
            Value::Array([Value::String(b"de".to_vec())].into_iter().collect()),
        )]
        .into_iter()
        .collect();
        Self {
            languages,
            dependencies: standard::array_replace_recursive(
                &defaults,
                &configuration.locale_dependencies,
            ),
            available_locales: configuration.available_locales.clone(),
        }
    }

    /// `createLocale()`.
    pub fn create_locale(
        &self,
        locale_key: &str,
        alternative_dependencies: Option<Vec<String>>,
    ) -> Locale {
        let sanitized = match locale_key.find('.') {
            Some(position) if position > 0 => &locale_key[..position],
            _ => locale_key,
        };
        if locale_key == "en" || self.is_valid_language_key(sanitized) {
            return Locale::new(
                locale_key,
                Some(
                    alternative_dependencies.unwrap_or_else(|| self.locale_dependencies(sanitized)),
                ),
            );
        }
        Locale::default()
    }

    /// `createLocaleFromUserPreferences()` with the user's "lang" field.
    pub fn create_locale_from_user_preferences(&self, lang: Option<&str>) -> Locale {
        match lang {
            Some(lang) if !lang.is_empty() && lang != "0" => self.create_locale(lang, None),
            _ => self.create_locale("en", None),
        }
    }

    /// `getLocales()`.
    pub fn locales(&self) -> Vec<&str> {
        self.languages.keys().map(String::as_str).collect()
    }

    /// `getLanguages()`.
    pub fn languages(&self) -> &IndexMap<String, String> {
        &self.languages
    }

    /// `isValidLanguageKey()`.
    pub fn is_valid_language_key(&self, locale: &str) -> bool {
        if locale == "en" || locale == "default" || self.languages.contains_key(locale) {
            return true;
        }
        if let Some((base, _)) = locale.split_once('_') {
            return self.is_valid_language_key(base);
        }
        if let Some((base, _)) = locale.split_once('-') {
            return self.is_valid_language_key(base);
        }
        false
    }

    /// `getActiveLanguages()`.
    pub fn active_languages(&self) -> Vec<String> {
        std::iter::once("en".to_string())
            .chain(
                self.available_locales
                    .iter()
                    .filter(|locale| !locale.is_empty() && *locale != "0")
                    .cloned(),
            )
            .collect()
    }

    /// `isLanguageKeyAvailable()`; `in_array()` compares loosely.
    pub fn is_language_key_available(
        &self,
        environment: &Environment,
        labels_path: &str,
        language_key: &str,
    ) -> bool {
        let key = Value::String(language_key.as_bytes().to_vec());
        let mut warnings = Vec::new();
        self.active_languages().iter().any(|active| {
            compare::equals(
                &key,
                &Value::String(active.as_bytes().to_vec()),
                &mut Warnings(&mut warnings),
            )
        }) || environment.is_dir(&format!("{labels_path}/{language_key}"))
    }

    /// `getLocaleDependencies()`.
    pub fn locale_dependencies(&self, locale: &str) -> Vec<String> {
        let mut dependencies = Vec::new();
        if let Some(defined) = self.dependencies.get(&Key::from(locale)) {
            dependencies = strings(defined);
            for dependency in dependencies.clone() {
                if self
                    .dependencies
                    .get(&Key::from(dependency.as_str()))
                    .is_some()
                {
                    dependencies.extend(self.locale_dependencies(&dependency));
                }
            }
        }
        if dependencies.is_empty()
            && let Some((language, _)) = locale.split_once('_').or_else(|| locale.split_once('-'))
            && language != "en"
        {
            dependencies.push(language.to_string());
            dependencies.extend(self.locale_dependencies(language));
        }
        let mut unique: Vec<String> = Vec::new();
        for dependency in dependencies {
            if !unique.contains(&dependency) {
                unique.push(dependency);
            }
        }
        unique
    }

    /// `getPreferredClientLanguage()` for an Accept-Language header.
    pub fn preferred_client_language(&self, language_codes: &str) -> String {
        let known: Vec<String> = self
            .languages
            .keys()
            .map(|locale| locale.replace('_', "-"))
            .collect();
        let mut preferred: IndexMap<String, f64> = IndexMap::new();
        for language in trim_explode(",", language_codes) {
            let (language, quality) = match language.split_once(";q=") {
                Some((language, rest)) => {
                    let quality =
                        Value::String(rest.split(";q=").next().unwrap_or("").as_bytes().to_vec());
                    (
                        language.to_string(),
                        operators::to_float(&quality, &mut Warnings(&mut Vec::new())),
                    )
                }
                None => (language, 1.0),
            };
            preferred.insert(language, quality);
        }
        let mut sorted: Vec<(String, f64)> = preferred.into_iter().collect();
        sorted.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        let mut selected = "en".to_string();
        for (language, _) in sorted {
            if known.contains(&language) {
                selected = language;
                break;
            }
            let base = language.split('-').next().unwrap_or("").to_string();
            if known.contains(&base) {
                selected = base;
                break;
            }
        }
        selected.replace('-', "_")
    }
}
