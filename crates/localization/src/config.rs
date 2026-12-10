//! The parts of `$GLOBALS['TYPO3_CONF_VARS']` the localization reads.

use typo3_php::Array;

/// `TYPO3_CONF_VARS['LANG']` and `TYPO3_CONF_VARS['SYS']['localization']['locales']`.
#[derive(Debug, Clone)]
pub struct Configuration {
    /// `LANG.format.priority`, a comma-separated list of file extensions; `None` when unset.
    pub format_priority: Option<String>,
    /// `LANG.requireApprovedLocalizations`.
    pub require_approved_localizations: bool,
    /// `LANG.resourceOverrides`: file reference or domain → list of override files, the same
    /// nested below a locale key for locale-specific overrides.
    pub resource_overrides: Array,
    /// `LANG.availableLocales`.
    pub available_locales: Vec<String>,
    /// `SYS.localization.locales.user`: locale key → name.
    pub user_locales: Vec<(String, String)>,
    /// `SYS.localization.locales.dependencies`: locale key → list of locales.
    pub locale_dependencies: Array,
}

impl Default for Configuration {
    /// The values of `DefaultConfiguration.php`.
    fn default() -> Self {
        Self {
            format_priority: Some("xlf".to_string()),
            require_approved_localizations: true,
            resource_overrides: Array::new(),
            available_locales: Vec::new(),
            user_locales: Vec::new(),
            locale_dependencies: Array::new(),
        }
    }
}
