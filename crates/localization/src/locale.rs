//! `TYPO3\CMS\Core\Localization\Locale`, with dependencies. Copied from `typo3-site`'s
//! dependency-free `Locale`, which should move here (or to `typo3-core`) eventually.

use std::fmt;

const RIGHT_TO_LEFT_LANGUAGE_CODES: [&str; 15] = [
    "ar", "arc", "arz", "ckb", "dv", "fa", "ha", "he", "khw", "ks", "ps", "sd", "ur", "uz-AF", "yi",
];

/// `Locale`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Locale {
    locale: String,
    language_code: String,
    language_script: Option<String>,
    country_code: Option<String>,
    code_set: Option<String>,
    charset_modifier: Option<String>,
    dependencies: Option<Vec<String>>,
}

fn normalize(locale: &str) -> String {
    if locale == "default" {
        "en".to_string()
    } else {
        locale.replace('_', "-")
    }
}

/// PHP truthiness of an optional string.
fn truthy(value: &Option<String>) -> Option<&str> {
    value.as_deref().filter(|v| !v.is_empty() && *v != "0")
}

fn ucfirst_lower(s: &str) -> String {
    let lower = s.to_ascii_lowercase();
    let mut chars = lower.chars();
    match chars.next() {
        Some(first) => first.to_ascii_uppercase().to_string() + chars.as_str(),
        None => String::new(),
    }
}

impl Default for Locale {
    fn default() -> Self {
        Self::new("en", None)
    }
}

impl Locale {
    /// `new Locale($locale, $dependencies)`; `None` means unresolved dependencies.
    pub fn new(locale: &str, dependencies: Option<Vec<String>>) -> Self {
        let mut locale = normalize(locale);
        let mut charset_modifier = None;
        let mut code_set = None;
        if let Some((rest, modifier)) = locale.split_once('@') {
            charset_modifier = Some(modifier.split('@').next().unwrap_or_default().to_string());
            locale = rest.to_string();
        }
        if let Some((rest, set)) = locale.split_once('.') {
            code_set = Some(set.split('.').next().unwrap_or_default().to_string());
            locale = rest.to_string();
        }
        if locale.eq_ignore_ascii_case("c") {
            code_set = Some("C".to_string());
            locale = "en".to_string();
        } else if locale.eq_ignore_ascii_case("posix") {
            code_set = Some("POSIX".to_string());
            locale = "en".to_string();
        }
        let (mut language_script, mut country_code) = (None, None);
        let language_code = match locale.split_once('-') {
            Some((language, tail)) => {
                if tail.contains('-') {
                    let mut parts = tail.split('-');
                    language_script = parts.next().map(str::to_string);
                    country_code = parts.next().map(str::to_string);
                } else if tail.len() == 4 {
                    language_script = Some(tail.to_string());
                } else {
                    country_code = Some(tail.to_string());
                }
                language_script = truthy(&language_script).map(ucfirst_lower);
                country_code = truthy(&country_code).map(str::to_ascii_uppercase);
                language.to_ascii_lowercase()
            }
            None => locale.to_ascii_lowercase(),
        };
        let mut name = language_code.clone();
        for part in [&language_script, &country_code].into_iter().flatten() {
            name.push('-');
            name.push_str(part);
        }
        Self {
            locale: name,
            language_code,
            language_script,
            country_code,
            code_set,
            charset_modifier,
            dependencies: dependencies
                .map(|dependencies| dependencies.iter().map(|d| normalize(d)).collect()),
        }
    }

    /// `getName()`, e.g. "de-CH".
    pub fn name(&self) -> &str {
        &self.locale
    }

    pub fn language_code(&self) -> &str {
        &self.language_code
    }

    pub fn language_script_code(&self) -> Option<&str> {
        self.language_script.as_deref()
    }

    pub fn country_code(&self) -> Option<&str> {
        self.country_code.as_deref()
    }

    pub fn posix_code_set(&self) -> Option<&str> {
        self.code_set.as_deref()
    }

    /// `isRightToLeftLanguageDirection()`.
    pub fn is_right_to_left(&self) -> bool {
        RIGHT_TO_LEFT_LANGUAGE_CODES.contains(&self.language_code.as_str())
            || RIGHT_TO_LEFT_LANGUAGE_CODES.contains(&self.locale.as_str())
    }

    /// `getDependencies()`.
    pub fn dependencies(&self) -> &[String] {
        self.dependencies.as_deref().unwrap_or_default()
    }

    /// `hasResolvedDependencies()`.
    pub fn has_resolved_dependencies(&self) -> bool {
        self.dependencies.is_some()
    }

    /// `posixFormatted()`, e.g. "de_CH.UTF-8".
    pub fn posix_formatted(&self) -> String {
        let modifier = truthy(&self.charset_modifier)
            .map(|m| format!("@{m}"))
            .unwrap_or_default();
        if let Some(code_set @ ("C" | "POSIX")) = self.code_set.as_deref() {
            return format!("{code_set}{modifier}");
        }
        let mut formatted = self.language_code.clone();
        if let Some(country) = truthy(&self.country_code) {
            formatted.push('_');
            formatted.push_str(country);
        }
        if let Some(code_set) = truthy(&self.code_set) {
            formatted.push('.');
            formatted.push_str(code_set);
        }
        formatted + &modifier
    }
}

impl fmt::Display for Locale {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.locale)
    }
}
