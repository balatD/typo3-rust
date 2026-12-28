//! Frontend routing ported from `typo3/sysext/core/Classes/Routing` (plus `CacheHashCalculator`,
//! `CacheHashConfiguration` and the cHash check of `PageArgumentValidator` from
//! `typo3/sysext/frontend`, and `ExtbasePluginEnhancer` from `typo3/sysext/extbase`).
//!
//! A request becomes a [`SiteRouteResult`] through [`SiteMatcher::match_request()`] and then
//! [`PageArguments`] through [`PageRouter::match_request()`]; [`PageRouter::generate_uri()`]
//! goes the other way. The global state upstream reads (`$GLOBALS['TYPO3_CONF_VARS']`, the
//! `Context` singleton, `SiteFinder`) comes in as [`Environment`].
//!
//! The symfony/routing parts (MIT, (c) Fabien Potencier) are in `symfony.rs`. The
//! `AfterPageUriGeneratedEvent` has no listeners in core and is left out.

mod aspect;
mod cache_hash;
mod enhancer;
mod page_arguments;
mod page_router;
mod path_pattern;
pub mod php;
mod request;
mod site_matcher;
mod slug_candidates;
mod symfony;
mod uri;
mod variable_processor;

use typo3_core::Tca;
use typo3_database::Connection;
use typo3_page::{
    Context, FallbackEntry, Globals, LanguageAspect, OverlayType, PageRepository, Record,
    RootlineUtility,
};
use typo3_site::value::{Array, Value};
use typo3_site::{Site, SiteLanguage, Sites};

pub use cache_hash::{
    CacheHashCalculator, CacheHashConfiguration, CacheHashValidation, validate_cache_hash,
};
pub use page_arguments::PageArguments;
pub use page_router::{PageRouter, RouteTarget, UriType};
pub use path_pattern::PathPattern;
pub use request::{NormalizedParams, Request};
pub use site_matcher::{SiteMatcher, SiteRouteResult};

/// An exception upstream throws: its class, code and message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub class: &'static str,
    pub code: i64,
    pub message: String,
}

/// The class of an [`Error`] for something that is not ported or not available.
pub const UNSUPPORTED: &str = "Unsupported";

pub(crate) const ROUTE_NOT_FOUND: &str = "TYPO3\\CMS\\Core\\Routing\\RouteNotFoundException";

impl Error {
    pub fn new(class: &'static str, code: i64, message: impl Into<String>) -> Self {
        Self {
            class,
            code,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({}): {}", self.class, self.code, self.message)
    }
}

impl std::error::Error for Error {}

impl From<typo3_page::Error> for Error {
    fn from(error: typo3_page::Error) -> Self {
        Self::new("RuntimeException", error.code as i64, error.message)
    }
}

impl From<typo3_database::Error> for Error {
    fn from(error: typo3_database::Error) -> Self {
        Self::new("RuntimeException", error.code as i64, error.message)
    }
}

impl From<typo3_site::Error> for Error {
    fn from(error: typo3_site::Error) -> Self {
        Self::new(error.class, error.code, error.message)
    }
}

/// The parts of `$GLOBALS['TYPO3_CONF_VARS']` routing reads.
#[derive(Debug, Clone, Default)]
pub struct Configuration {
    /// `SYS.encryptionKey`.
    pub encryption_key: String,
    /// `FE.cacheHash`.
    pub cache_hash: Array,
    /// `FE.pageNotFoundOnCHashError`.
    pub page_not_found_on_cache_hash_error: bool,
    /// The feature `security.frontend.allowInsecureSiteResolutionByQueryParameters`.
    pub allow_insecure_site_resolution_by_query_parameters: bool,
}

impl Configuration {
    pub(crate) fn cache_hash_flag(&self, name: &str) -> bool {
        self.cache_hash.get(name).is_some_and(Value::truthy)
    }
}

/// Evaluates a string `limitToPages` entry in the "routing" ExpressionLanguage context with
/// the variables `page`, `site` and `siteLanguage`; `Err` stands for an exception, which
/// upstream ignores.
pub type LimitToPagesEvaluator<'a> =
    dyn Fn(&str, &Record, &Site, &SiteLanguage) -> Result<bool, Error> + 'a;

/// What routing reads from the running instance: the database, TCA, all sites (`SiteFinder`),
/// the global `Context` and configuration.
#[derive(Clone, Copy)]
pub struct Environment<'a> {
    pub connection: &'a Connection,
    pub tca: &'a Tca,
    pub sites: &'a Sites,
    /// The `Context` singleton.
    pub context: &'a Context,
    pub globals: Globals,
    pub configuration: &'a Configuration,
    /// Without it an expression is an [`UNSUPPORTED`] error.
    pub limit_to_pages: Option<&'a LimitToPagesEvaluator<'a>>,
}

const PAGE_NOT_FOUND_CODES: [i64; 2] = [1343464101, 1721913589];

impl<'a> Environment<'a> {
    pub(crate) fn page_repository(&self, context: Context) -> PageRepository<'a> {
        PageRepository::new(self.connection, self.tca, context, self.globals)
    }

    /// `SiteFinder::getSiteByPageId()`: `None` for a `SiteNotFoundException`.
    pub fn site_by_page_id(
        &self,
        page_id: i64,
        mount_point: &str,
    ) -> Result<Option<&'a Site>, Error> {
        Ok(self.find_site_by_page_id(page_id, mount_point)?.ok())
    }

    /// `SiteFinder::getSiteByPageId()`; the inner error is the `SiteNotFoundException`.
    pub fn find_site_by_page_id(
        &self,
        page_id: i64,
        mount_point: &str,
    ) -> Result<Result<&'a Site, Error>, Error> {
        let root_line: Vec<i64> = if page_id == 0 {
            Vec::new()
        } else {
            let rootline = RootlineUtility::new(
                page_id,
                mount_point,
                self.connection,
                self.tca,
                self.context.clone(),
                self.globals,
            )
            .and_then(|utility| utility.get());
            match rootline {
                Ok(records) => records
                    .iter()
                    .map(|record| record.get("uid").map_or(0, typo3_page::Field::as_int))
                    .collect(),
                Err(error) if PAGE_NOT_FOUND_CODES.contains(&(error.code as i64)) => Vec::new(),
                Err(error) => return Err(error.into()),
            }
        };
        Ok(self
            .sites
            .by_page_id(page_id, &root_line)
            .map_err(Error::from))
    }

    /// `TcaSchema` of a table, `UndefinedSchemaException` if there is none.
    pub(crate) fn require_schema(&self, table: &str) -> Result<(), Error> {
        if self.tca.has(table) {
            Ok(())
        } else {
            Err(Error::new(
                "TYPO3\\CMS\\Core\\Schema\\Exception\\UndefinedSchemaException",
                1661540376,
                format!("No TCA schema exists for the name \"{table}\"."),
            ))
        }
    }

    /// `PageDoktypeRegistry::getNonViewableDoktypes()`.
    pub(crate) fn non_viewable_doktypes(&self) -> Vec<i64> {
        self.tca
            .types("pages")
            .map(|types| {
                types
                    .iter()
                    .filter(|(_, configuration)| {
                        configuration.get("isViewable").is_some_and(|viewable| {
                            !viewable.is_null() && !typo3_core::tca::php_bool(viewable)
                        })
                    })
                    .map(|(doktype, _)| php::string_to_int(doktype))
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// `LanguageAspectFactory::createFromSiteLanguage()`.
pub fn language_aspect(language: &SiteLanguage) -> LanguageAspect {
    let mut fallback_chain: Vec<FallbackEntry> = language
        .fallback_language_ids
        .iter()
        .map(|id| FallbackEntry::Language(*id))
        .collect();
    fallback_chain.push(FallbackEntry::Other("pageNotFound".to_string()));
    let overlay_type = match language.fallback_type.as_str() {
        "free" => OverlayType::Off,
        "fallback" => OverlayType::Mixed,
        "strict" => OverlayType::OnWithFloating,
        _ => {
            fallback_chain = vec![FallbackEntry::Language(0)];
            OverlayType::Off
        }
    };
    LanguageAspect {
        id: language.language_id,
        content_id: Some(language.language_id),
        overlay_type,
        fallback_chain,
    }
}

/// The default language of `NullSite`.
pub(crate) fn null_site_language() -> SiteLanguage {
    let mut configuration = Array::new();
    configuration.insert("enabled", Value::Bool(true));
    SiteLanguage::new(
        0,
        "",
        typo3_site::uri::Uri::parse("/").expect("valid"),
        configuration,
    )
}
