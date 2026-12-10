//! `Site`, `NullSite`, `SiteLanguage`, `Locale`, `Uri` and `SiteSettings` on top of
//! `typo3-site`.

use std::rc::Rc;

use indexmap::IndexMap;
use typo3_php::{Array, Error, Object, Value};
use typo3_site::locale::Locale;
use typo3_site::settings::SiteSettings;
use typo3_site::site::SiteTypoScriptFiles;
use typo3_site::uri::Uri;
use typo3_site::{Site, SiteLanguage};

use super::{PlainObject, site_array, site_value};
use crate::exception::throw;
use crate::php::{Call, find_method, type_error};

const NOT_PORTED: &str = "TYPO3\\CMS\\Rust\\NotPortedException";

fn not_ported(what: String) -> Error {
    Error::new(NOT_PORTED, format!("{what} is not ported"))
}

/// `Site`, or a `NullSite` where no site configuration applies.
pub struct SiteObject {
    site: Site,
    null: bool,
    base: Rc<UriObject>,
    languages: IndexMap<i64, Rc<SiteLanguageObject>>,
    settings: Rc<SiteSettingsObject>,
    typoscript: Option<Rc<PlainObject>>,
    tsconfig: Option<Rc<PlainObject>>,
}

impl SiteObject {
    const CLASS: &'static str = "TYPO3\\CMS\\Core\\Site\\Entity\\Site";
    const NULL_CLASS: &'static str = "TYPO3\\CMS\\Core\\Site\\Entity\\NullSite";
    const METHODS: &'static [&'static str] = &[
        "getIdentifier",
        "getBase",
        "getRootPageId",
        "getLanguages",
        "getSets",
        "getAllLanguages",
        "getLanguageById",
        "getDefaultLanguage",
        "getAvailableLanguages",
        "getErrorHandler",
        "getConfiguration",
        "getRawConfiguration",
        "getSettings",
        "isTypoScriptRoot",
        "getTypoScript",
        "getTSconfig",
        "getAttribute",
        "getRouter",
    ];
    const NULL_METHODS: &'static [&'static str] = &[
        "getIdentifier",
        "getBase",
        "getRootPageId",
        "getLanguages",
        "getLanguageById",
        "getDefaultLanguage",
        "getAvailableLanguages",
        "getErrorHandler",
    ];

    pub fn new(site: Site) -> Self {
        let typoscript =
            site.typoscript
                .as_ref()
                .map(|SiteTypoScriptFiles { setup, constants }| {
                    let properties = [
                        ("setup", Value::from(setup.as_deref())),
                        ("constants", Value::from(constants.as_deref())),
                    ];
                    Rc::new(PlainObject::new(
                        "TYPO3\\CMS\\Core\\Site\\Entity\\SiteTypoScript",
                        properties.into_iter().collect(),
                    ))
                });
        let tsconfig = site.page_tsconfig.as_ref().map(|page_tsconfig| {
            Rc::new(PlainObject::new(
                "TYPO3\\CMS\\Core\\Site\\Entity\\SiteTSconfig",
                [("pageTSconfig", Value::from(page_tsconfig.as_str()))]
                    .into_iter()
                    .collect(),
            ))
        });
        Self {
            base: Rc::new(UriObject::new(site.base.clone())),
            languages: site
                .languages
                .iter()
                .map(|(id, language)| (*id, Rc::new(SiteLanguageObject::new(language.clone()))))
                .collect(),
            settings: Rc::new(SiteSettingsObject::new(site.settings.clone())),
            typoscript,
            tsconfig,
            site,
            null: false,
        }
    }

    /// `new NullSite()`.
    pub fn null() -> Self {
        let base = Uri::parse("/").expect("a valid URI");
        let mut configuration = typo3_site::Array::new();
        configuration.insert("enabled", typo3_site::Value::Bool(true));
        let language = SiteLanguage::new(0, "", base.clone(), configuration);
        let site = Site {
            identifier: "#NULL".to_string(),
            root_page_id: 0,
            base,
            configuration: typo3_site::Array::new(),
            raw_configuration: typo3_site::Array::new(),
            languages: [(0, language)].into_iter().collect(),
            sets: Vec::new(),
            invalid_sets: IndexMap::new(),
            error_handlers: IndexMap::new(),
            settings: SiteSettings::default(),
            typoscript: None,
            page_tsconfig: None,
        };
        Self {
            null: true,
            ..Self::new(site)
        }
    }

    pub fn site(&self) -> &Site {
        &self.site
    }

    /// The `SiteLanguage` object of a language, shared with every call that returns it.
    pub fn language(&self, language_id: i64) -> Option<Rc<SiteLanguageObject>> {
        self.languages.get(&language_id).cloned()
    }

    fn methods(&self) -> &'static [&'static str] {
        if self.null {
            Self::NULL_METHODS
        } else {
            Self::METHODS
        }
    }

    fn languages_value(&self, enabled_only: bool) -> Value {
        Value::Array(
            self.languages
                .iter()
                .filter(|(_, language)| !enabled_only || language.language.enabled)
                .map(|(id, language)| (*id, Value::Object(language.clone())))
                .collect(),
        )
    }
}

impl Object for SiteObject {
    fn class_name(&self) -> &str {
        if self.null {
            Self::NULL_CLASS
        } else {
            Self::CLASS
        }
    }

    fn instance_of(&self, class: &str) -> bool {
        class.eq_ignore_ascii_case(self.class_name())
            || class.eq_ignore_ascii_case("TYPO3\\CMS\\Core\\Site\\Entity\\SiteInterface")
    }

    fn has_method(&self, name: &str) -> bool {
        find_method(self.methods(), name).is_some()
    }

    fn call_method(&self, name: &str, arguments: Vec<Value>) -> Result<Value, Error> {
        let call = Call::new(self.class_name(), self.methods(), name, arguments)?;
        let site = &self.site;
        Ok(match call.method {
            "getIdentifier" => Value::from(site.identifier.as_str()),
            "getBase" if self.null => Value::object(UriObject::new(site.base.clone())),
            "getBase" => Value::Object(self.base.clone()),
            "getRootPageId" => Value::Int(site.root_page_id),
            "getLanguages" => self.languages_value(!self.null),
            "getAllLanguages" => self.languages_value(false),
            "getSets" => Value::Array(site.sets.iter().map(String::as_str).collect()),
            "getLanguageById" => {
                call.expect(1, false)?;
                let id = call.int(0, "languageId")?;
                match self.language(id) {
                    Some(language) => Value::Object(language),
                    None => {
                        return Err(throw(
                            "InvalidArgumentException",
                            if self.null { 1522965188 } else { 1522960188 },
                            format!("Language {id} does not exist on site {}.", site.identifier),
                        ));
                    }
                }
            }
            "getDefaultLanguage" => {
                let language = if self.null { None } else { self.language(0) };
                match language.or_else(|| self.languages.values().next().cloned()) {
                    Some(language) => Value::Object(language),
                    None => Value::Bool(false),
                }
            }
            "getAvailableLanguages" => {
                call.expect(1, true)?;
                return Err(type_error(
                    &format!("{}::getAvailableLanguages", self.class_name()),
                    1,
                    "user",
                    "TYPO3\\CMS\\Core\\Authentication\\BackendUserAuthentication",
                    call.arg(0).expect("checked"),
                ));
            }
            "getErrorHandler" => {
                call.expect(1, false)?;
                let status = call.int(0, "statusCode")?;
                let message = format!("No error handler given for the status code \"{status}\".");
                if self.null {
                    return Err(throw("RuntimeException", 1522495102, message));
                }
                let configuration = site
                    .error_handlers
                    .get(&status)
                    .or_else(|| site.error_handlers.get(&0));
                let handler = configuration
                    .and_then(|configuration| configuration.get("errorHandler"))
                    .and_then(typo3_site::Value::as_str);
                return Err(match handler {
                    Some(handler @ ("Fluid" | "Page" | "LoginRedirect" | "PHP")) => {
                        not_ported(format!("Creating a \"{handler}\" error handler"))
                    }
                    _ => throw(
                        "TYPO3\\CMS\\Core\\Error\\PageErrorHandler\\PageErrorHandlerNotConfiguredException",
                        1522495914,
                        message,
                    ),
                });
            }
            "getConfiguration" => Value::Array(site_array(&site.configuration)),
            "getRawConfiguration" => Value::Array(site_array(&site.raw_configuration)),
            "getSettings" => Value::Object(self.settings.clone()),
            "isTypoScriptRoot" => Value::Bool(site.is_typoscript_root()),
            "getTypoScript" => self
                .typoscript
                .clone()
                .map_or(Value::Null, |object| Value::Object(object)),
            "getTSconfig" => self
                .tsconfig
                .clone()
                .map_or(Value::Null, |object| Value::Object(object)),
            "getAttribute" => {
                call.expect(1, false)?;
                let name = call.string(0, "attributeName")?;
                let name = String::from_utf8_lossy(&name).into_owned();
                match site.configuration.get(name.as_str()) {
                    Some(value) if !value.is_null() => site_value(value),
                    _ => {
                        return Err(throw(
                            "InvalidArgumentException",
                            1522495954,
                            format!(
                                "Attribute {name} does not exist on site {}.",
                                site.identifier
                            ),
                        ));
                    }
                }
            }
            _ => Value::object(PlainObject::new(
                "TYPO3\\CMS\\Core\\Routing\\PageRouter",
                Array::new(),
            )),
        })
    }
}

/// The protected methods `method_exists()` finds on these classes, which callers outside the
/// class hierarchy cannot call.
pub(crate) fn protected_method(class: &str, method: &str) -> bool {
    (class == SiteObject::CLASS || class == SiteObject::NULL_CLASS)
        && method.eq_ignore_ascii_case("getLanguageService")
}

/// `SiteLanguage`.
pub struct SiteLanguageObject {
    language: SiteLanguage,
    locale: Rc<LocaleObject>,
    base: Rc<UriObject>,
}

impl SiteLanguageObject {
    const CLASS: &'static str = "TYPO3\\CMS\\Core\\Site\\Entity\\SiteLanguage";
    const METHODS: &'static [&'static str] = &[
        "toArray",
        "getConfiguration",
        "getLanguageId",
        "getLocale",
        "getBase",
        "getTitle",
        "getNavigationTitle",
        "getWebsiteTitle",
        "getFlagIdentifier",
        "getTypo3Language",
        "hasCustomTypo3Language",
        "getHreflang",
        "enabled",
        "isEnabled",
        "getFallbackType",
        "getFallbackLanguageIds",
    ];

    pub fn new(language: SiteLanguage) -> Self {
        Self {
            locale: Rc::new(LocaleObject::new(language.locale.clone())),
            base: Rc::new(UriObject::new(language.base.clone())),
            language,
        }
    }

    pub fn language(&self) -> &SiteLanguage {
        &self.language
    }
}

impl Object for SiteLanguageObject {
    fn class_name(&self) -> &str {
        Self::CLASS
    }

    fn properties(&self) -> Array {
        let language = &self.language;
        [
            ("languageId", Value::Int(language.language_id)),
            ("locale", Value::Object(self.locale.clone())),
            ("base", Value::Object(self.base.clone())),
            ("title", Value::from(language.title.as_str())),
            (
                "navigationTitle",
                Value::from(language.navigation_title.as_str()),
            ),
            ("websiteTitle", Value::from(language.website_title.as_str())),
            (
                "flagIdentifier",
                Value::from(language.flag_identifier.as_str()),
            ),
            (
                "typo3Language",
                Value::from(language.typo3_language.as_str()),
            ),
            ("hreflang", Value::from(language.hreflang.as_str())),
            ("fallbackType", Value::from(language.fallback_type.as_str())),
            ("fallbackLanguageIds", fallback_ids(language)),
            ("enabled", Value::Bool(language.enabled)),
            (
                "configuration",
                Value::Array(site_array(&language.configuration)),
            ),
        ]
        .into_iter()
        .collect()
    }

    fn has_method(&self, name: &str) -> bool {
        find_method(Self::METHODS, name).is_some()
    }

    fn call_method(&self, name: &str, arguments: Vec<Value>) -> Result<Value, Error> {
        let call = Call::new(Self::CLASS, Self::METHODS, name, arguments)?;
        let language = &self.language;
        Ok(match call.method {
            "toArray" | "getConfiguration" => Value::Array(site_array(&language.to_array())),
            "getLanguageId" => Value::Int(language.language_id),
            "getLocale" => Value::Object(self.locale.clone()),
            "getBase" => Value::Object(self.base.clone()),
            "getTitle" => Value::from(language.title.as_str()),
            "getNavigationTitle" => Value::from(language.navigation_title()),
            "getWebsiteTitle" => Value::from(language.website_title.as_str()),
            "getFlagIdentifier" => Value::from(language.flag_identifier.as_str()),
            "getTypo3Language" => Value::from(language.typo3_language()),
            "hasCustomTypo3Language" => Value::Bool(!language.typo3_language.is_empty()),
            "getHreflang" => {
                let custom = match call.arg(0) {
                    Some(_) => call.bool(0, "fetchCustomSetting")?,
                    None => false,
                };
                Value::from(if custom {
                    language.hreflang.clone()
                } else {
                    language.hreflang()
                })
            }
            "enabled" | "isEnabled" => Value::Bool(language.enabled),
            "getFallbackType" => Value::from(language.fallback_type.as_str()),
            _ => fallback_ids(language),
        })
    }
}

fn fallback_ids(language: &SiteLanguage) -> Value {
    Value::Array(language.fallback_language_ids.iter().copied().collect())
}

/// `Locale`.
pub struct LocaleObject {
    locale: Locale,
}

const RIGHT_TO_LEFT_LANGUAGE_CODES: [&str; 15] = [
    "ar", "arc", "arz", "ckb", "dv", "fa", "ha", "he", "khw", "ks", "ps", "sd", "ur", "uz-AF", "yi",
];

impl LocaleObject {
    const CLASS: &'static str = "TYPO3\\CMS\\Core\\Localization\\Locale";
    const METHODS: &'static [&'static str] = &[
        "getName",
        "getLanguageCode",
        "isRightToLeftLanguageDirection",
        "getLanguageScriptCode",
        "getCountryCode",
        "posixFormatted",
        "getPosixCodeSet",
        "getDependencies",
        "hasResolvedDependencies",
        "__toString",
    ];

    pub fn new(locale: Locale) -> Self {
        Self { locale }
    }
}

impl Object for LocaleObject {
    fn class_name(&self) -> &str {
        Self::CLASS
    }

    fn properties(&self) -> Array {
        let locale = &self.locale;
        [
            ("locale", Value::from(locale.name())),
            ("languageCode", Value::from(locale.language_code())),
            ("languageScript", Value::from(locale.language_script_code())),
            ("countryCode", Value::from(locale.country_code())),
            ("codeSet", Value::from(locale.posix_code_set())),
            ("dependencies", Value::Null),
        ]
        .into_iter()
        .collect()
    }

    fn has_method(&self, name: &str) -> bool {
        find_method(Self::METHODS, name).is_some()
    }

    fn call_method(&self, name: &str, arguments: Vec<Value>) -> Result<Value, Error> {
        let call = Call::new(Self::CLASS, Self::METHODS, name, arguments)?;
        let locale = &self.locale;
        Ok(match call.method {
            "getName" | "__toString" => Value::from(locale.name()),
            "getLanguageCode" => Value::from(locale.language_code()),
            "isRightToLeftLanguageDirection" => Value::Bool(
                RIGHT_TO_LEFT_LANGUAGE_CODES
                    .iter()
                    .any(|code| *code == locale.language_code() || *code == locale.name()),
            ),
            "getLanguageScriptCode" => Value::from(locale.language_script_code()),
            "getCountryCode" => Value::from(locale.country_code()),
            "posixFormatted" => Value::from(locale.posix_formatted()),
            "getPosixCodeSet" => Value::from(locale.posix_code_set()),
            "getDependencies" => Value::Array(Array::new()),
            _ => Value::Bool(false),
        })
    }

    fn to_php_string(&self) -> Option<Vec<u8>> {
        Some(self.locale.name().as_bytes().to_vec())
    }
}

/// `Uri`; the `with*()` methods are not ported.
pub struct UriObject {
    uri: Uri,
}

impl UriObject {
    const CLASS: &'static str = "TYPO3\\CMS\\Core\\Http\\Uri";
    const METHODS: &'static [&'static str] = &[
        "getScheme",
        "getAuthority",
        "getUserInfo",
        "getHost",
        "getPort",
        "getPath",
        "getQuery",
        "getFragment",
        "withScheme",
        "withUserInfo",
        "withHost",
        "withPort",
        "withPath",
        "withQuery",
        "withFragment",
        "__toString",
    ];

    pub fn new(uri: Uri) -> Self {
        Self { uri }
    }
}

impl Object for UriObject {
    fn class_name(&self) -> &str {
        Self::CLASS
    }

    fn properties(&self) -> Array {
        let uri = &self.uri;
        let schemes: Array = [("http", 80), ("https", 443), ("ws", 80), ("wss", 443)]
            .into_iter()
            .collect();
        [
            ("scheme", Value::from(uri.scheme.as_str())),
            ("supportedSchemes", Value::Array(schemes)),
            ("authority", Value::from("")),
            ("userInfo", Value::from(uri.user_info.as_str())),
            ("host", Value::from(uri.host.as_str())),
            ("port", Value::from(uri.port.map(i64::from))),
            ("path", Value::from(uri.path.as_str())),
            ("query", Value::from(uri.query.as_str())),
            ("fragment", Value::from(uri.fragment.as_str())),
            ("allowAnyScheme", Value::Bool(false)),
        ]
        .into_iter()
        .collect()
    }

    fn has_method(&self, name: &str) -> bool {
        find_method(Self::METHODS, name).is_some()
    }

    fn call_method(&self, name: &str, arguments: Vec<Value>) -> Result<Value, Error> {
        let call = Call::new(Self::CLASS, Self::METHODS, name, arguments)?;
        let uri = &self.uri;
        Ok(match call.method {
            "getScheme" => Value::from(uri.scheme.as_str()),
            "getAuthority" => Value::from(uri.authority()),
            "getUserInfo" => Value::from(uri.user_info.as_str()),
            "getHost" => Value::from(uri.host.as_str()),
            "getPort" => Value::from(uri.port().map(i64::from)),
            "getPath" => Value::from(uri.path.as_str()),
            "getQuery" => Value::from(uri.query.as_str()),
            "getFragment" => Value::from(uri.fragment.as_str()),
            "__toString" => Value::from(uri.to_string()),
            method => return Err(not_ported(format!("{}::{method}()", Self::CLASS))),
        })
    }

    fn to_php_string(&self) -> Option<Vec<u8>> {
        Some(self.uri.to_string().into_bytes())
    }
}

/// `SiteSettings`.
pub struct SiteSettingsObject {
    settings: SiteSettings,
}

impl SiteSettingsObject {
    const CLASS: &'static str = "TYPO3\\CMS\\Core\\Site\\Entity\\SiteSettings";
    const METHODS: &'static [&'static str] = &[
        "has",
        "isEmpty",
        "get",
        "getAll",
        "getMap",
        "getAllFlat",
        "jsonSerialize",
        "getIdentifiers",
    ];

    pub fn new(settings: SiteSettings) -> Self {
        Self { settings }
    }
}

impl Object for SiteSettingsObject {
    fn class_name(&self) -> &str {
        Self::CLASS
    }

    fn has_method(&self, name: &str) -> bool {
        find_method(Self::METHODS, name).is_some()
    }

    fn call_method(&self, name: &str, arguments: Vec<Value>) -> Result<Value, Error> {
        let call = Call::new(Self::CLASS, Self::METHODS, name, arguments)?;
        let settings = &self.settings;
        let identifier = || -> Result<String, Error> {
            Ok(String::from_utf8_lossy(&call.string(0, "identifier")?).into_owned())
        };
        Ok(match call.method {
            "has" => {
                call.expect(1, false)?;
                Value::Bool(settings.has(&identifier()?))
            }
            "isEmpty" => Value::Bool(settings.is_empty()),
            "get" => {
                call.expect(1, true)?;
                match settings.get(&identifier()?) {
                    Some(value) => site_value(value),
                    None => call.arg(1).cloned().unwrap_or(Value::Null),
                }
            }
            "getAll" => Value::Array(site_array(settings.all())),
            "getMap" => Value::Array(site_array(settings.map())),
            "getAllFlat" => Value::Array(site_array(&settings.all_flat())),
            "jsonSerialize" => {
                let tree = typo3_site::Value::Array(settings.all().clone());
                typo3_site::value::json_encode(&tree).map_or(Value::Bool(false), Value::from)
            }
            _ => Value::Array(
                settings
                    .identifiers()
                    .iter()
                    .map(|key| match key {
                        typo3_site::Key::Int(i) => Value::Int(*i),
                        typo3_site::Key::String(s) => Value::from(s.as_str()),
                    })
                    .collect(),
            ),
        })
    }
}
