//! `SiteConfiguration` (reading `config/sites/*/`), `SiteSettingsFactory`, the `Site` and
//! `SiteLanguage` entities and the configuration-based lookups of `SiteFinder`.

use indexmap::IndexMap;
use typo3_typoscript::include_tree::{SiteSet, SiteTypoScript};

use crate::locale::Locale;
use crate::set::{InvalidSet, SetError, SetRegistry};
use crate::settings::{SiteSettings, SiteSettingsProvider, resolve_settings};
use crate::uri::Uri;
use crate::value::{Array, Key, Value, array_merge, replace_and_append_scalar_values_recursive};
use crate::yaml_loader::{
    ALLOW_EMPTY_FILE, PROCESS_IMPORTS, PROCESS_PLACEHOLDERS, RETHROW_IMPORT_EXCEPTIONS,
    UNEXPECTED_VALUE_EXCEPTION, YAML_FILE_LOADING_EXCEPTION, YAML_PARSE_EXCEPTION, YamlFileLoader,
};
use crate::{Context, Error};

pub const INVALID_SITE_CONFIGURATION_EXCEPTION: &str =
    "TYPO3\\CMS\\Core\\Exception\\InvalidSiteConfigurationException";
const YAML_PLACEHOLDER_EXCEPTION: &str =
    "TYPO3\\CMS\\Core\\Configuration\\Loader\\Exception\\YamlPlaceholderException";

/// Why evaluating a base variant condition failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConditionError {
    /// A `SyntaxError`, which upstream ignores.
    Syntax,
    /// Any other exception, which invalidates the site.
    Other(Error),
}

/// Evaluates a base variant condition in the "site" ExpressionLanguage context
/// (`new Resolver('site', [])`).
pub type ConditionEvaluator<'a> = &'a mut dyn FnMut(&str) -> Result<bool, ConditionError>;

/// A failure while turning a configuration into a `Site`: the cause as upstream records
/// it and, for `InvalidSiteConfigurationException`, the offending option.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiteError {
    pub cause: Error,
    pub field: Option<String>,
}

impl From<Error> for SiteError {
    fn from(cause: Error) -> Self {
        Self { cause, field: None }
    }
}

fn invalid_configuration(
    code: i64,
    message: String,
    field: String,
    previous: Option<Error>,
) -> SiteError {
    SiteError {
        cause: previous
            .unwrap_or_else(|| Error::new(INVALID_SITE_CONFIGURATION_EXCEPTION, code, message)),
        field: Some(field),
    }
}

/// `SiteLanguage`.
#[derive(Debug, Clone, PartialEq)]
pub struct SiteLanguage {
    pub language_id: i64,
    pub locale: Locale,
    pub base: Uri,
    pub title: String,
    pub navigation_title: String,
    pub website_title: String,
    pub flag_identifier: String,
    pub hreflang: String,
    pub typo3_language: String,
    pub fallback_type: String,
    pub fallback_language_ids: Vec<i64>,
    pub enabled: bool,
    /// The configuration the language was created from.
    pub configuration: Array,
}

impl SiteLanguage {
    pub fn new(language_id: i64, locale: &str, base: Uri, configuration: Array) -> Self {
        let non_empty = |name: &str| {
            configuration
                .get(name)
                .filter(|value| value.truthy())
                .map(Value::to_php_string)
        };
        let fallback_language_ids = match configuration
            .get("fallbacks")
            .filter(|value| !value.is_null())
        {
            Some(Value::String(fallbacks)) if fallbacks.is_empty() => Vec::new(),
            Some(Value::String(fallbacks)) => fallbacks
                .split(',')
                .map(crate::value::string_to_int)
                .collect(),
            Some(Value::Array(fallbacks)) => fallbacks.values().map(Value::to_int).collect(),
            Some(value) => vec![value.to_int()],
            None => Vec::new(),
        };
        Self {
            language_id,
            locale: Locale::new(locale),
            base,
            title: non_empty("title").unwrap_or_else(|| "Default".to_string()),
            navigation_title: non_empty("navigationTitle").unwrap_or_default(),
            website_title: non_empty("websiteTitle").unwrap_or_default(),
            flag_identifier: non_empty("flag").unwrap_or_default(),
            hreflang: non_empty("hreflang").unwrap_or_default(),
            typo3_language: non_empty("typo3Language").unwrap_or_default(),
            fallback_type: non_empty("fallbackType").unwrap_or_else(|| "strict".to_string()),
            fallback_language_ids,
            enabled: configuration
                .get("enabled")
                .filter(|value| !value.is_null())
                .is_none_or(Value::truthy),
            configuration,
        }
    }

    /// `getNavigationTitle()`.
    pub fn navigation_title(&self) -> &str {
        if self.navigation_title.is_empty() || self.navigation_title == "0" {
            &self.title
        } else {
            &self.navigation_title
        }
    }

    /// `getHreflang()`.
    pub fn hreflang(&self) -> String {
        if self.hreflang.is_empty() || self.hreflang == "0" {
            self.locale.name().to_string()
        } else {
            self.hreflang.clone()
        }
    }

    /// `getTypo3Language()`.
    pub fn typo3_language(&self) -> String {
        if !self.typo3_language.is_empty() {
            return self.typo3_language.clone();
        }
        let mut language = self.locale.language_code().to_string();
        if let Some(country) = self.locale.country_code() {
            language.push('_');
            language.push_str(country);
        }
        language
    }

    /// `toArray()`.
    pub fn to_array(&self) -> Array {
        let fallbacks = Array::list(self.fallback_language_ids.iter().map(|id| Value::Int(*id)));
        let values: Array = [
            ("languageId", Value::Int(self.language_id)),
            ("locale", Value::String(self.locale.posix_formatted())),
            ("base", Value::String(self.base.to_string())),
            ("title", Value::String(self.title.clone())),
            ("websiteTitle", Value::String(self.website_title.clone())),
            (
                "navigationTitle",
                Value::String(self.navigation_title().to_string()),
            ),
            ("hreflang", Value::String(self.hreflang())),
            ("typo3Language", Value::String(self.typo3_language())),
            (
                "flagIdentifier",
                Value::String(self.flag_identifier.clone()),
            ),
            ("fallbackType", Value::String(self.fallback_type.clone())),
            ("enabled", Value::Bool(self.enabled)),
            ("fallbackLanguageIds", Value::Array(fallbacks)),
        ]
        .into_iter()
        .map(|(key, value)| (Key::from(key), value))
        .collect();
        array_merge(&self.configuration, &values)
    }
}

/// `SiteTypoScript`: the site's `setup.typoscript` / `constants.typoscript`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SiteTypoScriptFiles {
    pub setup: Option<String>,
    pub constants: Option<String>,
}

/// `Site`.
#[derive(Debug, Clone, PartialEq)]
pub struct Site {
    pub identifier: String,
    pub root_page_id: i64,
    pub base: Uri,
    /// `getConfiguration()`: the configuration with the settings tree under "settings".
    pub configuration: Array,
    pub raw_configuration: Array,
    /// All languages by id, disabled ones included (`getAllLanguages()`).
    pub languages: IndexMap<i64, SiteLanguage>,
    pub sets: Vec<String>,
    pub invalid_sets: IndexMap<String, InvalidSet>,
    pub error_handlers: IndexMap<i64, Array>,
    pub settings: SiteSettings,
    pub typoscript: Option<SiteTypoScriptFiles>,
    /// `getTSconfig()?->pageTSconfig`.
    pub page_tsconfig: Option<String>,
}

/// `sanitizeBaseUrl()`.
fn sanitize_base_url(base: &str) -> String {
    if !base.is_empty() && base != "0" && !base.contains("//") && !base.starts_with('/') {
        if base.contains('.') {
            format!("//{base}")
        } else {
            format!("/{base}")
        }
    } else {
        base.to_string()
    }
}

/// A `string` parameter under strict types.
fn string_argument(value: Option<&Value>, function: &str) -> Result<String, SiteError> {
    match value {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(string)) => Ok(string.clone()),
        Some(value) => Err(Error::type_error(format!(
            "TYPO3\\CMS\\Core\\Site\\Entity\\Site::{function}(): Argument #1 ($baseUrl) must be of type string, {} given",
            php_type_name(value)
        ))
        .into()),
    }
}

/// Type names in `TypeError` messages.
fn php_type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Int(_) => "int",
        Value::Float(_) => "float",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "stdClass",
    }
}

impl Site {
    /// `new Site(...)`; `evaluate` decides base variant conditions.
    pub fn new(
        identifier: &str,
        root_page_id: i64,
        configuration: Array,
        settings: Option<SiteSettings>,
        typoscript: Option<SiteTypoScriptFiles>,
        page_tsconfig: Option<String>,
        evaluate: ConditionEvaluator<'_>,
    ) -> Result<Self, SiteError> {
        let settings = match settings {
            Some(settings) => settings,
            None => SiteSettings::from_settings_tree(
                configuration
                    .get("settings")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default(),
            ),
        };
        let raw_configuration = configuration.clone();
        let mut configuration = configuration;
        configuration.insert("settings", Value::Array(settings.all().clone()));
        let site_configuration = configuration.clone();
        let languages = match configuration
            .get("languages")
            .filter(|value| value.truthy())
        {
            Some(languages) => languages.clone(),
            None => {
                let mut default = Array::new();
                default.insert("languageId", Value::Int(0));
                default.insert("title", Value::from("Default"));
                default.insert("navigationTitle", Value::from(""));
                default.insert("flag", Value::from("us"));
                default.insert("locale", Value::from("en_US.UTF-8"));
                Value::Array(Array::from_iter([(Key::Int(0), Value::Array(default))]))
            }
        };
        let base_url = resolve_base_with_variants(
            string_argument(configuration.get("base"), "resolveBaseWithVariants")?,
            configuration.get("baseVariants"),
            evaluate,
        )?;
        let base = create_base_uri(&base_url, &configuration, "")?;
        let sets = match configuration.get("dependencies") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(dependencies)) => {
                dependencies.values().map(Value::to_php_string).collect()
            }
            Some(value) => {
                return Err(Error::type_error(format!(
                    "Cannot assign {} to property TYPO3\\CMS\\Core\\Site\\Entity\\Site::$sets of type array",
                    php_type_name(value)
                ))
                .into());
            }
        };
        let mut site_languages = IndexMap::new();
        for (index, language) in languages.as_array().cloned().unwrap_or_default() {
            let mut language = language.as_array().cloned().unwrap_or_default();
            let language_id = language.get("languageId").map_or(0, Value::to_int);
            let path = format!("languages.{}.", index.to_php_string());
            let language_base = if language.get("base").is_some_and(Value::truthy) {
                let resolved = resolve_base_with_variants(
                    string_argument(language.get("base"), "resolveBaseWithVariants")?,
                    language.get("baseVariants"),
                    evaluate,
                )?;
                let mut uri = create_base_uri(&resolved, &language, &path)?;
                if uri.scheme.is_empty() && uri.host.is_empty() {
                    let combined = format!(
                        "{}/{}",
                        base.to_string().trim_end_matches('/'),
                        uri.to_string().trim_start_matches('/')
                    );
                    uri = create_base_uri(&combined, &language, &path)?;
                }
                uri
            } else {
                Uri::parse(&sanitize_base_url(&format!(
                    "{}/",
                    base.to_string().trim_end_matches('/')
                )))?
            };
            let Some(Value::String(locale)) = language.get("locale").cloned() else {
                return Err(invalid_configuration(
                    1792506653,
                    format!(
                        "Language {language_id} of site \"{identifier}\" has no locale configured."
                    ),
                    format!("{path}locale"),
                    None,
                ));
            };
            if let Some(flag) = language
                .get("flag")
                .filter(|flag| flag.truthy())
                .map(Value::to_php_string)
            {
                if flag == "global" {
                    language.insert("flag", Value::from("flags-multiple"));
                } else if flag != "empty-empty" {
                    language.insert("flag", Value::String(format!("flags-{flag}")));
                }
            }
            site_languages.insert(
                language_id,
                SiteLanguage::new(language_id, &locale, language_base, language),
            );
        }
        let mut error_handlers = IndexMap::new();
        if let Some(Value::Array(handlers)) = configuration.get("errorHandling") {
            for handler in handlers.values() {
                let mut handler = handler.as_array().cloned().unwrap_or_default();
                let code = handler.remove("errorCode").map_or(0, |code| code.to_int());
                error_handlers.insert(code, handler);
            }
        }
        Ok(Self {
            identifier: identifier.to_string(),
            root_page_id,
            base,
            configuration: site_configuration,
            raw_configuration,
            languages: site_languages,
            sets,
            invalid_sets: IndexMap::new(),
            error_handlers,
            settings,
            typoscript,
            page_tsconfig,
        })
    }

    /// `getLanguages()`: enabled languages.
    pub fn enabled_languages(&self) -> impl Iterator<Item = &SiteLanguage> {
        self.languages.values().filter(|language| language.enabled)
    }

    pub fn language_by_id(&self, language_id: i64) -> Result<&SiteLanguage, Error> {
        self.languages.get(&language_id).ok_or_else(|| {
            Error::new(
                "InvalidArgumentException",
                1522960188,
                format!(
                    "Language {language_id} does not exist on site {}.",
                    self.identifier
                ),
            )
        })
    }

    /// `getDefaultLanguage()`: language 0, else the first one.
    pub fn default_language(&self) -> Option<&SiteLanguage> {
        self.languages
            .get(&0)
            .or_else(|| self.languages.values().next())
    }

    /// `isTypoScriptRoot()`.
    pub fn is_typoscript_root(&self) -> bool {
        !self.sets.is_empty() || self.typoscript.is_some() || self.page_tsconfig.is_some()
    }

    /// What the TypoScript include tree needs of this site.
    pub fn typoscript_site(&self, registry: &SetRegistry) -> SiteTypoScript {
        SiteTypoScript {
            identifier: self.identifier.clone(),
            website_title: self
                .configuration
                .get("websiteTitle")
                .map(Value::to_php_string)
                .unwrap_or_default(),
            is_typoscript_root: self.is_typoscript_root(),
            sets: registry
                .get_sets(&self.sets)
                .into_iter()
                .map(|set| SiteSet {
                    name: set.name.clone(),
                    typoscript: set.typoscript.clone(),
                })
                .collect(),
            settings: self
                .settings
                .all_flat()
                .iter()
                .map(|(key, value)| (key.to_php_string(), value.to_php_string()))
                .collect(),
            constants: self
                .typoscript
                .as_ref()
                .and_then(|typoscript| typoscript.constants.clone()),
            setup: self
                .typoscript
                .as_ref()
                .and_then(|typoscript| typoscript.setup.clone()),
        }
    }
}

/// `resolveBaseWithVariants()`: the base of the first variant whose condition matches.
fn resolve_base_with_variants(
    base_url: String,
    base_variants: Option<&Value>,
    evaluate: ConditionEvaluator<'_>,
) -> Result<String, SiteError> {
    let variants = match base_variants {
        None | Some(Value::Null) => return Ok(base_url),
        Some(Value::Array(variants)) => variants,
        Some(value) => {
            return Err(Error::type_error(format!(
                "TYPO3\\CMS\\Core\\Site\\Entity\\Site::resolveBaseWithVariants(): Argument #2 ($baseVariants) must be of type ?array, {} given",
                php_type_name(value)
            ))
            .into());
        }
    };
    for variant in variants.values() {
        let condition = variant
            .get("condition")
            .map(Value::to_php_string)
            .unwrap_or_default();
        match evaluate(&condition) {
            Ok(true) => {
                return match variant.get("base") {
                    Some(Value::String(base)) => Ok(base.clone()),
                    value => string_argument(value, "createBaseUri"),
                };
            }
            Ok(false) | Err(ConditionError::Syntax) => {}
            Err(ConditionError::Other(error)) => return Err(error.into()),
        }
    }
    Ok(base_url)
}

/// `createBaseUri()`.
fn create_base_uri(base: &str, configuration: &Array, prefix: &str) -> Result<Uri, SiteError> {
    Uri::parse(&sanitize_base_url(base)).map_err(|error| {
        invalid_configuration(
            1792506652,
            error.message.clone(),
            format!("{prefix}{}", base_configuration_path(base, configuration)),
            Some(error),
        )
    })
}

/// `resolveBaseConfigurationPath()`.
fn base_configuration_path(base: &str, configuration: &Array) -> String {
    let configured = configuration
        .get("base")
        .filter(|value| !value.is_null())
        .cloned();
    if configured.unwrap_or_else(|| Value::from("")) != Value::String(base.to_string())
        && let Some(Value::Array(variants)) = configuration.get("baseVariants")
    {
        for (index, variant) in variants.iter() {
            if variant.get("base") == Some(&Value::String(base.to_string())) {
                return format!("baseVariants.{}.base", index.to_php_string());
            }
        }
    }
    "base".to_string()
}

/// An entry of `getInvalidSites()`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidSite {
    pub identifier: String,
    pub root_page_id: Option<i64>,
    /// Class of the cause.
    pub r#type: String,
    pub code: i64,
    pub message: String,
    pub field: Option<String>,
}

impl InvalidSite {
    fn new(identifier: &str, root_page_id: Option<i64>, error: SiteError) -> Self {
        Self {
            identifier: identifier.to_string(),
            root_page_id,
            r#type: error.cause.class.to_string(),
            code: error.cause.code,
            message: error.cause.message,
            field: error.field,
        }
    }
}

/// The sites of an instance, as `SiteConfiguration::getSitesForValidation()` resolves them.
#[derive(Debug, Clone, Default)]
pub struct Sites {
    pub sites: IndexMap<String, Site>,
    pub invalid_sites: IndexMap<String, InvalidSite>,
}

impl Sites {
    /// `SiteFinder::getSiteByIdentifier()`.
    pub fn by_identifier(&self, identifier: &str) -> Result<&Site, Error> {
        self.sites.get(identifier).ok_or_else(|| {
            Error::new(
                "TYPO3\\CMS\\Core\\Exception\\SiteNotFoundException",
                1521716628,
                format!("No site found for identifier {identifier}"),
            )
        })
    }

    /// `SiteFinder::getSiteByRootPageId()`; the last site with that root page wins.
    pub fn by_root_page_id(&self, root_page_id: i64) -> Result<&Site, Error> {
        self.sites
            .values()
            .rev()
            .find(|site| site.root_page_id == root_page_id)
            .ok_or_else(|| {
                Error::new(
                    "TYPO3\\CMS\\Core\\Exception\\SiteNotFoundException",
                    1521668882,
                    format!("No site found for root page id {root_page_id}"),
                )
            })
    }

    /// `SiteFinder::getSiteByPageId()` with the root line (page uids, starting at the page)
    /// given by the caller.
    pub fn by_page_id(&self, page_id: i64, root_line: &[i64]) -> Result<&Site, Error> {
        let root_line = if page_id == 0 { &[][..] } else { root_line };
        for uid in root_line {
            if let Ok(site) = self.by_root_page_id(*uid) {
                return Ok(site);
            }
            if let Some(invalid) = self
                .invalid_sites
                .values()
                .rev()
                .find(|site| site.root_page_id == Some(*uid))
            {
                return Err(Error::new(
                    "TYPO3\\CMS\\Core\\Exception\\SiteNotFoundException",
                    1792566786,
                    format!(
                        "Site \"{}\" of page {page_id} is invalid",
                        invalid.identifier
                    ),
                ));
            }
        }
        Err(Error::new(
            "TYPO3\\CMS\\Core\\Exception\\SiteNotFoundException",
            1521716622,
            format!("No site found in root line of page {page_id}"),
        ))
    }
}

/// `SiteConfiguration` with `SiteSettingsFactory`, without caches.
pub struct SiteConfiguration<'a> {
    pub context: &'a Context,
    pub registry: &'a SetRegistry,
}

impl SiteConfiguration<'_> {
    pub(crate) fn loader(&self) -> YamlFileLoader<'_> {
        YamlFileLoader {
            context: self.context,
        }
    }

    fn site_file(&self, identifier: &str, file_name: &str) -> String {
        format!("{}/{identifier}/{file_name}", self.context.sites_path)
    }

    /// Site directories with a `config.yaml`, sorted like `glob()` sorts them.
    pub fn site_identifiers(&self) -> Vec<String> {
        let environment = &self.context.environment;
        let mut identifiers: Vec<String> = environment
            .scandir(&self.context.sites_path)
            .into_iter()
            .filter(|entry| !entry.starts_with('.'))
            .filter(|entry| environment.is_dir(&format!("{}/{entry}", self.context.sites_path)))
            .filter(|entry| environment.is_file(&self.site_file(entry, "config.yaml")))
            .collect();
        identifiers.sort();
        identifiers
    }

    /// `load()`: the configuration as written, imports processed, placeholders kept.
    pub fn load(&self, identifier: &str) -> Result<Array, Error> {
        self.loader()
            .load(&self.site_file(identifier, "config.yaml"), PROCESS_IMPORTS)
    }

    /// `resolveAllExistingSitesRaw()`: the sites with the settings of their `config.yaml` only,
    /// without those that are not valid.
    pub fn resolve_raw(
        &self,
        evaluate: ConditionEvaluator<'_>,
    ) -> Result<IndexMap<String, Site>, Error> {
        let mut sites = IndexMap::new();
        for identifier in self.site_identifiers() {
            let flags = PROCESS_PLACEHOLDERS | PROCESS_IMPORTS | RETHROW_IMPORT_EXCEPTIONS;
            let file = self.site_file(&identifier, "config.yaml");
            let configuration = match self.loader().load(&file, flags) {
                Ok(configuration) => configuration,
                Err(error) if is_configuration_error(&error) => continue,
                Err(error) => return Err(error),
            };
            let root_page_id = configuration.get("rootPageId").map_or(0, Value::to_int);
            if root_page_id <= 0 {
                continue;
            }
            let site = Site::new(
                &identifier,
                root_page_id,
                configuration,
                None,
                None,
                None,
                evaluate,
            );
            if let Ok(site) = site {
                sites.insert(identifier, site);
            }
        }
        Ok(sites)
    }

    /// `getSitesForValidation()`: all sites and the invalid ones, read fresh from files.
    pub fn resolve(&self, evaluate: ConditionEvaluator<'_>) -> Result<Sites, Error> {
        let mut invalid_sites = IndexMap::new();
        let mut configurations = Vec::new();
        for identifier in self.site_identifiers() {
            let flags = PROCESS_PLACEHOLDERS | PROCESS_IMPORTS | RETHROW_IMPORT_EXCEPTIONS;
            match self
                .loader()
                .load(&self.site_file(&identifier, "config.yaml"), flags)
            {
                Ok(configuration) => configurations.push((identifier, configuration)),
                Err(error) if is_configuration_error(&error) => {
                    invalid_sites.insert(
                        identifier.clone(),
                        InvalidSite::new(&identifier, None, error.into()),
                    );
                }
                Err(error) => return Err(error),
            }
        }
        let mut resolved = Vec::new();
        for (identifier, mut configuration) in configurations {
            let root_page_id = configuration.get("rootPageId").map_or(0, Value::to_int);
            let result = (|| -> Result<_, SiteError> {
                if root_page_id <= 0 {
                    return Err(invalid_configuration(
                        1792506654,
                        format!("Site \"{identifier}\" has no valid root page id configured."),
                        "rootPageId".to_string(),
                        None,
                    ));
                }
                let dependencies = string_list(configuration.get("dependencies"));
                let inline = configuration
                    .get("settings")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let settings = self.create_settings(&dependencies, Some(&identifier), &inline)?;
                let csp = self.content_security_policies(&identifier)?;
                configuration.insert("contentSecurityPolicies", Value::Array(csp));
                let own = configuration
                    .get("routeEnhancers")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let route_enhancers = replace_and_append_scalar_values_recursive(
                    &self.route_enhancers(&dependencies),
                    &own,
                );
                configuration.insert("routeEnhancers", Value::Array(route_enhancers));
                Ok((settings, self.invalid_sets(&identifier, &dependencies)))
            })();
            match result {
                Ok((settings, invalid_sets)) => resolved.push((
                    identifier,
                    root_page_id,
                    configuration,
                    settings,
                    invalid_sets,
                )),
                Err(error) if is_configuration_error(&error.cause) || error.field.is_some() => {
                    let root = (root_page_id > 0).then_some(root_page_id);
                    invalid_sites.insert(
                        identifier.clone(),
                        InvalidSite::new(&identifier, root, error),
                    );
                }
                Err(error) => return Err(error.cause),
            }
        }
        let mut sites = IndexMap::new();
        for (identifier, root_page_id, configuration, settings, invalid_sets) in resolved {
            let typoscript = self.site_typoscript(&identifier);
            let page_tsconfig = self
                .context
                .environment
                .read(&self.site_file(&identifier, "page.tsconfig"));
            match Site::new(
                &identifier,
                root_page_id,
                configuration,
                Some(settings),
                typoscript,
                page_tsconfig,
                evaluate,
            ) {
                Ok(mut site) => {
                    site.invalid_sets = invalid_sets;
                    sites.insert(identifier, site);
                }
                Err(error) => {
                    invalid_sites.insert(
                        identifier.clone(),
                        InvalidSite::new(&identifier, Some(root_page_id), error),
                    );
                }
            }
        }
        Ok(Sites {
            sites,
            invalid_sites,
        })
    }

    /// `SiteSettingsFactory::loadLocalSettings()`: the `settings.yaml` of a site.
    pub fn local_settings(&self, identifier: &str) -> Result<Option<Array>, Error> {
        let file = self.site_file(identifier, "settings.yaml");
        if !self.context.environment.file_exists(&file) {
            return Ok(None);
        }
        let flags =
            PROCESS_PLACEHOLDERS | PROCESS_IMPORTS | ALLOW_EMPTY_FILE | RETHROW_IMPORT_EXCEPTIONS;
        self.loader().load(&file, flags).map(Some)
    }

    /// `SiteSettingsFactory::createSettings()`: `settings.yaml` replaces inline settings.
    pub fn create_settings(
        &self,
        sets: &[String],
        identifier: Option<&str>,
        inline: &Array,
    ) -> Result<SiteSettings, Error> {
        let raw = match identifier {
            Some(identifier) => self
                .local_settings(identifier)?
                .unwrap_or_else(|| inline.clone()),
            None => Array::new(),
        };
        compose_settings(self.registry, &raw, sets)
    }

    fn content_security_policies(&self, identifier: &str) -> Result<Array, Error> {
        let file = self.site_file(identifier, "csp.yaml");
        if !self.context.environment.file_exists(&file) {
            return Ok(Array::new());
        }
        self.loader().load(
            &file,
            PROCESS_PLACEHOLDERS | PROCESS_IMPORTS | RETHROW_IMPORT_EXCEPTIONS,
        )
    }

    fn route_enhancers(&self, dependencies: &[String]) -> Array {
        self.registry.get_sets(dependencies).into_iter().fold(
            Array::new(),
            |route_enhancers, set| {
                replace_and_append_scalar_values_recursive(&route_enhancers, &set.route_enhancers)
            },
        )
    }

    /// `getSiteTypoScript()`.
    fn site_typoscript(&self, identifier: &str) -> Option<SiteTypoScriptFiles> {
        let read = |file_name: &str| {
            self.context
                .environment
                .read(&self.site_file(identifier, file_name))
        };
        let files = SiteTypoScriptFiles {
            setup: read("setup.typoscript"),
            constants: read("constants.typoscript"),
        };
        (files.setup.is_some() || files.constants.is_some()).then_some(files)
    }

    /// `determineInvalidSets()`.
    fn invalid_sets(&self, identifier: &str, sets: &[String]) -> IndexMap<String, InvalidSet> {
        let mut invalid: IndexMap<String, InvalidSet> = self
            .registry
            .invalid_sets()
            .iter()
            .filter(|(name, _)| sets.contains(name))
            .map(|(name, set)| (name.clone(), set.clone()))
            .collect();
        for set in sets {
            if !self.registry.has_set(set) && !invalid.contains_key(set) {
                invalid.insert(
                    set.clone(),
                    InvalidSet {
                        error: SetError::NotFound,
                        name: set.clone(),
                        context: format!("site:{identifier}"),
                    },
                );
            }
        }
        invalid
    }
}

/// An error of `SiteBaseValidator::validate()`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaseError {
    pub message: String,
    pub field: String,
}

/// `SiteBaseValidator::validate()`: every base and the base of every base variant on its own.
pub fn validate_bases(
    identifier: &str,
    root_page_id: i64,
    configuration: &Array,
    evaluate: ConditionEvaluator<'_>,
) -> Result<Vec<BaseError>, Error> {
    fn entries<'a>(value: Option<&'a Value>) -> Vec<(&'a Key, &'a Value)> {
        value
            .and_then(Value::as_array)
            .map(|array| array.iter().collect())
            .unwrap_or_default()
    }
    let base_of = |variant: &Value| {
        Value::String(
            variant
                .get("base")
                .map(Value::to_php_string)
                .unwrap_or_default(),
        )
    };
    let mut plain = configuration.clone();
    plain.remove("baseVariants");
    if let Some(Value::Array(languages)) = plain.get_mut("languages") {
        let keys: Vec<Key> = languages.keys().cloned().collect();
        for key in keys {
            if let Some(Value::Array(language)) = languages.get_mut(key) {
                language.remove("baseVariants");
            }
        }
    }
    let mut candidates = vec![(plain.clone(), None)];
    for (index, variant) in entries(configuration.get("baseVariants")) {
        let mut candidate = plain.clone();
        candidate.insert("base", base_of(variant));
        let field = format!("baseVariants.{}.base", index.to_php_string());
        candidates.push((candidate, Some(("base".to_string(), field))));
    }
    for (language_index, language) in entries(configuration.get("languages")) {
        let path = format!("languages.{}", language_index.to_php_string());
        for (index, variant) in entries(language.get("baseVariants")) {
            let mut candidate = plain.clone();
            if let Some(Value::Array(languages)) = candidate.get_mut("languages")
                && let Some(Value::Array(language)) = languages.get_mut(language_index.clone())
            {
                language.insert("base", base_of(variant));
            }
            let field = format!("{path}.baseVariants.{}.base", index.to_php_string());
            candidates.push((candidate, Some((format!("{path}.base"), field))));
        }
    }
    let mut errors = Vec::new();
    for (candidate, variant) in candidates {
        let result = Site::new(
            identifier,
            root_page_id,
            candidate,
            None,
            None,
            None,
            evaluate,
        );
        let Err(error) = result else {
            continue;
        };
        let Some(field) = error.field else {
            return Err(error.cause);
        };
        let field = match variant {
            Some((replaced, _)) if field != replaced => continue,
            Some((_, variant)) => variant,
            None => field,
        };
        errors.push(BaseError {
            message: error.cause.message,
            field,
        });
    }
    Ok(errors)
}

/// Exceptions `SiteConfiguration` collects as invalid sites instead of passing them on.
fn is_configuration_error(error: &Error) -> bool {
    [
        YAML_PARSE_EXCEPTION,
        YAML_FILE_LOADING_EXCEPTION,
        YAML_PLACEHOLDER_EXCEPTION,
        UNEXPECTED_VALUE_EXCEPTION,
    ]
    .contains(&error.class)
        || error.class == INVALID_SITE_CONFIGURATION_EXCEPTION
}

fn string_list(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|array| array.values().map(Value::to_php_string).collect())
        .unwrap_or_default()
}

/// `SiteSettingsFactory::composeSettings()`: set defaults and values, then the site's own.
pub fn compose_settings(
    registry: &SetRegistry,
    raw: &Array,
    sets: &[String],
) -> Result<SiteSettings, Error> {
    let active = if sets.is_empty() {
        Vec::new()
    } else {
        registry.get_sets(sets)
    };
    let mut providers: Vec<SiteSettingsProvider<'_>> = active
        .iter()
        .map(|set| SiteSettingsProvider {
            settings: &set.settings,
            definitions: &set.settings_definitions,
        })
        .collect();
    providers.push(SiteSettingsProvider {
        settings: raw,
        definitions: &[],
    });
    SiteSettings::create(resolve_settings(&providers))
}
